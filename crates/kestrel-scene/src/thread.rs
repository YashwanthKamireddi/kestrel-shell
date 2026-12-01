//! The render thread, and the logic side's handle to it.
//!
//! The logic thread commits transactions into a two-buffer inbox: a commit appends under a lock
//! held for the copy only; the render thread swaps the whole buffer for its empty spare at the
//! start of a frame (an O(1) swap; both buffers keep their capacity, so neither side allocates
//! in the steady state). Nothing the render thread does waits for the logic thread: a logic
//! thread stuck in a slow `update` holds no lock the render thread needs.
//!
//! With nothing animating and nothing committed the render thread parks on a condition variable
//! with no timeout: zero wakeups when idle.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::Instant;

use tiny_skia::Pixmap;

use crate::compositor::{Compositor, DrawCmd};
use crate::geom::{Px, Rect};
use crate::scene::{Content, Ids, LayerId, Op, Transaction};

/// When frames may be drawn. On Wayland: a `wl_surface.frame` callback (or a
/// `wp_presentation` feedback) per frame; in tests a simulated or wall clock.
pub trait FrameClock: Send + 'static {
    /// Blocks until the next frame may be drawn, and returns the time it will be shown at:
    /// animations are stepped to that time.
    fn next_frame(&mut self) -> Instant;

    /// Cuts a wait in `next_frame` short, from another thread (the render thread is told to
    /// quit, and is joined): none for a clock that never waits long.
    fn interrupter(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
        None
    }

    /// Nothing was shown this frame though something is on its way (an animation waiting out
    /// its delay, a driver between visible steps): with no frame callback asked for, the next
    /// `next_frame` would return at once, and the next, spinning a core on frames that show
    /// nothing. Waits until the next frame could be shown instead (about a refresh). Nothing
    /// for a clock that paces every frame itself.
    fn idle(&mut self) {}
}

/// One frame, handed to whoever puts it on screen: its draw list and what changed, and its
/// pixels when the CPU drew them ([`Sink::pixels`]).
pub struct Frame<'a> {
    /// Only these pixels changed since the previous frame (`wl_surface.damage_buffer`).
    pub damage: &'a [Px],
    pub draw_list: &'a [DrawCmd],
    pub time: Instant,
    comp: &'a Compositor,
}

impl<'a> Frame<'a> {
    /// The frame drawn by the CPU (only when the sink asked for pixels; else one pixel).
    pub fn pixmap(&self) -> &'a Pixmap {
        self.comp.pixmap()
    }

    /// What a layer of the draw list shows (its text, picture, ring or shape).
    pub fn content(&self, id: LayerId) -> Option<&'a Content> {
        self.comp.content(id)
    }

    /// The target's size, in pixels.
    pub fn size(&self) -> (u32, u32) {
        self.comp.size()
    }
}

/// Puts frames on screen (on Wayland: copy damage into the free shm buffer, attach, damage,
/// commit).
pub trait Sink: Send + 'static {
    /// Returns whether the frame reached the screen. A frame not shown (no buffer free) is
    /// owed: the thread presents again, damage or not, until one is, so a last frame (a layer
    /// gone, its blur with it) is never lost because nothing changed after it.
    fn present(&mut self, frame: Frame<'_>) -> bool;
    /// Whether frames are wanted drawn by the CPU ([`Frame::pixmap`]). A sink that draws the
    /// draw list itself (on the GPU) says no; asked before every frame, so it may change its
    /// mind (a GPU that failed hands back to the CPU, which then draws everything again).
    fn pixels(&mut self) -> bool {
        true
    }
    /// Commits the surface without a new picture, so state set on it elsewhere (an input
    /// region, a size, a blur region) takes effect. Only the render thread commits a surface it
    /// owns; this is how other changes reach the screen.
    fn commit(&mut self) {}

    /// Commits the surface with a pixel of damage and no new picture (`Client::toucher`): a
    /// compositor that repaints only for damage repaints what lies under or over it.
    fn touch(&mut self) {
        self.commit();
    }
    /// Frames are `width` × `height` from now on (the surface was resized).
    fn resize(&mut self, _width: u32, _height: u32) {}
}

/// A layer as the last presented frame showed it (Core Animation's presentation layer), for hit
/// testing during motion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Presented {
    pub id: LayerId,
    pub rect: Rect,
    pub clip: Px,
    pub opacity: f32,
}

#[derive(Default)]
struct Inbox {
    ops: Vec<Op>,
    quit: bool,
    /// A commit was asked for (`Client::commit_surface`).
    commit: bool,
    /// The surface's new size (`Client::resize`).
    resize: Option<(u32, u32)>,
    /// Everything to be drawn again (`Client::redraw_all`).
    redraw: bool,
    /// Nothing more is taken: the thread ended (a panic) or stopped draining (`MAX_PENDING`).
    refused: bool,
    /// A frame asked for with nothing committed (`Client::waker`: a driver's source has news).
    wake: bool,
    /// A commit with damage asked for (`Client::toucher`).
    touch: bool,
}

/// The most operations waiting for the render thread. A thread that drains its inbox takes
/// everything at each frame (a few thousand at most, a Settings page's first commit); one that
/// stopped (stuck in its driver or its compositor) would grow it without end. Past this the
/// queue is let go and the thread told to end; its host starts it again with a fresh view
/// (`Client::alive`), since a scene missing some of its operations cannot be drawn right.
const MAX_PENDING: usize = 1 << 18;

struct Shared {
    inbox: Mutex<Inbox>,
    wake: Condvar,
    presented: Mutex<Vec<Presented>>,
    frames: AtomicU64,
    /// The thread has ended (on its own: a panic, or told to by `MAX_PENDING`).
    ended: AtomicBool,
}

impl Shared {
    /// Takes no more operations, and lets go of those waiting.
    fn refuse(inbox: &mut Inbox) {
        inbox.refused = true;
        inbox.ops = Vec::new();
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The logic side: builds and commits transactions, reads back what is on screen.
pub struct Client {
    shared: Arc<Shared>,
    ids: Ids,
}

impl Client {
    pub fn create(
        &mut self,
        tx: &mut Transaction,
        parent: Option<LayerId>,
        content: Content,
    ) -> LayerId {
        self.ids.create(tx, parent, content)
    }

    pub fn remove(&mut self, tx: &mut Transaction, id: LayerId) {
        self.ids.remove(tx, id);
    }

    /// Hands `tx` to the render thread, which shows all of it on one frame.
    pub fn commit(&self, mut tx: Transaction) {
        if tx.is_empty() {
            return;
        }
        let mut inbox = lock(&self.shared.inbox);
        if inbox.refused {
            return;
        }
        inbox.ops.append(&mut tx.ops);
        if inbox.ops.len() > MAX_PENDING {
            log::error!(
                "render thread: {} operations waiting, it stopped drawing; ended to start again",
                inbox.ops.len()
            );
            Shared::refuse(&mut inbox);
            inbox.quit = true;
        }
        drop(inbox);
        self.shared.wake.notify_one();
    }

    /// Whether the render thread still runs. One that ended on its own (a panic while drawing,
    /// or told to end after it stopped draining: `MAX_PENDING`) draws nothing more and takes
    /// no more commits; its host starts another for the surface.
    pub fn alive(&self) -> bool {
        !self.shared.ended.load(Ordering::Acquire)
    }

    /// The surface is now `width` × `height` (a window the compositor resized): the thread
    /// draws at that size from its next frame, all of it, with no new thread.
    pub fn resize(&self, width: u32, height: u32) {
        lock(&self.shared.inbox).resize = Some((width, height));
        self.shared.wake.notify_one();
    }

    /// Asks the render thread to draw all of its surface again (the fonts changed).
    pub fn redraw_all(&self) {
        lock(&self.shared.inbox).redraw = true;
        self.shared.wake.notify_one();
    }

    /// Asks the render thread to commit its surface (state set on it elsewhere waits for a
    /// commit). Done with the next frame, or on its own if nothing is drawn.
    pub fn commit_surface(&self) {
        lock(&self.shared.inbox).commit = true;
        self.shared.wake.notify_one();
    }

    /// [`Client::commit_surface`] as a function of its own, for whoever changes the surface's
    /// state elsewhere to call the moment it does (no round trip through the logic side).
    pub fn committer(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            lock(&shared.inbox).commit = true;
            shared.wake.notify_one();
        }
    }

    /// A commit of the surface with a pixel of damage and nothing drawn, as a function of its
    /// own, for another thread to call each time it commits a surface under this one that the
    /// compositor repaints only for this one's damage (Hyprland's lock screen: it repaints when
    /// the lock surface commits damage, never for its subsurfaces: `lock::live`). A frame drawn
    /// meanwhile carries it.
    pub fn toucher(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            lock(&shared.inbox).touch = true;
            shared.wake.notify_one();
        }
    }

    /// A frame without a commit, as a function of its own for whatever feeds a [`Driver`]
    /// (`Op::Drive`) to call when it has news: a thread parked with its drivers at rest steps
    /// them again. Cheap when the thread is running anyway.
    ///
    /// [`Driver`]: crate::Driver
    pub fn waker(&self) -> impl Fn() + Send + Sync + 'static {
        let shared = self.shared.clone();
        move || {
            lock(&shared.inbox).wake = true;
            shared.wake.notify_one();
        }
    }

    /// The layer as last presented, if it was drawn.
    pub fn presented(&self, id: LayerId) -> Option<Presented> {
        lock(&self.shared.presented)
            .iter()
            .find(|p| p.id == id)
            .copied()
    }

    /// The topmost drawn layer under a point, as presented (a click lands on what it sees).
    pub fn hit_test(&self, x: f32, y: f32) -> Option<LayerId> {
        lock(&self.shared.presented)
            .iter()
            .rev()
            .find(|p| {
                p.opacity > 0.0
                    && p.rect.contains(x, y)
                    && p.clip.contains(x.floor() as i32, y.floor() as i32)
            })
            .map(|p| p.id)
    }

    /// Frames presented so far.
    pub fn frames(&self) -> u64 {
        self.shared.frames.load(Ordering::Relaxed)
    }
}

/// Owns the render thread; dropping it stops and joins the thread.
pub struct RenderThread {
    shared: Arc<Shared>,
    join: Option<JoinHandle<()>>,
    /// Ends its clock's wait for the compositor (`FrameClock::interrupter`).
    interrupt: Option<Box<dyn Fn() + Send + Sync>>,
}

impl RenderThread {
    /// Tells the thread to end, cutting its wait for the compositor short (a thread waiting
    /// for a frame callback that a closing surface never gets).
    fn stop(&self) {
        lock(&self.shared.inbox).quit = true;
        self.shared.wake.notify_one();
        if let Some(i) = &self.interrupt {
            i();
        }
    }

    /// Ends the thread without waiting for it here: it lets go of its surface and GPU context
    /// on its own (the driver can block for milliseconds doing that: a panel's close held the
    /// UI thread ~9 ms, 2026-11-23), and `then` runs on a helper thread once it has. For a
    /// surface that is gone (its lease keeps it alive until the thread lets go); a surface
    /// another thread takes over next must be dropped instead, which waits.
    pub fn release(mut self, then: impl FnOnce() + Send + 'static) {
        self.stop();
        if let Some(j) = self.join.take() {
            let _ = std::thread::Builder::new()
                .name("kestrel-reap".into())
                .spawn(move || {
                    let _ = j.join();
                    then();
                });
        }
    }
}

impl Drop for RenderThread {
    fn drop(&mut self) {
        self.stop();
        // Waited for here: its surface is taken over next (`release` does not wait).
        if let Some(j) = self.join.take() {
            let _ = j.join();
        }
    }
}

/// Called first on every render thread, before it draws (the shell raises the thread's
/// scheduling priority there).
static ON_START: std::sync::OnceLock<fn()> = std::sync::OnceLock::new();

/// Sets what every render thread calls as it starts (once; later calls are ignored).
pub fn on_thread_start(f: fn()) {
    let _ = ON_START.set(f);
}

/// What a thread that draws calls first (`on_thread_start`): the render threads and the live
/// wallpapers' (`live::Live`).
pub(crate) fn thread_started() {
    if let Some(f) = ON_START.get() {
        f();
    }
}

/// Starts a render thread drawing a `width` × `height` scene, paced by `clock`, presenting to
/// `sink`.
pub fn spawn(
    width: u32,
    height: u32,
    clock: impl FrameClock,
    sink: impl Sink,
) -> std::io::Result<(Client, RenderThread)> {
    let comp = Compositor::new(width, height)
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "bad scene size"))?;
    let shared = Arc::new(Shared {
        inbox: Mutex::new(Inbox::default()),
        wake: Condvar::new(),
        presented: Mutex::new(Vec::new()),
        frames: AtomicU64::new(0),
        ended: AtomicBool::new(false),
    });
    let s = shared.clone();
    let interrupt = clock.interrupter();
    let join = std::thread::Builder::new()
        .name("kestrel-render".into())
        .spawn(move || {
            thread_started();
            // A panic while shaping, rasterising or presenting ends this surface's drawing
            // only: its scene, clock and sink go as it unwinds (the surface and GPU context
            // let go), what was queued for it is let go and nothing more is taken (before,
            // the frozen surface's queue grew for as long as the shell ran), and the host
            // sees it ended and starts the surface again (`Client::alive`).
            let ran = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                run(&s, comp, clock, sink);
            }));
            if let Err(e) = ran {
                let why = e
                    .downcast_ref::<&str>()
                    .map(|s| (*s).to_string())
                    .or_else(|| e.downcast_ref::<String>().cloned())
                    .unwrap_or_else(|| "unknown error".into());
                log::error!("render thread ended by a panic: {why}");
            }
            Shared::refuse(&mut lock(&s.inbox));
            s.ended.store(true, Ordering::Release);
        })?;
    Ok((
        Client {
            shared: shared.clone(),
            ids: Ids::new(),
        },
        RenderThread {
            shared,
            join: Some(join),
            interrupt,
        },
    ))
}

/// Milliseconds since the trace's clock started (its first use): every trace line carries it, so
/// steps on different threads line up (a panel asked for, configured, first presented).
pub fn trace_ms() -> f64 {
    static START: std::sync::LazyLock<Instant> = std::sync::LazyLock::new(Instant::now);
    START.elapsed().as_secs_f64() * 1e3
}

/// Whether every frame is logged (`KESTREL_TRACE=1`): its size, how long since the frame before
/// (or that it is the first after a rest), how long drawing it took and how much changed. What
/// "no lag" is checked with: a panel's open-to-screen time, an animation's dropped frames.
pub fn tracing() -> bool {
    static ON: std::sync::LazyLock<bool> =
        std::sync::LazyLock::new(|| std::env::var_os("KESTREL_TRACE").is_some());
    *ON
}

/// The thread's end: the scene first, then the surface, so the pictures its layers held are let
/// go before the surface hands its GPU context back (`Renderer::forget_scene` deletes those no
/// one else holds; dropped in parameter order the surface went first and kept them all).
fn quit(comp: Compositor, sink: impl Sink) {
    drop(comp);
    drop(sink);
}

fn run(shared: &Shared, mut comp: Compositor, mut clock: impl FrameClock, mut sink: impl Sink) {
    let mut spare: Vec<Op> = Vec::new();
    // The trace's last presented frame, and whether the thread rested since.
    let mut last: Option<Instant> = None;
    let mut rested = true;
    let mut commit;
    let mut touch;
    // The last frame drawn did not reach the screen (see `Sink::present`).
    let mut owed = false;
    // The CPU drew the last frame (its pixels are kept until the sink stops wanting them).
    let mut pixels = true;
    loop {
        // Parked until there is something to draw (no timeout: no wakeups while idle).
        {
            let mut inbox = lock(&shared.inbox);
            let mut parked = false;
            while inbox.ops.is_empty()
                && !inbox.quit
                && !inbox.commit
                && !inbox.redraw
                && inbox.resize.is_none()
                && !inbox.wake
                && !inbox.touch
                && !comp.busy()
                && !owed
            {
                parked = true;
                inbox = shared
                    .wake
                    .wait(inbox)
                    .unwrap_or_else(PoisonError::into_inner);
            }
            inbox.wake = false;
            if parked {
                comp.reset_clock();
                rested = true;
            }
            if inbox.quit {
                drop(inbox);
                return quit(comp, sink);
            }
        }
        // Then the frame: the compositor's go-ahead for it first (the last frame's callback),
        // and only then what was committed, everything committed up to now, so a change made
        // while the thread waited (hover during a morph, a key while a list glides) is in this
        // frame, not the next one (latched as late as possible, as Mutter's frame clock and
        // Android's Choreographer run the frame's updates after the vsync, not before the
        // wait). The time is when this frame will be shown: animations are stepped to it.
        let time = clock.next_frame();
        {
            let mut inbox = lock(&shared.inbox);
            if inbox.quit {
                drop(inbox);
                return quit(comp, sink);
            }
            std::mem::swap(&mut inbox.ops, &mut spare);
            commit = std::mem::take(&mut inbox.commit);
            touch = std::mem::take(&mut inbox.touch);
            if std::mem::take(&mut inbox.redraw) {
                comp.redraw_all();
            }
            if let Some((w, h)) = inbox.resize.take()
                && comp.resize(w, h)
            {
                sink.resize(w, h);
            }
        }
        comp.apply(spare.drain(..));
        let started = Instant::now();
        // KESTREL_GPU_CHECK: the CPU draws every frame too, for the GPU's to be compared with.
        let gpu = !sink.pixels();
        let wanted = !gpu || crate::gpu::checking();
        if pixels && !wanted {
            // The GPU draws from now on: the whole surface, at once.
            comp.release_pixels();
            comp.invalidate();
        }
        pixels = wanted;
        if comp.frame_for(time, pixels) || owed {
            let drawn = started.elapsed();
            // A present commits too: it carries whatever state is pending.
            owed = !sink.present(Frame {
                damage: comp.damage(),
                draw_list: comp.draw_list(),
                time,
                comp: &comp,
            });
            shared.frames.fetch_add(1, Ordering::Relaxed);
            if tracing() {
                let changed: i64 = comp
                    .damage()
                    .iter()
                    .map(|d| i64::from(d.x1 - d.x0) * i64::from(d.y1 - d.y0))
                    .sum();
                let since = match last {
                    Some(t) if !rested => format!("{:.1} ms", (started - t).as_secs_f64() * 1e3),
                    _ => "first".into(),
                };
                let (w, h) = comp.size();
                // On the GPU the drawing is in the present: counted to its end.
                let drawn = if gpu { started.elapsed() } else { drawn };
                // Where: the box around what changed (what keeps a surface busy).
                let at = comp.damage().iter().fold(Px::EMPTY, |a, d| a.union(d));
                log::info!(
                    "{:.1} frame {w}x{h}{}: after {since}, drawn {:.2} ms, {changed} px changed in {},{} {}x{}",
                    trace_ms(),
                    if gpu { " (gpu)" } else { "" },
                    drawn.as_secs_f64() * 1e3,
                    at.x0,
                    at.y0,
                    at.width(),
                    at.height(),
                );
            }
            last = Some(started);
            rested = false;
        } else {
            if touch {
                sink.touch();
            } else if commit {
                sink.commit();
            }
            // Nothing shown, and so no frame callback to wait for: still busy, the next frame
            // waits its turn rather than being drawn at once (`FrameClock::idle`).
            if comp.busy() {
                clock.idle();
            }
        }
        // Never waits for the logic side: if it is reading, this frame's values are skipped.
        if let Ok(mut p) = shared.presented.try_lock() {
            p.clear();
            p.extend(
                comp.draw_list()
                    .iter()
                    .filter(|c| !c.leaving)
                    .map(|c| Presented {
                        id: c.layer,
                        rect: c.rect,
                        clip: c.clip,
                        opacity: c.opacity,
                    }),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Prop;
    use std::time::Duration;

    /// A clock that never says a frame may be drawn until it is interrupted (a surface whose
    /// compositor stopped answering), or one that lets every frame through at once.
    struct Clock(Option<Arc<(Mutex<bool>, Condvar)>>);

    impl FrameClock for Clock {
        fn next_frame(&mut self) -> Instant {
            if let Some(gate) = &self.0 {
                let mut open = lock(&gate.0);
                while !*open {
                    open = gate.1.wait(open).unwrap_or_else(PoisonError::into_inner);
                }
            }
            Instant::now()
        }

        fn interrupter(&self) -> Option<Box<dyn Fn() + Send + Sync>> {
            let gate = self.0.clone()?;
            Some(Box::new(move || {
                *lock(&gate.0) = true;
                gate.1.notify_all();
            }))
        }
    }

    /// A sink that panics at its first frame (a bug in drawing), or shows every frame.
    struct Panicky(bool);

    impl Sink for Panicky {
        fn present(&mut self, _: Frame<'_>) -> bool {
            assert!(!self.0, "drawing went wrong");
            true
        }
    }

    fn wait_until(what: &str, f: impl Fn() -> bool) {
        let end = Instant::now() + Duration::from_secs(5);
        while !f() {
            assert!(Instant::now() < end, "never: {what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn a_layer(client: &mut Client) -> Transaction {
        let mut tx = Transaction::new();
        let r = client.create(&mut tx, None, Content::Rect);
        tx.frame(r, Rect::new(0.0, 0.0, 10.0, 10.0), None);
        tx
    }

    /// A thread that panics while drawing ends on its own (the process goes on), says so to
    /// its host, and takes no more commits: nothing grows for a surface nobody draws.
    #[test]
    fn a_render_thread_that_panics_ends_and_takes_nothing_more() {
        let (mut client, thread) = spawn(40, 40, Clock(None), Panicky(true)).expect("thread");
        assert!(client.alive());
        let tx = a_layer(&mut client);
        client.commit(tx);
        wait_until("the thread ended", || !client.alive());
        for _ in 0..1000 {
            let tx = a_layer(&mut client);
            client.commit(tx);
        }
        let inbox = lock(&client.shared.inbox);
        assert!(inbox.refused);
        assert!(inbox.ops.is_empty() && inbox.ops.capacity() == 0);
        drop(inbox);
        // Its host lets it go at once (it has already ended).
        drop(thread);
    }

    /// A thread that stopped draining (stuck waiting for a frame that never comes): the queue
    /// stops at `MAX_PENDING`, is let go, and the thread is told to end, so its host starts
    /// the surface again.
    #[test]
    fn a_stuck_render_thread_has_a_bounded_queue() {
        let gate = Arc::new((Mutex::new(false), Condvar::new()));
        let (mut client, thread) =
            spawn(40, 40, Clock(Some(gate.clone())), Panicky(false)).expect("thread");
        let mut tx = a_layer(&mut client);
        let id = client.create(&mut tx, None, Content::Rect);
        client.commit(tx);
        // Stuck in `next_frame` (changes are taken after the frame wait, so the first commit
        // waits in the inbox with the rest: the bound counts it too).
        let mut most = 0;
        for i in 0..MAX_PENDING / 256 + 2 {
            let mut tx = Transaction::new();
            for _ in 0..512 {
                tx.set(id, Prop::Opacity, (i % 2) as f32);
            }
            client.commit(tx);
            most = most.max(lock(&client.shared.inbox).ops.len());
        }
        assert!(most <= MAX_PENDING, "{most} waiting");
        {
            let inbox = lock(&client.shared.inbox);
            assert!(inbox.refused && inbox.quit && inbox.ops.is_empty());
        }
        // Let through: it sees it was told to end, and does.
        *lock(&gate.0) = true;
        gate.1.notify_all();
        wait_until("the thread ended", || !client.alive());
        drop(thread);
    }
}
