//! Work an update asks for: messages later (a future, a stream) and changes to surfaces, the
//! session lock and the process. Streams run on tokio; what is ready at once is handled in the
//! same turn of the loop, after the message that asked for it.

use futures::stream::{self, BoxStream, StreamExt};

pub use crate::settings::InputRegionRect;
use crate::settings::{
    Anchor, KeyboardInteractivity, Layer, LayerShellSettings, OutputId, SurfaceId, WindowSettings,
};

/// A change the loop makes on the app's behalf, in the order asked.
#[derive(Debug, Clone)]
pub(crate) enum Command {
    NewSurface(SurfaceId, LayerShellSettings),
    NewWindow(SurfaceId, WindowSettings),
    Destroy(SurfaceId),
    SetAnchor(SurfaceId, Anchor),
    SetLayer(SurfaceId, Layer),
    SetExclusiveZone(SurfaceId, i32),
    SetKeyboardInteractivity(SurfaceId, KeyboardInteractivity),
    /// `None`: the whole surface takes the pointer.
    SetInputRegion(SurfaceId, Option<Vec<InputRegionRect>>),
    LockSession,
    NewLockSurface(SurfaceId, OutputId),
    UnlockSession,
    /// End the loop (after what is pending is sent to the compositor).
    Exit,
}

pub(crate) enum Job<M> {
    Stream(BoxStream<'static, M>),
    Command(Command),
}

/// Work for the loop: none, some or many jobs, run together.
pub struct Task<M>(pub(crate) Vec<Job<M>>);

impl<M: Send + 'static> Task<M> {
    /// Nothing to do.
    #[must_use]
    pub fn none() -> Self {
        Self(Vec::new())
    }

    /// `value` as a message, handled right after the current one.
    pub fn done(value: M) -> Self {
        Self::stream(stream::once(async move { value }))
    }

    /// Runs `future` and makes its output a message with `f`.
    pub fn perform<A: Send + 'static>(
        future: impl Future<Output = A> + Send + 'static,
        f: impl FnOnce(A) -> M + Send + 'static,
    ) -> Self {
        Self::future(async move { f(future.await) })
    }

    /// Runs `future`; its output is the message.
    pub fn future(future: impl Future<Output = M> + Send + 'static) -> Self {
        Self::stream(stream::once(future))
    }

    /// Every item of `s` is a message.
    pub fn stream(s: impl futures::Stream<Item = M> + Send + 'static) -> Self {
        Self(vec![Job::Stream(s.boxed())])
    }

    /// All of `tasks`, together.
    pub fn batch(tasks: impl IntoIterator<Item = Self>) -> Self {
        Self(tasks.into_iter().flat_map(|t| t.0).collect())
    }

    /// `next` after this one: its messages come after all of this one's. A task holding a
    /// change to surfaces is applied when asked, so with one the two simply run together.
    #[must_use]
    pub fn chain(self, next: Self) -> Self {
        let streams_only = |t: &Self| t.0.iter().all(|j| matches!(j, Job::Stream(_)));
        if !streams_only(&self) || !streams_only(&next) {
            return Self::batch([self, next]);
        }
        let all = |t: Self| {
            stream::select_all(t.0.into_iter().filter_map(|j| match j {
                Job::Stream(s) => Some(s),
                Job::Command(_) => None,
            }))
        };
        Self::stream(all(self).chain(all(next)))
    }

    /// The same work, its messages made into another kind with `f`.
    pub fn map<N: Send + 'static>(
        self,
        f: impl Fn(M) -> N + Send + Sync + Clone + 'static,
    ) -> Task<N> {
        Task(
            self.0
                .into_iter()
                .map(|j| match j {
                    Job::Stream(s) => Job::Stream(s.map(f.clone()).boxed()),
                    Job::Command(c) => Job::Command(c),
                })
                .collect(),
        )
    }

    /// The same work, its messages dropped.
    #[must_use]
    pub fn discard<N: Send + 'static>(self) -> Task<N> {
        Task(
            self.0
                .into_iter()
                .map(|j| match j {
                    Job::Stream(s) => Job::Stream(s.filter_map(|_| async { None }).boxed()),
                    Job::Command(c) => Job::Command(c),
                })
                .collect(),
        )
    }

    pub(crate) fn command(c: Command) -> Self {
        Self(vec![Job::Command(c)])
    }

    /// The messages that are ready at once: what the loop handles in the same turn, after the
    /// message that asked. Changes to surfaces and work still running are dropped (tests drive
    /// an app's turns with this, without a compositor).
    pub fn ready(self) -> Vec<M> {
        let mut cx = std::task::Context::from_waker(std::task::Waker::noop());
        let mut out = Vec::new();
        for job in self.0 {
            if let Job::Stream(mut s) = job {
                while let std::task::Poll::Ready(Some(m)) = s.poll_next_unpin(&mut cx) {
                    out.push(m);
                }
            }
        }
        out
    }

    /// What this task last tells surface `id` to take: its input region (`Some(None)`: all of
    /// it, as a new surface takes) and its keyboard; `None` for what it leaves as it is. For
    /// tests, without a compositor: a surface that must take nothing is proved to.
    #[must_use]
    pub fn input_given(
        &self,
        id: SurfaceId,
    ) -> (
        Option<Option<Vec<InputRegionRect>>>,
        Option<KeyboardInteractivity>,
    ) {
        let (mut region, mut keyboard) = (None, None);
        for job in &self.0 {
            match job {
                Job::Command(Command::NewSurface(s, settings)) if *s == id => {
                    region = Some(None);
                    keyboard = Some(settings.keyboard_interactivity);
                }
                Job::Command(Command::SetInputRegion(s, r)) if *s == id => {
                    region = Some(r.clone());
                }
                Job::Command(Command::SetKeyboardInteractivity(s, k)) if *s == id => {
                    keyboard = Some(*k);
                }
                _ => {}
            }
        }
        (region, keyboard)
    }

    /// Whether this task takes surface `id` away (for tests, as `input_given`).
    #[must_use]
    pub fn destroys(&self, id: SurfaceId) -> bool {
        self.0
            .iter()
            .any(|j| matches!(j, Job::Command(Command::Destroy(s)) if *s == id))
    }
}

/// A new layer surface, and its id.
#[must_use]
pub fn new_layer_surface<M: Send + 'static>(settings: LayerShellSettings) -> (SurfaceId, Task<M>) {
    let id = SurfaceId::unique();
    (id, Task::command(Command::NewSurface(id, settings)))
}

/// A new ordinary window, and its id. It closes like a surface (`destroy_layer_surface`); when
/// the user closes it, its surface gets `window::Event::CloseRequested` (it is gone by then).
#[must_use]
pub fn new_window<M: Send + 'static>(settings: WindowSettings) -> (SurfaceId, Task<M>) {
    let id = SurfaceId::unique();
    (id, Task::command(Command::NewWindow(id, settings)))
}

/// Takes surface `id` away (a layer surface, a window or a lock surface).
#[must_use]
pub fn destroy_layer_surface<M: Send + 'static>(id: SurfaceId) -> Task<M> {
    Task::command(Command::Destroy(id))
}

#[must_use]
pub fn set_anchor<M: Send + 'static>(id: SurfaceId, anchor: Anchor) -> Task<M> {
    Task::command(Command::SetAnchor(id, anchor))
}

#[must_use]
pub fn set_layer<M: Send + 'static>(id: SurfaceId, layer: Layer) -> Task<M> {
    Task::command(Command::SetLayer(id, layer))
}

#[must_use]
pub fn set_exclusive_zone<M: Send + 'static>(id: SurfaceId, zone: i32) -> Task<M> {
    Task::command(Command::SetExclusiveZone(id, zone))
}

#[must_use]
pub fn set_keyboard_interactivity<M: Send + 'static>(
    id: SurfaceId,
    k: KeyboardInteractivity,
) -> Task<M> {
    Task::command(Command::SetKeyboardInteractivity(id, k))
}

/// Where surface `id` takes the pointer: only `rects`, or (`None`) all of it.
#[must_use]
pub fn set_input_region<M: Send + 'static>(
    id: SurfaceId,
    rects: Option<Vec<InputRegionRect>>,
) -> Task<M> {
    Task::command(Command::SetInputRegion(id, rects))
}

/// Asks the compositor to lock the session (ext-session-lock-v1). The answer comes to the app
/// as a `LockEvent`: `Locked`, or `Finished` if it refused.
#[must_use]
pub fn lock_session<M: Send + 'static>() -> Task<M> {
    Task::command(Command::LockSession)
}

/// A lock surface covering `output` while the session is locked, and its id.
#[must_use]
pub fn new_lock_surface<M: Send + 'static>(output: OutputId) -> (SurfaceId, Task<M>) {
    let id = SurfaceId::unique();
    (id, Task::command(Command::NewLockSurface(id, output)))
}

/// Unlocks the session. Only after the user proved who they are: it is the one thing that
/// ends the lock. Does nothing before `Locked`.
#[must_use]
pub fn unlock_session<M: Send + 'static>() -> Task<M> {
    Task::command(Command::UnlockSession)
}

/// Ends the loop: `run` returns once what is pending has reached the compositor.
#[must_use]
pub fn exit<M: Send + 'static>() -> Task<M> {
    Task::command(Command::Exit)
}
