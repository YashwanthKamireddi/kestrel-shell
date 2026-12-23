//! Surfaces kestrel draws and commits itself (docs/design/CORE.md), handed over by the vendored
//! runtime once configured (`kestrel_runtime::hand_over`; it never draws them, `App::redraw_key`):
//! still surfaces (`Stills`: the wallpaper, the screen frame, the space reservations, the click
//! catcher) shown once per change with no thread; the bars (`Bars`), the panels' and the
//! banner's cards (`Panels`) and ordinary windows (`Windows`) each on a render thread with a
//! view on kestrel's own core (`kestrel_ui`).

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use kestrel_runtime::SurfaceId;
use kestrel_scene::tiny_skia::Pixmap;
use kestrel_scene::wayland::Target;
use kestrel_scene::{Client, Content, LayerId, Op, Rect, RenderThread, Transaction};

/// A process's threads at a raised scheduling priority (`services::rtkit`): the calling thread
/// (its UI thread: each process's `boot` runs on it) and every render thread as it starts.
/// `gpu_now`: the GPU is started now (the shell: its bars show at once), else with the first
/// surface (the prompt and the lock, which may show nothing for hours: they held an EGL
/// display and three GL contexts, 3 driver threads, from boot; their first frame is the
/// CPU's either way).
pub(crate) fn priority<M: Send + 'static>(gpu_now: bool) -> kestrel_runtime::Task<M> {
    kestrel_scene::on_thread_start(crate::services::rtkit::raise_this_thread);
    // A GL context is made only once its thread's raise is answered: Mesa's driver thread
    // for it (`gdrv0`, the GL calls the render threads queue) is created then, and inherits
    // that level (it ran at nice 0 under the raised render threads it serves).
    kestrel_scene::on_context(crate::services::rtkit::wait_this_thread_raised);
    // Marked changes on screen (a bar's first frame, an input's frame): `latency`.
    kestrel_scene::on_lit(crate::latency::lit);
    // And every live wallpaper's decode thread: it needs little CPU but must wake on time
    // with every core busy (docs/LIVE-WALLPAPER.md, Measurements).
    kestrel_video::on_thread_start(crate::services::rtkit::raise_this_thread);
    // The thread that creates the others (render threads, live wallpapers, helpers), made now,
    // before the GPU's driver or the video decoder load: a thread created on this one while a
    // library loads waits for the whole load (`kestrel_scene::starter`).
    kestrel_scene::starter::prepare();
    // On the GPU unless the config says not (each process: the shell, the lock, the prompt).
    kestrel_scene::gpu::set_enabled(crate::config::load().gpu);
    // The compositor's globals bound (and the GPU started) now, off this thread, not when the
    // first bar is made.
    if let Some(conn) = kestrel_runtime::connection() {
        kestrel_scene::wayland::prepare(&conn, gpu_now);
    }
    crate::services::rtkit::raise_this_thread();
    kestrel_runtime::Task::future(crate::services::rtkit::serve()).discard()
}

const INTER_REGULAR: &[u8] = include_bytes!("../../assets/fonts/kestrel-Inter-Regular.ttf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/kestrel-Inter-SemiBold.ttf");
const INTER_DISPLAY_REGULAR: &[u8] =
    include_bytes!("../../assets/fonts/kestrel-InterDisplay-Regular.ttf");
const INTER_DISPLAY_SEMIBOLD: &[u8] =
    include_bytes!("../../assets/fonts/kestrel-InterDisplay-SemiBold.ttf");

/// The scene gets the shell's fonts (once): its typefaces and the icon font.
pub(crate) fn fonts() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let fonts = [
            INTER_REGULAR,
            INTER_SEMIBOLD,
            INTER_DISPLAY_REGULAR,
            INTER_DISPLAY_SEMIBOLD,
            crate::ui::icon::BYTES,
        ];
        kestrel_scene::text::set_coverage(crate::look::coverage);
        // fontconfig read (its config and cache) on a thread of its own now, not by the first
        // text that needs a fallback (~25 ms on the UI thread).
        let _ = std::thread::Builder::new()
            .name("kestrel-fontconfig".into())
            .spawn(|| {
                let _ = fontconfig::Fontconfig::new();
            });
        // The text face is the family every run without one of its own is set in
        // (`theme::text::Face::Text`).
        kestrel_scene::text::register_fonts(&fonts, crate::theme::text::TEXT_FAMILY);
    });
}

/// What a view's handlers sent, as the shell takes it: each the surfaces' own message
/// (`app::Message::Panel`, which the shell maps to its own where a surface asks it).
pub(crate) fn asked(out: crate::ui::core::Outbox) -> Vec<crate::app::Message> {
    out.messages
        .into_iter()
        .map(crate::app::Message::Panel)
        .collect()
}

mod bars;
mod input;
mod live;
mod panels;

mod stills;
mod vis;
mod windows;

pub use crate::shell::surface::{Card, Lift, Still};
pub use bars::{Bars, Chrome};
use input::ui_input;
pub use live::{Lives, Want};
pub use panels::{Panels, Shown};
pub use stills::Stills;
pub use windows::Windows;

/// A key the core view does not use, for the panel's own key handler on surface `id`.
fn to_panel(
    id: SurfaceId,
    k: kestrel_runtime::keyboard::key::Named,
    shift: bool,
) -> Vec<crate::app::Message> {
    panel_key(k, shift)
        .map(|key| {
            vec![crate::app::Message::Panel(crate::panels::Message::Key(
                id, key,
            ))]
        })
        .unwrap_or_default()
}

/// A named key as the panels take it (`panels::Key`).
fn panel_key(k: kestrel_runtime::keyboard::key::Named, shift: bool) -> Option<crate::panels::Key> {
    use crate::panels::Key;
    use kestrel_runtime::keyboard::key::Named as N;
    Some(match k {
        // Shift held: rows marked on the way (`panels::Key::Mark`).
        N::ArrowUp if shift => Key::Mark(-1),
        N::ArrowDown if shift => Key::Mark(1),
        // Shift held: what the keys chose moved that way (`panels::Key::Move`).
        N::ArrowLeft if shift => Key::Move(-1),
        N::ArrowRight if shift => Key::Move(1),
        N::ArrowUp => Key::Up,
        N::ArrowDown => Key::Down,
        N::ArrowLeft => Key::Left,
        N::ArrowRight => Key::Right,
        N::Tab if shift => Key::BackTab,
        N::Tab => Key::Tab,
        N::PageUp => Key::PageUp,
        N::PageDown => Key::PageDown,
        N::Home => Key::Home,
        N::End => Key::End,
        N::Delete => Key::Delete,
        N::Backspace => Key::Backspace,
        N::Enter if shift => Key::ShiftEnter,
        N::Enter => Key::Enter,
        N::Space => Key::Space,
        // A right click from the keyboard.
        N::ContextMenu => Key::Actions,
        N::F10 if shift => Key::Actions,
        N::F2 => Key::Rename,
        _ => return None,
    })
}

/// How far a wheel notch or an arrow key scrolls a core panel's list, and a page key.
const SCROLL_LINE: f32 = 60.0;
const SCROLL_PAGE: f32 = 320.0;

/// A render thread let go of its surface: what it allocated in small pieces for it (its scene,
/// glyphs, shaped text; its font system too if the thread ended) is free but stays resident in
/// the allocator's arena; it is handed back to the system (measured: without this the shell held ~80 MB more after 45 panel opens, 2026-11-21).
pub(crate) fn trim() {
    // SAFETY: malloc_trim only returns free memory to the system.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// `trim` on a thread of its own, for the UI thread: `malloc_trim` walks every arena under
/// its lock and `madvise`s each free run, milliseconds with a large heap and more under
/// memory pressure (when it is asked for), which the UI thread spent in its update. The thread
/// is created by the starter (`kestrel_scene::starter`), not by the caller.
pub(crate) fn trim_off_thread() {
    drop(kestrel_scene::starter::start("kestrel-trim", trim));
}

/// Whether a surface whose render thread ended on its own (`Client::alive`: a panic while
/// drawing, or it stopped draining) is started again: its host lets the old one go (already
/// ended, so nothing is waited for) and takes the surface over afresh at this sync, as
/// Erlang's supervisors restart a child from a clean state. At most `MAX` times a minute for
/// each kind of surface (`what`): a thread that panics on every frame would otherwise be
/// restarted at every update; past that it stays as it last showed, and says so once.
fn revive(what: &'static str, client: &Client) -> bool {
    !client.alive() && may_restart(what, "its render thread ended")
}

/// Why a surface's view did not start.
enum NotStarted {
    /// The compositor has not configured it yet: asked again at the next sync.
    Waiting,
    /// Taking it over or starting its render thread failed: why.
    Failed(String),
}

/// Takes surface `id` over (drawing with blur behind) and starts its render thread: the client,
/// the thread and the surface's size. `what` names it in the watchdog's log
/// (`kestrel_scene::stuck`).
fn take_over(what: &str, id: SurfaceId) -> Result<(Client, RenderThread, (u32, u32)), NotStarted> {
    fonts();
    let h = kestrel_runtime::hand_over(id).ok_or(NotStarted::Waiting)?;
    let (w, ht) = h.size;
    let mut target = Target::new(&h.conn, h.surface, w, ht)
        .map_err(|e| NotStarted::Failed(format!("surface not taken over: {e}")))?
        .leased(h.lease)
        .with_blur();
    // A layer surface is placed by its render thread, with the frame drawn for the place
    // (`kestrel_scene::Place`).
    if let Some(p) = h.placer {
        target = target.placed(Box::new(move |at: kestrel_scene::Place| {
            p.place(at.size, at.margin);
        }));
    }
    let (clock, sink) = target.split();
    let (client, thread) = kestrel_scene::spawn(w, ht, clock, sink)
        .map_err(|e| NotStarted::Failed(format!("render thread not started: {e}")))?;
    client.set_name(format!("{what} ({w}x{ht})"));
    // Its keyboard or input region changed reaches the screen with a commit from its thread at
    // once (`kestrel_runtime::set_committer`).
    kestrel_runtime::set_committer(id, client.committer());
    Ok((client, thread, h.size))
}

/// A host's surfaces whose start failed (`NotStarted::Failed`). Each failure is said once
/// through `guard`, and the surface is tried again only within `may_restart`'s limit: before,
/// "not configured yet" and a real failure were one `None`, so a failure was tried and logged
/// at every sync, many times a second, while the surface stayed blank unsaid (QA 2026-12-05).
#[derive(Default)]
pub(crate) struct Starts(std::collections::HashSet<SurfaceId>);

impl Starts {
    /// Surface `id`'s view from `start`, unless an earlier failure has used up its kind's
    /// tries for now.
    fn start<V>(
        &mut self,
        what: &'static str,
        id: SurfaceId,
        start: impl FnOnce() -> Result<V, NotStarted>,
    ) -> Option<V> {
        if self.0.contains(&id) && !may_restart(what, "it could not start") {
            return None;
        }
        match start() {
            Ok(v) => {
                self.0.remove(&id);
                Some(v)
            }
            Err(NotStarted::Waiting) => None,
            Err(NotStarted::Failed(why)) => {
                crate::guard::not_started(format!("The {what}: {why}"));
                self.0.insert(id);
                None
            }
        }
    }

    /// Forgets surfaces that are gone.
    fn keep(&mut self, live: impl Fn(SurfaceId) -> bool) {
        self.0.retain(|id| live(*id));
    }
}

/// Whether a surface of kind `what` that ended or could not start (`why`) may be started
/// again now (`revive`'s limit: `MAX` times a minute per kind).
fn may_restart(what: &'static str, why: &str) -> bool {
    use std::time::{Duration, Instant};
    const MAX: usize = 5;
    const WITHIN: Duration = Duration::from_secs(60);
    static RESTARTS: std::sync::Mutex<Vec<(&str, Instant)>> = std::sync::Mutex::new(Vec::new());
    static GAVE_UP: std::sync::Mutex<Vec<&str>> = std::sync::Mutex::new(Vec::new());
    let now = Instant::now();
    let Ok(mut r) = RESTARTS.lock() else {
        return false;
    };
    r.retain(|(_, at)| now.duration_since(*at) < WITHIN);
    if r.iter().filter(|(w, _)| *w == what).count() >= MAX {
        if GAVE_UP.lock().is_ok_and(|mut g| {
            let new = !g.contains(&what);
            if new {
                g.push(what);
            }
            new
        }) {
            log::error!("{what}: {why} again and again; not started again for now");
        }
        return false;
    }
    r.push((what, now));
    // The budget refilled: a later give-up is said again (once it was said only the first
    // time in a session: QA 2026-12-05).
    if let Ok(mut g) = GAVE_UP.lock() {
        g.retain(|w| *w != what);
    }
    log::warn!("{what}: {why}; the surface is started again");
    true
}

/// A render thread with no screen behind it, for tests: frames come at once and go nowhere.
#[cfg(test)]
pub(crate) fn headless(w: u32, h: u32) -> (Client, RenderThread) {
    struct Now;
    impl kestrel_scene::FrameClock for Now {
        fn next_frame(&mut self) -> std::time::Instant {
            std::time::Instant::now()
        }
    }
    struct Nowhere;
    impl kestrel_scene::Sink for Nowhere {
        fn present(&mut self, _: kestrel_scene::Frame<'_>) -> bool {
            true
        }
    }
    fonts();
    kestrel_scene::spawn(w, h, Now, Nowhere).expect("a headless render thread")
}
