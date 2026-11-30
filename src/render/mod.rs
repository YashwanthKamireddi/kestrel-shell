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
    // And every live wallpaper's decode thread: it needs little CPU but must wake on time
    // with every core busy (docs/LIVE-WALLPAPER.md, Measurements).
    kestrel_video::on_thread_start(crate::services::rtkit::raise_this_thread);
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

/// The scene gets the shell's fonts (once): its typeface and the icon font.
pub(crate) fn fonts() {
    static DONE: OnceLock<()> = OnceLock::new();
    DONE.get_or_init(|| {
        let fonts = [
            crate::theme::RUBIK_MEDIUM,
            crate::theme::RUBIK_SEMIBOLD,
            crate::theme::RUBIK_BOLD,
            crate::ui::icon::BYTES,
            crate::theme::CLOCK_FONT,
        ];
        kestrel_scene::text::set_coverage(crate::look::coverage);
        // fontconfig read (its config and cache) on a thread of its own now, not by the first
        // text that needs a fallback (~25 ms on the UI thread).
        let _ = std::thread::Builder::new()
            .name("kestrel-fontconfig".into())
            .spawn(|| {
                let _ = fontconfig::Fontconfig::new();
            });
        kestrel_scene::text::register_fonts(&fonts, crate::theme::FONT_NAME);
    });
}

mod bars;
mod input;
mod live;
mod panels;

/// The key of what a card adds under the row it grew from (the island's card): it fades as the
/// card heads back (`panels::PanelView::retarget_into`).
pub const CARD_BODY: &str = "card-body";
mod stills;
mod vis;
mod windows;

pub use bars::Bars;
use input::ui_input;
pub use live::{Lives, Want};
pub use panels::{Morph, Panels, Shown};
pub use stills::Stills;
pub use windows::Windows;

/// A picture for a layer: `rgba` (straight alpha, `w` × `h`) premultiplied, as tiny-skia
/// draws it.
pub fn pixmap(w: u32, h: u32, mut rgba: Vec<u8>) -> Option<Arc<Pixmap>> {
    for px in rgba.as_chunks_mut::<4>().0 {
        let a = u16::from(px[3]);
        if a < 255 {
            for c in &mut px[..3] {
                *c = ((u16::from(*c) * a + 127) / 255) as u8;
            }
        }
    }
    let size = kestrel_scene::tiny_skia::IntSize::from_wh(w, h)?;
    Pixmap::from_vec(rgba, size).map(Arc::new)
}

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

/// A render thread ended: what it allocated in small pieces (its font system, glyphs, shaped
/// text) is free but stays resident in the allocator's arena; it is handed back to the system
/// (measured: without this the shell held ~80 MB more after 45 panel opens, 2026-11-21).
pub(crate) fn trim() {
    // SAFETY: malloc_trim only returns free memory to the system.
    unsafe {
        libc::malloc_trim(0);
    }
}

/// Whether a surface whose render thread ended on its own (`Client::alive`: a panic while
/// drawing, or it stopped draining) is started again: its host lets the old one go (already
/// ended, so nothing is waited for) and takes the surface over afresh at this sync, as
/// Erlang's supervisors restart a child from a clean state. At most `MAX` times a minute for
/// each kind of surface (`what`): a thread that panics on every frame would otherwise be
/// restarted at every update; past that it stays as it last showed, and says so once.
fn revive(what: &'static str, client: &Client) -> bool {
    !client.alive() && may_restart(what)
}

/// Whether a surface of kind `what` whose thread ended may be started again now (`revive`'s
/// limit: `MAX` times a minute per kind).
fn may_restart(what: &'static str) -> bool {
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
            log::error!("{what}: its render thread keeps ending; not started again for now");
        }
        return false;
    }
    r.push((what, now));
    log::warn!("{what}: its render thread ended; the surface is started again");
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

fn spring(token: (f32, f32)) -> Option<kestrel_scene::Motion> {
    crate::motion::tuning()
        .spring(token)
        .map(kestrel_scene::Motion::spring)
}
