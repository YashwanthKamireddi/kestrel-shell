//! The lock screen (`kestrel lock`): its own small process, as the prompt process is
//! (docs/ARCHITECTURE.md, Stability), started by the idle manager (`kestrel idle`) on logind's
//! `Lock` (docs/LOCK.md, docs/IDLE.md).
//!
//! It locks the session with the Wayland session lock protocol (ext-session-lock-v1), the way
//! swaylock and hyprlock do: the compositor hides everything and gives input only to this
//! process's lock surfaces, one per output. If this process crashes or is killed, the session
//! stays locked (the compositor's guarantee, not ours). It unlocks only after PAM accepts the
//! password (`pam::Accepted`, which only a successful check can produce), and exits.
//!
//! Its screens are drawn by kestrel's own core (`kestrel_ui`, one render thread per screen, the
//! host `render::Bars`), as the shell's bar and panels are; kestrel's runtime runs the loop, the
//! lock protocol and the keyboard. A screen's keys reach the app as input events (`key_input`). If a screen's drawing never starts, the keys
//! still work: the password can be typed and unlocks as ever (the compositor keeps the session
//! hidden either way).
//!
//! Nothing here blocks the UI thread: PAM runs on a blocking thread (pam_unix waits about two
//! seconds after a wrong password), the wallpaper is read on another,
//! and Esc gives up on a check that never answers.
//!
//! What it shows, in one centred column and nothing in the corners (as macOS's and iOS's lock
//! screens; a pick B from a picture, 2026-11-28): the date over a large light clock; the
//! weather last read, Wi-Fi and the battery under it; the music; the password field near the
//! bottom. No account picture, keyboard layout or power buttons (one user, one
//! layout; the machine sleeps by its lid and keys). The readers behind it (UPower,
//! NetworkManager, MPRIS) run in the background and may fail or go away: none of them is on
//! the password's path, which is the compositor and PAM alone.
//!
//! Standby (`kestrel lock --standby`, kestrel-lockd.service): the same process kept running
//! and ready, connected, its GPU and fonts up and the wallpaper decoded, locking nothing until
//! told to on its socket (`wake_standby`), as macOS keeps its login window ready. Told, it asks
//! for the lock and draws its first frame with everything prepared (a fresh process spent
//! 65-128 ms on its first frame: starting, the GPU, the fonts, the wallpaper); unlocked, it
//! wipes what was typed and waits again. Whoever locks asks the standby first and starts a lock
//! screen of its own when none answers in `WAKE_WITHIN`: a missing or stuck standby never keeps
//! the screen from locking.

// The lock is on the design kit (DESIGN-SYSTEM §16): text by role, room, heights, widths and
// corners by the kit's types (clippy.toml).
#![deny(clippy::disallowed_methods)]

mod live;
mod pam;
mod secret;
mod state;

use crate::theme::{Height, Ink, Role, Scheme, Space, Surface, Width, text, tok};
use crate::ui::control::Kind;
use crate::ui::core::{View, kind, rgba, send};
use crate::ui::icon::Icon;
use crate::ui::{self, Kit, Shape, Well, fmt};
use kestrel_runtime::{LockEvent, OutputEvent, OutputId, Subscription, SurfaceId, Task};
use kestrel_scene::tiny_skia::Pixmap;
use kestrel_ui::el;
use state::{Effect, Input, Lock, Session, Status};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The wallpaper is shown sharp, as macOS and iOS show it behind their lock screens: the
/// shell's screen-sized copy as it is, or a picture file brought to at most this width. A
/// blurred 480-pixel copy under a flat veil of the base colour read as a grey wash (a
/// report 2026-12-01).
const MAX_WIDTH: u32 = 3840;
/// The shade over the picture, top to bottom as (part of the height, strength): strong behind
/// the date and clock, gone through the middle, back under the field, on eased curves (a pick
/// A, 2026-12-03). Two straight gradients made a visible band where they met (audit).
/// The dim over the frosted picture (lock v2, docs/design/LOCK-REDESIGN-2026-12-19.md), by the user's
/// look (`theme::glass`): frost lets the picture's colour through (GNOME 49 dims its lock's to
/// 0.65, Plasma 6 to 0.7, Apple's HIG a 35 % layer over bright content); black lies far down
/// under solid panes, as the shell's black bar. An earlier blurred lock under a flat veil read
/// as a grey wash (a report 2026-12-01): the blurred copy keeps its colour (`frosted`'s
/// saturation, as Plasma's 1.5), and the veil is lighter.
const DIM_FROST: f32 = 0.30;
const DIM_BLACK: f32 = 0.72;
/// Where the column begins, as a part of the height: the clock about a third down (GNOME).
const TOP: f32 = 0.20;
/// How long the prompt stays with nothing typed after the last key or pointer (Plasma: 10 s).
const AWAKE: std::time::Duration = std::time::Duration::from_secs(10);
/// The password field's height (a pick A: a 48 px field, the 34 px one read as cheap beside
/// the clock), and a typed dot's size: the field's text is `Body`, whose line is 16; a dot is
/// half of it, on the 4 px grid.
const FIELD_H: Height = Height::Row2;
const DOT: f32 = 8.0;
/// The clock's AM or PM: the date's role, on the digits' baseline (as Windows' lock sets it),
/// so the lock keeps its three text sizes and its one display figure (DESIGN-SYSTEM §1.9).
const PERIOD: Role = Role::TitleL;
/// Inter's ascent less its descent, in ems (both cuts alike: hhea 1984 and −494 of 2048,
/// read with fontTools), which is also its cap height. A line's box centres the font's
/// ascent-to-descent span (cosmic-text's `LayoutRun::line_y`), so its baseline is half the
/// line plus half this span below the box's top.
const INTER_SPAN: f32 = (1984.0 - 494.0) / 2048.0;
/// At most this many notifications on the lock (then how many more).
const NOTES: usize = 3;
/// The first frame waits for the wallpaper at most this long (a slow or broken file never
/// holds the lock back).
const HOLD: std::time::Duration = std::time::Duration::from_millis(300);
/// With a live wallpaper, the first frame waits for its first picture at most this long: the
/// clip is decoded from the key picture before the desktop's place, most of its pictures left
/// out (250-450 ms for a 4K clip, its key pictures 8 s apart: rig 2026-12-04); past it the
/// still shows and gives way to the clip when it comes. 600 ms was passed at every lock when
/// every picture on the way was decoded (journal 2026-12-04).
const HOLD_LIVE: std::time::Duration = std::time::Duration::from_millis(800);
/// How long after an unlock the standby lets go of the lock's screens and video.
const REST_AFTER: std::time::Duration = std::time::Duration::from_millis(80);
/// At most this many dots for the typed characters: as many as fit the dots' room in the
/// field (320 less the field's inset and two 32 px slots and their gaps: 224 px; a dot and a
/// gap are 12, so 18 fit with room; 18 at 9 px and 6 between once ran under the Enter button,
/// audit 2026-12-03).
const MAX_DOTS: usize = 18;

/// Set when the compositor refused the lock (another lock screen holds the session).
static REFUSED: AtomicBool = AtomicBool::new(false);

/// How long a locker waits for the standby's yes before starting a lock screen itself.
pub const WAKE_WITHIN: std::time::Duration = std::time::Duration::from_millis(300);

/// Who asked the standby to lock: answered once the lock is asked for (`arm`), so a standby too
/// stuck to lock never says yes and the asker locks by itself.
#[derive(Clone)]
pub struct Reply(Arc<std::sync::Mutex<Option<tokio::sync::oneshot::Sender<()>>>>);

impl std::fmt::Debug for Reply {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

impl Reply {
    fn yes(&self) {
        if let Some(tx) = self.0.lock().ok().and_then(|mut t| t.take()) {
            let _ = tx.send(());
        }
    }
}

pub struct App {
    lock: Lock,
    scheme: Scheme,
    /// The login name PAM checks.
    user: String,
    /// Whose session this is, as the field's name: the account's full name, else the login
    /// name (`pam::current_user`).
    name: String,
    surfaces: HashMap<OutputId, SurfaceId>,
    /// The screens, drawn on the core.
    host: crate::render::Bars,
    wallpaper: Option<Arc<Pixmap>>,
    /// The wallpaper frosted (`frosted`): what the screens show behind the words, the same at
    /// rest and while typing (no compositor blur reaches a lock surface).
    backdrop: Option<Arc<Pixmap>>,
    /// The screens may be drawn: the wallpaper is in, or there is none, or `HOLD` has passed.
    /// Until then nothing is drawn, so the first frame is the whole lock screen (it drew plain
    /// colour first and the wallpaper a moment later: a flash at every lock, a report
    /// 2026-11-23; Noctalia's `holdFirstFrameUntil` waits for its wallpaper the same way).
    ready: bool,
    /// When the lock started (the log says how long the first frame waited).
    started: std::time::Instant,
    now: chrono::DateTime<chrono::Local>,
    /// `[clock] format`: the clock in 12 h with AM/PM, or 24 h.
    clock: crate::ui::fmt::ClockFormat,
    /// The temperature's units (`weather_units`).
    units: crate::ui::fmt::Units,
    /// devtools: check against the stand-in password instead of PAM.
    preview: bool,
    /// What the status line and the music show, as their readers last said.
    power: Option<crate::services::power::State>,
    net: Option<crate::services::network::State>,
    media: crate::services::mpris::State,
    /// Counts the music's updates (`Message::MediaReady` applies only the latest).
    media_seen: u64,
    /// How many characters were sent to be checked: their dots stay, dimmed, while the check
    /// runs (the field went empty at Enter until the answer came).
    sent: usize,
    /// When a key or the pointer last woke the prompt (`prompting`): it shows from then until
    /// `AWAKE` passes with nothing typed.
    woke: Option<std::time::Instant>,
    /// The weather the shell last read (its cache file).
    weather: Option<crate::services::web::Weather>,
    /// The live wallpaper playing under the screens (`live`).
    live: live::LockLive,
    /// `[live] fps`.
    live_fps: u32,
    /// `[live] pause` holds the clip on battery.
    battery_holds: bool,
    /// The desktop is being told where the lock's clip is (`live::hand_back`); an accepted
    /// password waits for that (at most `live::HAND_BACK`) in `held_unlock`.
    handing: bool,
    held_unlock: Option<pam::Accepted>,
    /// When the desktop was last told where the lock's clip is: it plays on from there in
    /// step, under the lock, for `live::HANDED_FOR`, so it is not told again meanwhile.
    handed: Option<std::time::Instant>,
    /// What came in since the session was locked (`notes`), newest last, and the history
    /// file's time when it was read (read again when it changes).
    notes: Vec<crate::services::notifications::Notification>,
    notes_read: Option<std::time::SystemTime>,
    locked_since: std::time::SystemTime,
    /// The desktop's wallpaper as it was the moment the lock was asked for, by output name
    /// (`live::open`): the lock's first frame, until its own clip is in step.
    frames: HashMap<String, Arc<Pixmap>>,
    /// Each screen's output name (`frames`).
    names: HashMap<OutputId, String>,
    /// Kept running between locks (`--standby`): unlocked, it waits again instead of ending.
    standby: bool,
    /// The lock is asked for or held (a lock screen not on standby always is).
    armed: bool,
    /// The screens known, for the standby to cover when told to lock.
    outputs: Vec<OutputId>,
    /// The one-lock-screen guard (`single_instance`), held while armed.
    instance: Option<std::fs::File>,
    /// Which wallpaper file the decoded picture is, and when it was written (a standby decodes
    /// again only when it changed).
    wallpaper_stamp: Option<(String, Option<std::time::SystemTime>)>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Session(LockEvent),
    Output(OutputEvent),
    /// A key, and whether Caps Lock is on.
    Key(Input, bool),
    /// Whether Caps Lock is on, changed.
    Modifiers(bool),
    Verdict(u64, pam::Verdict),
    /// The wallpaper's still and its frosted copy (`frosted`), or why there is none (the path
    /// and the reason).
    Wallpaper(Result<(Arc<Pixmap>, Option<Arc<Pixmap>>), String>),
    /// `HOLD` has passed: draw, wallpaper or not.
    Ready,
    Tick,
    /// A screen may now be drawn: taken over in this update's sync.
    Configured,
    /// Something else on a screen: nothing to do.
    Nothing,
    /// The pointer on a screen (its buttons: the music's, the power ones).
    Pointer(
        SurfaceId,
        kestrel_runtime::Event,
        Option<kestrel_runtime::Point>,
    ),
    Power(crate::services::power::State),
    Net(Box<crate::services::network::State>),
    Media(crate::services::mpris::State),
    /// The music, its covers decoded.
    MediaReady(u64, crate::services::mpris::State),
    /// The live wallpaper opened (none: it cannot play here; the still shows).
    LiveOpened(live::Opened),
    /// A live picture is on the screens (false: it failed; the still shows).
    /// A screen's (lock surface's) live picture started drawing, or failed.
    LiveOn(SurfaceId, bool),
    /// Unlocked a moment ago: back on standby (`rest`).
    Rest,
    /// The notification history as the shell saved it last (`notes`).
    Notes(Vec<crate::services::notifications::Notification>),
    /// The desktop has the lock's picture (or did not answer in time): an accepted password
    /// unlocks now.
    HandedBack,
    /// Lock now (the standby's socket), answered once the lock is asked for.
    Wake(Reply),
    /// The desktop's wallpaper as it is now, by output name (`App::frames`).
    Frames(HashMap<String, Arc<Pixmap>>),
    /// systemd's watchdog: the loop is alive (`watchdog::alive`).
    Alive,
}

#[cfg(feature = "devtools")]
fn preview_on() -> bool {
    std::env::var("KESTREL_PREVIEW").is_ok_and(|v| v == "lock")
}

#[cfg(not(feature = "devtools"))]
fn preview_on() -> bool {
    false
}

fn boot(user: String, name: String, standby: bool) -> (App, Task<Message>) {
    let scheme = crate::prompt::look();
    let config = crate::config::load();
    let app = App {
        lock: Lock::default(),
        scheme,
        user,
        name,
        surfaces: HashMap::new(),
        host: crate::render::Bars::named("lock"),
        wallpaper: None,
        backdrop: None,
        ready: config.wallpaper.is_none(),
        started: std::time::Instant::now(),
        now: chrono::Local::now(),
        clock: config.clock.format,
        units: config.weather_units,
        preview: preview_on(),
        power: None,
        net: None,
        media: crate::services::mpris::State::default(),
        media_seen: 0,
        sent: 0,
        woke: None,
        weather: crate::services::web::cached_weather(),
        live: live::LockLive::default(),
        live_fps: config.live.fps,
        battery_holds: config.live.pauses_for("battery"),
        handing: false,
        held_unlock: None,
        handed: None,
        notes: Vec::new(),
        notes_read: None,
        frames: HashMap::new(),
        names: HashMap::new(),
        locked_since: std::time::SystemTime::now(),
        standby,
        armed: !standby,
        outputs: Vec::new(),
        instance: None,
        wallpaper_stamp: wallpaper_stamp(config.wallpaper.as_deref()),
    };
    let mut app = app;
    if standby {
        // Started again while the session is still locked (the standby ended mid-lock and
        // systemd restarted it): it locks again at once, taking the session over from the lock
        // that died (Hyprland's `allow_session_lock_restore`). Without this the user was left on the
        // compositor's "lock screen died" page, with only a text console to get back in
        // (audit 2026-12-03).
        if locked_marker().is_some_and(|m| m.exists()) {
            log::warn!("the session was left locked: locking again");
            let lock = arm(&mut app);
            return (
                app,
                Task::batch([
                    lock,
                    load_wallpaper(config.wallpaper),
                    crate::render::priority(true),
                ]),
            );
        }
        // Ready for a lock: the wallpaper decoded and the GPU up; nothing locked.
        log::info!("lock screen on standby");
        return (
            app,
            Task::batch([
                load_wallpaper(config.wallpaper),
                crate::render::priority(true),
            ]),
        );
    }
    let live_open = live::open(config.wallpaper.clone(), &config.live, on_battery(&app));
    app.live.expected = live_open.is_some();
    let hold = if app.live.expected { HOLD_LIVE } else { HOLD };
    // The lock first: nothing else is waited for before the screen is locked.
    let task = Task::batch([
        kestrel_runtime::task::lock_session(),
        load_wallpaper(config.wallpaper),
        live_open.unwrap_or_else(Task::none),
        Task::perform(tokio::time::sleep(hold), |()| Message::Ready),
        // The GPU started now, beside the lock request and the wallpaper's read: the lock
        // always shows at once (unlike the prompt, which may never show a window). Started
        // with its first surface, after the wallpaper's wait, it was ready only 180-400 ms
        // into the lock (rig, busy machine), so its first frames were drawn by the CPU
        // (61-186 ms for the whole screen).
        crate::render::priority(true),
    ]);
    (app, task)
}

/// The wallpaper, sharp, read off the UI thread (the shell's screen-sized copy when it has
/// one; this process never writes the shell's cache).
fn load_wallpaper(path: Option<String>) -> Task<Message> {
    let Some(path) = path else {
        return Task::none();
    };
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let path = crate::config::expand(&path);
                let mut img = match crate::app::wallpaper::wallpaper_cache_read(&path) {
                    Some((img, _)) => img,
                    // A clip's still is the shell's to make (its first picture, cached).
                    None if crate::shell::live::kind_of(&path).is_some() => {
                        return Err(format!(
                            "{}: a clip the shell has cached no still for",
                            path.display()
                        ));
                    }
                    None => image::open(&path).map_err(|e| format!("{}: {e}", path.display()))?,
                };
                if img.width() > MAX_WIDTH {
                    let h = (u64::from(MAX_WIDTH) * u64::from(img.height())
                        / u64::from(img.width().max(1)))
                    .max(1) as u32;
                    img = img.resize_exact(MAX_WIDTH, h, image::imageops::FilterType::CatmullRom);
                }
                let rgba = img.into_rgba8();
                let (w, h) = rgba.dimensions();
                let frost = frosted(&rgba);
                let still = crate::ui::picture_rgba(w, h, rgba.into_raw()).ok_or_else(|| {
                    format!("{}: a picture of {w}x{h} can't be made", path.display())
                })?;
                Ok((still, frost))
            })
            .await
            .map_err(|e| e.to_string())
            .flatten()
        },
        Message::Wallpaper,
    )
}

/// Which wallpaper file `path` names and when it was last written.
fn wallpaper_stamp(path: Option<&str>) -> Option<(String, Option<std::time::SystemTime>)> {
    let path = path?;
    let modified = std::fs::metadata(crate::config::expand(path))
        .and_then(|m| m.modified())
        .ok();
    Some((path.to_string(), modified))
}

/// The standby told to lock: what may have changed since it last locked read again (colours,
/// the clock's format, the temperature's units, the weather, the wallpaper if its file
/// changed), the lock asked for, then its screens made, in that order (a lock surface needs
/// the lock). Nothing is shown on standby, so reading the config at each lock is all a change
/// to it needs (no watch: the standby wakes for nothing).
fn arm(app: &mut App) -> Task<Message> {
    if app.armed {
        return Task::none();
    }
    let Some(instance) = single_instance() else {
        log::info!("another lock screen holds the session: not locking");
        return Task::none();
    };
    app.instance = instance;
    app.armed = true;
    app.frames.clear();
    app.lock = Lock::default();
    app.sent = 0;
    // The next lock opens at rest.
    app.woke = None;
    app.handing = false;
    app.held_unlock = None;
    app.handed = None;
    app.notes.clear();
    app.notes_read = None;
    app.locked_since = std::time::SystemTime::now();
    app.started = std::time::Instant::now();
    app.now = chrono::Local::now();
    app.scheme = crate::prompt::look();
    app.weather = crate::services::web::cached_weather();
    let config = crate::config::load();
    app.clock = config.clock.format;
    app.units = config.weather_units;
    app.live_fps = config.live.fps;
    app.battery_holds = config.live.pauses_for("battery");
    let mut tasks = vec![kestrel_runtime::task::lock_session()];
    let stamp = wallpaper_stamp(config.wallpaper.as_deref());
    let have_still = if stamp == app.wallpaper_stamp {
        app.wallpaper.is_some() || config.wallpaper.is_none()
    } else {
        app.wallpaper_stamp = stamp;
        app.wallpaper = None;
        app.backdrop = None;
        tasks.push(load_wallpaper(config.wallpaper.clone()));
        config.wallpaper.is_none()
    };
    let live_open = live::open(config.wallpaper.clone(), &config.live, on_battery(app));
    app.live.expected = live_open.is_some();
    app.live.on.clear();
    // The prepared still is the first frame at once; a live wallpaper's, the desktop's picture
    // of this moment (`Message::Frames`, some 30 ms), else its first picture (at most
    // `HOLD_LIVE`).
    app.ready = have_still && !app.live.expected;
    if !app.ready {
        let hold = if app.live.expected { HOLD_LIVE } else { HOLD };
        tasks.push(Task::perform(tokio::time::sleep(hold), |()| Message::Ready));
    }
    tasks.extend(live_open);
    for output in app.outputs.clone() {
        let (id, task) = kestrel_runtime::task::new_lock_surface(output);
        app.surfaces.insert(output, id);
        tasks.push(task);
    }
    log::info!("locking from standby");
    Task::batch(tasks)
}

/// Whether the live wallpaper holds still for the battery (`[live] pause`).
fn on_battery(app: &App) -> bool {
    app.battery_holds && app.power.as_ref().is_some_and(|p| p.on_battery)
}

/// Back on standby after an unlock or a refused lock: what was typed is wiped (the old state's
/// secret goes with it), the screens are gone (the compositor took them with the lock), the
/// guard let go; the prepared wallpaper and GPU stay.
fn rest(app: &mut App) {
    app.armed = false;
    app.instance = None;
    app.surfaces.clear();
    app.live.release();
    // The desktop's pictures (8 MB a screen) go with the lock.
    app.frames.clear();
    app.lock = Lock::default();
    app.sent = 0;
    app.handing = false;
    app.held_unlock = None;
    app.handed = None;
    app.notes.clear();
    app.notes_read = None;
    app.locked_since = std::time::SystemTime::now();
    log::info!("lock screen on standby");
}

/// Says the session is locked by kestrel, for a lock screen started again after one died
/// mid-lock (`boot`): `$XDG_RUNTIME_DIR/kestrel-locked-<display>`, there from the lock until the
/// unlock (the runtime dir goes with the session, so a reboot never finds it).
fn locked_marker() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    Some(std::path::Path::new(&dir).join(format!("kestrel-locked-{}", display.replace('/', "_"))))
}

fn set_locked_marker(on: bool) {
    let Some(path) = locked_marker() else {
        return;
    };
    let r = if on {
        std::fs::write(&path, b"")
    } else {
        match std::fs::remove_file(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            r => r,
        }
    };
    if let Err(e) = r {
        log::warn!("lock: the locked marker ({}): {e}", path.display());
    }
}

/// The standby's socket: `$XDG_RUNTIME_DIR/kestrel-lock-<display>.sock`.
fn standby_socket() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR")?;
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    Some(
        std::path::Path::new(&dir).join(format!("kestrel-lock-{}.sock", display.replace('/', "_"))),
    )
}

/// Asks the standby lock screen to lock, waiting at most `within` for its yes (given once the
/// lock is asked for). False when none runs or it did not answer: the caller locks by itself.
/// Blocking: off any UI thread.
pub fn wake_standby(within: std::time::Duration) -> bool {
    standby_socket().is_some_and(|path| wake_at(&path, within))
}

/// `wake_standby` on the socket at `path`.
fn wake_at(path: &std::path::Path, within: std::time::Duration) -> bool {
    use std::io::{Read, Write};
    let Ok(mut s) = std::os::unix::net::UnixStream::connect(path) else {
        return false;
    };
    if s.set_read_timeout(Some(within)).is_err() || s.set_write_timeout(Some(within)).is_err() {
        return false;
    }
    if s.write_all(b"lock\n").is_err() {
        return false;
    }
    let _ = s.shutdown(std::net::Shutdown::Write);
    let mut reply = String::new();
    let _ = s.read_to_string(&mut reply);
    reply.trim() == "ok"
}

/// The standby's socket, as messages: each `lock` asked becomes a `Wake`, answered `ok` once
/// the lock is asked for (nothing if it never is).
fn standby_listener() -> impl futures::Stream<Item = Message> {
    kestrel_runtime::stream::channel(4, async |mut out| {
        use futures::SinkExt;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let Some(path) = standby_socket() else {
            log::error!("lock standby: no runtime directory; lockers start their own");
            return;
        };
        let _ = std::fs::remove_file(&path);
        let listener = match tokio::net::UnixListener::bind(&path) {
            Ok(l) => l,
            Err(e) => {
                log::error!("lock standby: {}: {e}", path.display());
                return;
            }
        };
        loop {
            let mut stream = match listener.accept().await {
                Ok((s, _)) => s,
                // Said, and a breath before the next: a lasting error (no descriptors left)
                // spun a whole core here (QA 2026-12-05).
                Err(e) => {
                    log::error!("lock standby: accept: {e}");
                    tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                    continue;
                }
            };
            let mut buf = [0u8; 16];
            let n = match tokio::time::timeout(WAKE_WITHIN, stream.read(&mut buf)).await {
                Ok(Ok(n)) => n,
                _ => continue,
            };
            // "lock" ("lock open" from an idle manager of 2026-12-04, the same now).
            if !matches!(
                std::str::from_utf8(&buf[..n]).map(str::trim),
                Ok("lock" | "lock open")
            ) {
                continue;
            }
            let (tx, rx) = tokio::sync::oneshot::channel();
            if out
                .send(Message::Wake(Reply(Arc::new(std::sync::Mutex::new(Some(
                    tx,
                ))))))
                .await
                .is_err()
            {
                return;
            }
            tokio::spawn(async move {
                if tokio::time::timeout(WAKE_WITHIN, rx)
                    .await
                    .is_ok_and(|r| r.is_ok())
                {
                    let _ = stream.write_all(b"ok\n").await;
                }
            });
        }
    })
}

/// A button on a screen was pressed (the kit's buttons send the shell's commands): the
/// music's controls.
fn act(app: &mut App, cmd: &str) -> Task<Message> {
    use crate::services::mpris::Command;
    let bus = app.media.main().map(|p| p.bus.clone());
    let media = |c: Command| Task::future(crate::services::mpris::command(c)).discard();
    match (cmd, bus) {
        ("media previous", Some(b)) => media(Command::Previous(b)),
        ("media play-pause", Some(b)) => media(Command::PlayPause(b)),
        ("media next", Some(b)) => media(Command::Next(b)),
        ("submit", _) => {
            app.sent = app.lock.input.chars();
            let e = app.lock.key(Input::Submit);
            effect(app, e)
        }
        _ => Task::none(),
    }
}

/// Tells the desktop where the lock's clip is (`live::hand_back`), unless it was told within
/// `live::HANDED_FOR`: it opens its own there and plays it on under the lock, in step (Hyprland
/// draws the session under the lock: `misc:session_lock_xray`), and the unlock dissolves into
/// it. Told only at Enter, the unlock waited up to 0.8 s on the dots for it (rig 2026-12-04).
fn hand_back(app: &mut App) -> Task<Message> {
    if app.handed.is_some_and(|t| t.elapsed() < live::HANDED_FOR) {
        return Task::none();
    }
    let Some(at) = app.live.position().filter(|_| !app.live.on.is_empty()) else {
        return Task::none();
    };
    app.handing = true;
    app.handed = Some(std::time::Instant::now());
    live::hand_back(at)
}

/// Carries out what the lock state decided.
fn effect(app: &mut App, e: Effect) -> Task<Message> {
    match e {
        Effect::None => Task::none(),
        Effect::Check(n, password) => {
            let user = app.user.clone();
            let preview = app.preview;
            let check = Task::perform(
                async move {
                    tokio::task::spawn_blocking(move || check(&user, password, preview))
                        .await
                        .unwrap_or_else(|_| pam::Verdict::Failed("The check stopped".into()))
                },
                move |v| Message::Verdict(n, v),
            );
            // The desktop readies the lock's picture under it if it was not told on the first
            // key (`hand_back`): unlocked, it shows on from there.
            Task::batch([check, hand_back(app)])
        }
        // Once the desktop has the lock's picture (never later than `live::HAND_BACK`).
        Effect::Unlock(proof) if app.handing => {
            app.held_unlock = Some(proof);
            Task::none()
        }
        Effect::Unlock(proof) => unlock(app, proof),
    }
}

#[cfg(feature = "devtools")]
fn check(user: &str, password: secret::Secret, preview: bool) -> pam::Verdict {
    if preview {
        pam::preview(password)
    } else {
        pam::authenticate(user, password)
    }
}

#[cfg(not(feature = "devtools"))]
fn check(user: &str, password: secret::Secret, _preview: bool) -> pam::Verdict {
    pam::authenticate(user, password)
}

/// The only way to unlock: it takes PAM's proof. Unlocks, then ends the process (the loop
/// flushes the unlock before it stops), or, on standby, waits for the next lock. One cut to
/// the session, whose wallpaper is already on the lock's picture (`hand_back`): only the
/// windows and the bar come.
fn unlock(app: &mut App, _proof: pam::Accepted) -> Task<Message> {
    log::info!("unlocked");
    set_locked_marker(false);
    if app.standby {
        // The session first; the screens' video is let go after (joining its threads before
        // the unlock held the desktop back: audit 2026-12-03). Nothing is drawn meanwhile.
        app.armed = false;
        return Task::batch([
            kestrel_runtime::task::unlock_session(),
            Task::perform(tokio::time::sleep(REST_AFTER), |()| Message::Rest),
        ]);
    }
    Task::batch([
        kestrel_runtime::task::unlock_session(),
        kestrel_runtime::task::exit(),
    ])
}

pub fn update(app: &mut App, m: Message) -> Task<Message> {
    let task = handle(app, m);
    // Each configured screen's live surface, once the clip is open.
    let a = app.scheme.accent;
    app.live.attach(
        app.surfaces.values().copied(),
        [a.r, a.g, a.b],
        app.live_fps,
    );
    // Each screen with the view as it is now (differences only), once it can be whole.
    let live: Vec<(SurfaceId, OutputId)> = if app.ready && app.armed {
        app.surfaces.iter().map(|(o, s)| (*s, *o)).collect()
    } else {
        Vec::new()
    };
    let mut host = std::mem::take(&mut app.host);
    let _ = host.sync(&live, |o, w, h| Some(screen(app, o, w, h)));
    app.live.link(&host);
    app.host = host;
    task
}

fn handle(app: &mut App, m: Message) -> Task<Message> {
    match m {
        Message::Session(LockEvent::Locked) => {
            log::info!("session locked");
            set_locked_marker(true);
            let e = app.lock.locked();
            effect(app, e)
        }
        Message::Session(LockEvent::Finished) => {
            if app.lock.session() == Session::Asked {
                log::error!("the compositor refused the lock (another lock screen holds it)");
                REFUSED.store(true, Ordering::Relaxed);
            } else {
                log::warn!("the compositor ended the lock");
                set_locked_marker(false);
            }
            if app.standby {
                REFUSED.store(false, Ordering::Relaxed);
                rest(app);
                return Task::none();
            }
            kestrel_runtime::task::exit()
        }
        Message::Output(OutputEvent::Added(info)) => {
            if !app.outputs.contains(&info.id) {
                app.outputs.push(info.id);
            }
            app.names.insert(info.id, info.name.clone());
            // On standby the screens are only known until a lock is asked for.
            if !app.armed || app.surfaces.contains_key(&info.id) {
                return Task::none();
            }
            let (id, task) = kestrel_runtime::task::new_lock_surface(info.id);
            app.surfaces.insert(info.id, id);
            task
        }
        Message::Output(OutputEvent::Removed(output)) => {
            app.outputs.retain(|o| *o != output);
            app.names.remove(&output);
            match app.surfaces.remove(&output) {
                Some(id) => {
                    app.live.detach(id);
                    kestrel_runtime::task::destroy_layer_surface(id)
                }
                None => Task::none(),
            }
        }
        Message::Output(_) => Task::none(),
        Message::Key(input, caps) => {
            app.lock.caps_lock = caps;
            // Esc with nothing typed puts it back to rest; any other key wakes it (and is the
            // password's first character: `Lock::key`).
            app.woke = if matches!(input, Input::Clear) && app.lock.input.is_empty() {
                None
            } else {
                Some(std::time::Instant::now())
            };
            let typed = app.lock.input.chars();
            let e = app.lock.key(input);
            // The dots shown while checking: those of the password sent, only when one was (a
            // second Enter during a check set them to none: QA 2026-12-05).
            if matches!(e, Effect::Check(..)) {
                app.sent = typed;
            }
            let task = effect(app, e);
            // Typing: the desktop takes the clip over now, so it is in step by the time the
            // password is accepted and the unlock waits for nothing (`hand_back`).
            if app.lock.input.is_empty() {
                task
            } else {
                Task::batch([task, hand_back(app)])
            }
        }
        Message::Modifiers(caps) => {
            app.lock.caps_lock = caps;
            Task::none()
        }
        Message::Verdict(n, v) => {
            if matches!(v, pam::Verdict::Failed(_)) {
                log::warn!("password check failed: {v:?}");
            }
            let e = app.lock.verdict(n, v);
            effect(app, e)
        }
        Message::Wallpaper(w) => {
            // Why there is no picture is said every time, not only when the first frame was
            // still waiting, and at warn (a broken file made every lock plain with no reason
            // in the journal: QA 2026-12-05).
            if let Err(e) = &w {
                log::warn!("the wallpaper can't be shown: {e}; a plain colour behind the lock");
            }
            if !app.ready {
                log::info!(
                    "first frame held {} ms for the wallpaper",
                    app.started.elapsed().as_millis()
                );
            }
            let (still, frost) = match w {
                Ok((still, frost)) => (Some(still), frost),
                Err(_) => (None, None),
            };
            app.wallpaper = still;
            app.backdrop = frost;
            // A live wallpaper's first frame waits for its first picture instead (`LiveOn`).
            if !app.live.expected || !app.live.on.is_empty() {
                app.ready = true;
            }
            Task::none()
        }
        Message::Ready => {
            if !app.ready {
                log::warn!(
                    "the wallpaper was not ready in time: drawn {}",
                    if app.wallpaper.is_some() {
                        "with its still"
                    } else {
                        "without it"
                    }
                );
            }
            app.ready = true;
            Task::none()
        }
        Message::LiveOpened(live::Opened(show, frames)) => {
            if !app.armed {
                return Task::none();
            }
            let pictures = !frames.is_empty();
            if pictures {
                app.frames = frames;
            }
            if show.is_none() && !app.ready && (pictures || app.wallpaper.is_some()) {
                app.ready = true;
            }
            app.live.opened(show);
            Task::none()
        }
        Message::LiveOn(id, on) => {
            if on && !app.ready {
                log::info!(
                    "first frame held {} ms for the live wallpaper",
                    app.started.elapsed().as_millis()
                );
            }
            if on {
                app.live.on.insert(id);
            } else {
                app.live.on.remove(&id);
            }
            if on || app.wallpaper.is_some() {
                app.ready = true;
            }
            Task::none()
        }
        Message::Frames(frames) => {
            if !app.armed {
                return Task::none();
            }
            if !app.ready && !frames.is_empty() {
                log::info!(
                    "first frame: the desktop's picture, {} ms after the lock was asked",
                    app.started.elapsed().as_millis()
                );
                app.ready = true;
            }
            app.frames = frames;
            Task::none()
        }
        Message::Rest => {
            if !app.armed {
                rest(app);
            }
            Task::none()
        }
        Message::HandedBack => {
            app.handing = false;
            match app.held_unlock.take() {
                Some(proof) => unlock(app, proof),
                None => Task::none(),
            }
        }
        Message::Wake(reply) => {
            let task = arm(app);
            // Yes once the lock is asked for (or already held); a refused or impossible arm
            // stays unanswered, so the asker locks by itself.
            if app.armed {
                reply.yes();
            }
            task
        }
        Message::Tick => {
            app.now = chrono::Local::now();
            read_notes(app)
        }
        Message::Notes(list) => {
            let since = app.locked_since;
            app.notes = list
                .into_iter()
                .filter(|n| n.time >= since && n.app != "kestrel" && !n.progress)
                .collect();
            Task::none()
        }
        Message::Configured | Message::Nothing => Task::none(),
        Message::Alive => {
            // Its render threads count only while it locks or shows its screens: on standby
            // there is nothing to draw, and the loop proves itself alone.
            crate::watchdog::alive(app.armed || !app.surfaces.is_empty());
            Task::none()
        }
        Message::Pointer(id, e, at) => {
            // A press or the wheel wakes the prompt, as a key does (GNOME: "click or press a
            // key"); the pointer only entering or resting does not (the lock comes up under it).
            if matches!(
                e,
                kestrel_runtime::Event::Mouse(
                    kestrel_runtime::mouse::Event::ButtonPressed(_)
                        | kestrel_runtime::mouse::Event::WheelScrolled { .. }
                )
            ) {
                app.woke = Some(std::time::Instant::now());
            }
            let mut host = std::mem::take(&mut app.host);
            let asked = host.input(id, &e, at);
            app.host = host;
            Task::batch(asked.into_iter().filter_map(|m| match m {
                crate::app::Message::Panel(crate::panels::Message::Ipc(cmd)) => {
                    Some(act(app, &cmd))
                }
                _ => None,
            }))
        }
        Message::Power(p) => {
            app.power = Some(p);
            let held = on_battery(app);
            app.live.set_paused(held);
            Task::none()
        }
        Message::Net(n) => {
            app.net = Some(*n);
            Task::none()
        }
        // Its covers decoded off the UI thread first (a decode is 10-20 ms), as the shell's.
        Message::Media(m) => {
            app.media_seen += 1;
            let seen = app.media_seen;
            let cold: Vec<String> = m
                .players
                .iter()
                .filter_map(|p| p.art.clone())
                .filter(|a| !crate::panels::media::art_ready(a))
                .collect();
            if cold.is_empty() {
                app.media = m;
                return Task::none();
            }
            Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        cold.iter().for_each(|a| crate::panels::media::warm_art(a));
                    })
                    .await;
                    m
                },
                move |m| Message::MediaReady(seen, m),
            )
        }
        // Only the latest: an older state whose covers took longer never replaces a newer one.
        Message::MediaReady(seen, m) => {
            if seen == app.media_seen {
                app.media = m;
            }
            Task::none()
        }
    }
}

/// Whole minutes left of a lockout PAM spoke of (counted down by the clock's tick), if any.
fn locked_left(app: &App) -> Option<u64> {
    let until = app.lock.locked_until?;
    let left = until.checked_duration_since(std::time::Instant::now())?;
    Some(left.as_secs().div_ceil(60).max(1))
}

/// The status line under the field, in its ink: what went wrong, else that Caps Lock is on.
/// Empty keeps its height (nothing moves). An error's words are ink; its mark is the field's
/// edge in `bad` (DESIGN-SYSTEM §3.4: a state colours a mark, never the words beside it).
fn status_line(app: &App) -> (String, Ink) {
    match &app.lock.status {
        Status::Wrong(None) => ("Wrong password".into(), Ink::Primary),
        // Locked out (pam_faillock): its own words alone; "Wrong password" in front of them
        // read as if the password typed were wrong when even the right one is refused.
        Status::Wrong(Some(_)) if locked_left(app).is_some() => {
            ("Too many tries: locked for a while".into(), Ink::Primary)
        }
        Status::Wrong(Some(why)) if why.to_lowercase().contains("locked") => {
            (why.clone(), Ink::Primary)
        }
        Status::Wrong(Some(why)) => (format!("Wrong password. {why}"), Ink::Primary),
        Status::Failed(why) => (format!("Could not check the password: {why}"), Ink::Primary),
        // No words while checking (as macOS): the dots dim until the answer.
        Status::None | Status::Checking if app.lock.caps_lock => {
            ("Caps Lock is on".into(), Ink::Secondary)
        }
        Status::None | Status::Checking => (String::new(), Ink::Secondary),
    }
}

/// The shell's one floating material (`modules::kit::frost`, the bar's pills): its dark tint
/// with a faint rim, denser than the bar's (`PILL`): no compositor blur reaches a lock
/// surface, and over the sharp wallpaper the bar's tint let a bright picture through the
/// words.
fn glass(s: Scheme, e: View, shape: Shape) -> View {
    // The user's look (`theme::glass`): a light frost on the frosted picture, or solid as the
    // shell's black sheets.
    let fill = if crate::theme::glass() {
        s.ink.scale_alpha(tok::TONAL)
    } else {
        s.base
    };
    e.shaped(shape)
        .fill(rgba(fill))
        // A surface's own edge, as kestrel 2's sheets draw theirs (`OUTLINE`).
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
}

/// The wallpaper frosted for the lock (no compositor blur reaches a lock surface): shrunk to an
/// eighth, blurred there and its colour raised a little (a blur greys a picture), drawn back
/// over the screen by the renderer's sampler. Made with the still, off the UI thread, before
/// the first frame (GNOME 49 blurs its lock's picture always, DankMaterialShell bakes it before
/// locking): the same at rest and while typing, nothing changing under the words.
fn frosted(rgba: &image::RgbaImage) -> Option<Arc<Pixmap>> {
    use image::imageops::{FilterType, blur, resize};
    let (w, h) = rgba.dimensions();
    let small = resize(rgba, (w / 8).max(1), (h / 8).max(1), FilterType::Triangle);
    let mut b = blur(&small, 6.0);
    for p in b.pixels_mut() {
        let [r, g, bl, a] = p.0.map(f32::from);
        let grey = 0.2126 * r + 0.7152 * g + 0.0722 * bl;
        let lift = |c: f32| (grey + (c - grey) * SATURATE).clamp(0.0, 255.0) as u8;
        p.0 = [lift(r), lift(g), lift(bl), a as u8];
    }
    let (sw, sh) = b.dimensions();
    crate::ui::picture_rgba(sw, sh, b.into_raw())
}

/// How much the frosted picture's colour is raised (Plasma's lock: saturation 1.5).
const SATURATE: f32 = 1.3;

/// Whether the prompt shows (lock v2): something typed or being checked, a lockout said, or a
/// key or the pointer within `AWAKE`; else the clock at rest. Typing is never cleared under the user:
/// what is typed keeps the prompt.
fn prompting(app: &App) -> bool {
    !app.lock.input.is_empty()
        || app.lock.is_checking()
        || locked_left(app).is_some()
        || app.woke.is_some_and(|t| t.elapsed() < AWAKE)
}

/// The prompt (lock v2): a small clock, the user's initial in the accent, the user's name, the field and its
/// line, in the clock's place (one slot: nothing jumps).
#[expect(
    clippy::disallowed_methods,
    reason = "the initial's circle is twice the kit's large well"
)]
fn prompt(app: &App) -> View {
    let s = app.scheme;
    let time = fmt::time(&app.now, app.clock);
    let initial: String = app
        .name
        .chars()
        .find(|c| c.is_alphanumeric())
        .map(|c| c.to_uppercase().collect())
        .unwrap_or_default();
    let d = 2.0 * Well::Large.px();
    let (said, said_ink) = status_line(app);
    ui::stack(Space::Related)
        .center_cross()
        .child(ui::figures(s, &time, Role::DisplayL, Ink::Primary).key("time"))
        .child(el().h(Space::Section.px()))
        .child(
            el().key("initial")
                .size(d, d)
                .shaped(Shape::Pill)
                .fill(rgba(s.accent))
                .center()
                .child(ui::text(s, initial, Role::DisplayL, Ink::OnAccent)),
        )
        .child(ui::text(s, app.name.as_str(), Role::Title, Ink::Primary).key("name"))
        .child(field(app))
        .child(
            el().tall(Height::Small)
                .child(ui::text(s, said, Role::Body, said_ink)),
        )
}

/// The password field: the kit's field (`ui::core::input`: a tonal box with a control's
/// corners, never a pill) on the lock's glass, with the typed dots (or the field's name) and
/// Enter as a tonal button at its end. A wrong password turns its edge `bad`.
#[expect(
    clippy::disallowed_methods,
    reason = "the Enter button, its slot's twin and the dots are squares of their own size"
)]
fn field(app: &App) -> View {
    let s = app.scheme;
    let checking = app.lock.is_checking();
    // While checking: the dots sent, until the next attempt is being typed (kept, `Lock::key`).
    let n = if checking && app.lock.input.is_empty() {
        app.sent
    } else {
        app.lock.input.chars()
    };
    // The placeholder and the dots are two layers in one place, so nothing moves when the
    // first key is typed or the field is cleared after a wrong password (they took each
    // other's place in the row: a jump at every Enter, a report).
    let placeholder = el()
        .layer()
        .key("placeholder")
        .center()
        .child(match locked_left(app) {
            // A fact (how long the lockout lasts): never in the faint ink.
            Some(m) => ui::text(
                s,
                format!(
                    "Try again in {}",
                    fmt::span(std::time::Duration::from_secs(m * 60)).as_str()
                ),
                Role::Body,
                Ink::Secondary,
            ),
            // Named by whose session it is, above it (`screen`): no words inside it (no
            // hint text, AUDIT-SURFACES §3 #10).
            None => el(),
        });
    let dot = rgba(if checking { s.ink_dim } else { s.ink });
    let dots = el().layer().key("dots").center().child(
        ui::row(Space::Tight)
            .center_cross()
            // A dot per key typed; while the password is checked they are dimmed.
            .children((0..n.min(MAX_DOTS)).map(|i| {
                el().key(format!("dot{i}"))
                    .size(DOT, DOT)
                    .shaped(Shape::Pill)
                    .fill(dot)
            })),
    );
    let mut inside = el().grow().h_full();
    inside = if n == 0 && !checking {
        inside.child(placeholder)
    } else {
        inside.child(dots)
    };
    // Enter, there while there is something to send, in its own place.
    let side = Height::Control.px();
    let slot = el().size(side, side);
    let go = if n > 0 && !checking {
        slot.child(
            kind(
                el().layer()
                    .key("go")
                    .shaped(Shape::Sized(Height::Control))
                    .center()
                    .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Primary)),
                s,
                Kind::Tonal,
            )
            // Pressed, it sends the password as Enter does.
            .on_press(send(crate::panels::Message::Ipc("submit".into()))),
        )
    } else {
        slot
    };
    let wrong = matches!(app.lock.status, Status::Wrong(_) | Status::Failed(_));
    let edge = if wrong {
        s.bad
    } else {
        s.ink.scale_alpha(tok::OUTLINE)
    };
    let shape = Shape::Sized(FIELD_H);
    let tonal = ui::row(Space::Related)
        .wide(Width::Menu)
        .tall(FIELD_H)
        .inset(Space::Related, Space::Related)
        .center_cross()
        .shaped(shape)
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        // As wide as the button on the right, so the dots sit in the middle.
        .child(el().size(side, side))
        .child(inside)
        .child(go);
    glass(s, el().child(tonal), shape)
        .border(tok::HAIR, rgba(edge))
        .key("field")
}

/// The music playing (or paused), under the clock: one quiet pill in the lock's own glass, as
/// the password field is, with the cover, the title over the artist, and previous, play/pause
/// and next as the kit's ghost buttons (a fill only under the pointer). No accent block and no wash
/// of the cover's colour: on a lock screen the music is a footnote to the clock, as iOS's
/// compact player (a report 2026-11-28: the big tinted card read loud and out of place).
fn music(app: &App) -> Option<View> {
    let s = app.scheme;
    let p = app.media.main().filter(|p| !p.title.is_empty())?;
    // The cover in a mark's well, its corners concentric with the card it sits on; with no
    // cover, the music glyph's well in the same place with the same corners.
    let px = Well::Large.px();
    let cover = Shape::On(Surface::Card);
    let art = crate::ui::cover(
        s,
        crate::panels::media::art_pixmap(p, px, cover.radius()),
        px,
        cover.radius(),
    );
    // A row's title over its second line, each cut at the room the buttons leave.
    let words = ui::stack(Space::None)
        .grow()
        .child(ui::text_cut(s, p.title.as_str(), Role::Body, Ink::Primary))
        .children(
            (!p.artist.is_empty())
                .then(|| ui::text_cut(s, p.artist.as_str(), Role::Caption, Ink::Secondary)),
        );
    let body = ui::row(Space::Inset)
        .wide(Width::Panel)
        .inset(Surface::Card.inset(), Surface::Card.inset())
        .center_cross()
        .child(art)
        .child(words)
        // The Desk's transport, pressed as the lock's `media` commands.
        .child({
            use crate::panels::desk::column::{Transport, transport_of};
            transport_of(s, p, p.playing, |t| {
                crate::panels::Message::Ipc(
                    match t {
                        Transport::Previous => "media previous",
                        Transport::PlayPause => "media play-pause",
                        Transport::Next => "media next",
                    }
                    .into(),
                )
            })
        });
    Some(glass(s, body, Shape::Of(Surface::Card)).key("music"))
}

/// The notification history read again when the shell has saved it since (it saves on every
/// change; a stat a second while locked), off the UI thread, its icons made there too. The
/// file is sealed (`services::vault`): its key is asked of the keyring first if this process
/// has none, without a prompt (none can show above the lock, and the shell makes the key);
/// with none given nothing is shown, and why is in the log.
fn read_notes(app: &mut App) -> Task<Message> {
    if !app.armed {
        return Task::none();
    }
    let Some(file) = crate::history::file() else {
        return Task::none();
    };
    let changed = std::fs::metadata(&file).and_then(|m| m.modified()).ok();
    if changed.is_none() || changed == app.notes_read {
        return Task::none();
    }
    app.notes_read = changed;
    Task::perform(
        async {
            use crate::services::vault;
            if vault::key().is_none() {
                match vault::fetch(vault::Ask::READ).await {
                    Ok(k) => vault::set(k),
                    Err(why) => log::error!("lock: notifications not shown: {why}"),
                }
            }
            tokio::task::spawn_blocking(|| {
                let list = crate::history::list();
                // Only the newest few are shown: their icons are made here, not while drawing.
                for n in list.iter().rev().take(NOTES) {
                    crate::panels::notifications::warm(n);
                }
                list
            })
            .await
            .unwrap_or_default()
        },
        Message::Notes,
    )
}

/// What came in while locked, under the music: how many (lock v2; the cards with each title
/// and a line of it, a pick A of 2026-12-04, showed them to anyone at the screen).
fn notes(app: &App) -> Option<View> {
    // How many came in, never what they say: a locked screen is seen by anyone (GNOME shows
    // titles only, DankMaterialShell and iOS's default a count).
    if app.notes.is_empty() {
        return None;
    }
    let n = app.notes.len();
    let words = if n == 1 {
        "1 notification".to_string()
    } else {
        format!("{n} notifications")
    };
    Some(ui::text(app.scheme, words, Role::Body, Ink::Secondary).key("notes"))
}

/// The date: the long form, "Tuesday, 15 December" (DESIGN-SYSTEM §1.8: `title-l`).
fn date_line(app: &App) -> View {
    ui::text(
        app.scheme,
        fmt::date_long(&app.now),
        Role::TitleL,
        Ink::Primary,
    )
}

/// The baseline of a line set in `role`, under the top of its box (`INTER_SPAN`).
fn baseline(role: Role) -> f32 {
    (role.line() + INTER_SPAN * role.size()) / 2.0
}

/// `Role::Hero`'s share of the screen's height (DESIGN-SYSTEM §1.3: × 0.155).
const HERO_SHARE: f32 = 0.155;

/// How wide `words` are set in `role` (its size, weight, tracking and face, tabular), as
/// `ui::figures` draws them. 0 before the fonts are read.
fn width(words: &str, role: Role) -> f32 {
    let mut run = text::run(words, role.size(), role.weight())
        .tracked(role.tracking())
        .tabular();
    run.family = role.face().family();
    kestrel_scene::text::measure(&run).0
}

/// The clock's role on a `w` × `h` screen: a sixth of its height (`Role::Hero`), or smaller
/// where the widest time (tabular "00:00", with its AM or PM) would not fit its width less a
/// section's margin each side (a narrow portrait screen); never under the display size, so
/// its size is never 0 and its leading never undefined.
fn hero(app: &App, w: f32, h: f32) -> Role {
    let by_height = Role::Hero {
        screen: h.max(0.0).round() as u32,
    };
    let period = if app.clock == crate::ui::fmt::ClockFormat::H12 {
        width("AM", PERIOD).max(width("PM", PERIOD)) + Space::Related.px()
    } else {
        0.0
    };
    let room = w - 2.0 * Space::Section.px() - period;
    let needed = width("00:00", by_height);
    let size = if needed > room && needed > 0.0 {
        by_height.size() * room.max(0.0) / needed
    } else {
        by_height.size()
    };
    Role::Hero {
        screen: (size.max(Role::Display.size()) / HERO_SHARE).floor() as u32,
    }
}

/// The clock: Inter Display SemiBold (lock v2) (`Role::Hero`, sized by `hero`), its digits all one width,
/// in the user's clock's format. In 12 h its AM or PM follows at the date's size on the digits'
/// baseline, as Windows' lock screen sets it: at the digits' size it outweighed them (the
/// lead's check of wave 1C's shot, 2026-12-15).
fn clock(app: &App, w: f32, h: f32) -> View {
    let s = app.scheme;
    let hero = hero(app, w, h);
    let (digits, period) = fmt::time_parts(&app.now, app.clock);
    let digits = ui::figures(s, &digits, hero, Ink::Primary);
    match period {
        // Top-aligned, the period's box lowered by the difference of the two baselines.
        Some(period) => ui::row(Space::Related).start_cross().child(digits).child(
            el().at(0.0, (baseline(hero) - baseline(PERIOD)).round())
                .child(ui::figures(s, &period, PERIOD, Ink::Primary)),
        ),
        None => digits,
    }
}

/// One screen, `w` × `h` (lock v2, docs/design/LOCK-REDESIGN-2026-12-19.md): the wallpaper
/// frosted and dimmed in the user's look; at rest the date over a large clock, the weather, Wi-Fi and
/// the battery, the music and a count of the notifications; at a key or the pointer the prompt
/// in their place. One centred column, nothing in the corners.
#[expect(
    clippy::disallowed_methods,
    reason = "the screen's own size and the picture covering it"
)]
fn screen(app: &App, output: OutputId, w: f32, h: f32) -> View {
    let s = app.scheme;
    let mut root = el().size(w, h).clip();
    // This screen's live picture is drawing under its lock surface.
    let live_here = app
        .surfaces
        .get(&output)
        .is_some_and(|id| app.live.on.contains(id));
    // The frosted picture (`frosted`), the same at rest and while typing; before it is made,
    // the desktop's own picture of the moment the lock was asked for (`frames`), else the
    // still. A live wallpaper playing under the lock surface shows through instead (`live`).
    let frame = app
        .names
        .get(&output)
        .and_then(|n| app.frames.get(n))
        .or_else(|| app.frames.values().next())
        .cloned();
    let picture = app
        .backdrop
        .clone()
        .or(frame)
        .or_else(|| app.wallpaper.clone())
        .filter(|_| !live_here);
    let pictured = picture.is_some() || live_here;
    if let Some(p) = picture {
        let (pw, ph) = (p.width() as f32, p.height() as f32);
        let k = (w / pw.max(1.0)).max(h / ph.max(1.0));
        let (cw, ch) = (pw * k, ph * k);
        root = root.child(
            el().key("still").layer().child(
                kestrel_ui::image(p)
                    .size(cw, ch)
                    .at((w - cw) / 2.0, (h - ch) / 2.0),
            ),
        );
    }
    if pictured {
        // The user's look's dim over the whole picture, one flat layer (`DIM_FROST`, `DIM_BLACK`).
        let dim = if crate::theme::glass() {
            DIM_FROST
        } else {
            DIM_BLACK
        };
        root = root.child(el().key("dim").layer().fill(rgba(s.base.scale_alpha(dim))));
    } else {
        // No wallpaper: plain, there at once (the session is drawn under the lock: nothing of
        // it may show while it locks).
        root = root.child(el().key("plain").layer().fill(rgba(s.base)));
    }
    // One slot, at a third of the height (GNOME's unlock dialog): at rest the date over the
    // clock, the machine's state, the music and how many notifications came; at a key or the
    // pointer the prompt in its place, at once (lock v2). The prompt is on the first screen;
    // the others keep the clock.
    let first = app.outputs.first().is_none_or(|o| *o == output);
    let column = if first && prompting(app) {
        prompt(app).key("prompt")
    } else {
        // Each part has its own slot, always there and empty while the part is absent, so the
        // column's tree keeps its shape: music coming or going never makes the others new.
        let slot = |key: &'static str, gap: Space, part: Option<View>| {
            el().key(key)
                .children(part.map(|p| el().at(0.0, gap.px()).child(p)))
        };
        ui::stack(Space::None)
            .center_cross()
            .child(date_line(app))
            .child(clock(app, w, h))
            .child(slot("status-slot", Space::Related, quiet_status(app)))
            .child(slot("music-slot", Space::Section, music(app)))
            .child(slot("notes-slot", Space::Inset, notes(app)))
            .key("rest")
    };
    root.child(
        el().key("face").layer().child(
            el().layer()
                .at(0.0, (h * TOP).round())
                .child(el().w(w).center().child(column)),
        ),
    )
}

/// The weather, Wi-Fi and the battery, quiet (no pill) under the clock: what a locked machine
/// may want to know at a glance: readings in `body`, each icon with its own number.
fn quiet_status(app: &App) -> Option<View> {
    let s = app.scheme;
    const ROLE: Role = Role::Body;
    const INK: Ink = Ink::Secondary;
    let reading = |mark: View, value: &ui::Figure| {
        ui::row(Space::Tight)
            .center_cross()
            .child(mark)
            .child(ui::figures(s, value, ROLE, INK))
    };
    let mut parts = Vec::new();
    if let Some(wx) = &app.weather {
        // The bar's glyph, as everywhere the weather shows (one picture of the sky).
        let pic = ui::icon(s, ui::weather_icon(wx), ROLE, INK);
        parts.push(reading(pic, &fmt::temperature(wx.temp, app.units)));
    }
    if let Some(n) = app.net.as_ref().filter(|n| n.available) {
        parts.push(ui::icon(s, crate::panels::desk::wifi_icon(n), ROLE, INK));
    }
    if let Some(p) = app.power.as_ref().filter(|p| p.has_battery) {
        // Low, its mark in the bad colour as the bar's and the Desk's (one rule,
        // `modules::battery::low`); the figure stays in its ink.
        let glyph = crate::panels::desk::battery_icon(p);
        let mark = if crate::modules::battery::low(p) {
            crate::ui::core::icon(glyph, ROLE.icon(), crate::theme::Mark::Bad.color(s))
        } else {
            ui::icon(s, glyph, ROLE, INK)
        };
        parts.push(reading(mark, &fmt::percent(p.percent)));
    }
    (!parts.is_empty()).then(|| ui::row(Space::Inset).center_cross().children(parts))
}

/// A key as the lock screen understands it (`None`: not for it).
fn key_input(e: kestrel_runtime::Event) -> Option<Message> {
    use kestrel_runtime::keyboard::{Event, Key, key::Named};
    match e {
        kestrel_runtime::Event::Keyboard(Event::KeyPressed {
            key,
            modifiers,
            text,
            ..
        }) => {
            let input = match key {
                Key::Named(Named::Enter) => Input::Submit,
                Key::Named(Named::Escape) => Input::Clear,
                Key::Named(Named::Backspace) => Input::Backspace,
                // Ctrl+U clears, as in swaylock and a terminal.
                Key::Character(c) if modifiers.control() && c.as_str() == "u" => Input::Clear,
                _ if modifiers.control() || modifiers.alt() || modifiers.logo() => return None,
                _ => Input::Text(state::Chars::new(text.as_deref()?)?),
            };
            Some(Message::Key(input, modifiers.caps_lock()))
        }
        kestrel_runtime::Event::Keyboard(Event::ModifiersChanged(m)) => {
            Some(Message::Modifiers(m.caps_lock()))
        }
        _ => None,
    }
}

pub fn subscription(app: &App) -> Subscription<Message> {
    // The clock ticks only while locked: a standby wakes for nothing.
    let tick = if app.armed {
        kestrel_runtime::time::every(std::time::Duration::from_secs(1)).map(|_| Message::Tick)
    } else {
        Subscription::none()
    };
    let standby = if app.standby {
        Subscription::run(standby_listener)
    } else {
        Subscription::none()
    };
    // systemd's watchdog (kestrel-lockd.service): pinged from this loop at one period for the
    // process's life, the one that also checks the render threads (`watchdog::checking_interval`;
    // whether they are checked is decided at each ping, `Message::Alive`). Its period once
    // followed the mode (5 s locked, 10 s on standby): a subscription is known by its period, so
    // each lock and each unlock made a new timer, whose first ping waits a whole period, and two
    // quick lock/unlock cycles sent none in 20 s; systemd killed the standby (2026-12-15 17:32:59).
    let alive = match crate::watchdog::checking_interval() {
        Some(every) => kestrel_runtime::time::every(every).map(|_| Message::Alive),
        None => Subscription::none(),
    };
    Subscription::batch([
        tick,
        standby,
        alive,
        // What the status line and the music show (none of it on the password's path).
        crate::subs::power().map(Message::Power),
        crate::subs::network().map(|n| Message::Net(Box::new(n))),
        crate::subs::mpris().map(Message::Media),
        Subscription::run(live::said),
    ])
}

/// Runs the lock screen until the password is accepted. An error when it could not lock.
/// `standby`: runs until the session ends, locking each time it is told to (`wake_standby`).
pub fn run(standby: bool) -> anyhow::Result<()> {
    // The password is typed here: never into a core dump (`watchdog::private_memory`).
    crate::watchdog::private_memory();
    // The standby, prepared, locks at once: asked first, a fresh lock screen only without it.
    if !standby && wake_standby(WAKE_WITHIN) {
        log::info!("locked by the standby lock screen");
        return Ok(());
    }
    // One lock screen per display: a second `kestrel lock` (the idle manager again, the
    // power menu) ends at once. Held until this process ends, however it ends. The standby
    // holds it only while locked (`arm`).
    let _instance = if standby {
        None
    } else {
        let Some(instance) = single_instance() else {
            log::info!("a lock screen is already running");
            return Ok(());
        };
        instance
    };
    // Who to check, before anything is locked: without it the screen could never unlock.
    let Some((user, full)) = pam::current_user() else {
        anyhow::bail!("kestrel lock: cannot tell which user this is; not locking");
    };
    let name = full.unwrap_or_else(|| user.clone());
    kestrel_runtime::application(move || boot(user, name, standby), update)
        .subscription(subscription)
        .on_lock(Message::Session)
        .on_output(Message::Output)
        .on_configured(|_| Message::Configured)
        // A screen's keys (each screen has the keyboard while it is the focused one).
        .on_input(|id, e, at| match e {
            kestrel_runtime::Event::Keyboard(_) => key_input(e).unwrap_or(Message::Nothing),
            _ => Message::Pointer(id, e, at),
        })
        .run()?;
    if REFUSED.load(Ordering::Relaxed) {
        anyhow::bail!("kestrel lock: the compositor refused the lock (is the session locked?)");
    }
    Ok(())
}

/// An exclusive `flock` on `$XDG_RUNTIME_DIR/kestrel-lock-<display>.lock`; `None` when another
/// lock screen holds it. The kernel lets it go when the process ends (a crash too), so a
/// stale file never blocks the next lock. Without a runtime directory there is no guard (the
/// compositor still refuses a second lock while one is held).
fn single_instance() -> Option<Option<std::fs::File>> {
    use std::os::fd::AsRawFd;
    // The screen must lock even without the guard (a lock that refused to start would leave it
    // open), but each way to lose the guard is said at error level: two lock screens may then
    // race for the session (QA 2026-12-05).
    let unguarded = |why: String| {
        log::error!("lock: no single-instance guard ({why}); a second lock screen is not refused");
        Some(None)
    };
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return unguarded("XDG_RUNTIME_DIR is not set".into());
    };
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let name = format!("kestrel-lock-{}.lock", display.replace('/', "_"));
    let path = std::path::Path::new(&dir).join(name);
    let file = match std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
    {
        Ok(f) => f,
        Err(e) => return unguarded(format!("{}: {e}", path.display())),
    };
    // Safety: a valid descriptor we own.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Some(Some(file));
    }
    // Only "held by another" means another lock screen; any other failure must not stop the
    // screen from locking.
    let e = std::io::Error::last_os_error();
    if e.raw_os_error() == Some(libc::EWOULDBLOCK) {
        None
    } else {
        unguarded(format!("flock {}: {e}", path.display()))
    }
}

/// The lock screen as the screen checks draw it (`screens.rs`): a made-up machine (no wallpaper,
/// a fixed time, on battery, a player), never the user's config or cached weather.
#[cfg(test)]
pub(crate) fn shot_view(w: f32, h: f32) -> View {
    use chrono::TimeZone;
    let app = App {
        lock: Lock::default(),
        scheme: Scheme::default(),
        user: String::new(),
        name: "Ada Lovelace".into(),
        surfaces: HashMap::new(),
        host: crate::render::Bars::named("lock"),
        wallpaper: None,
        backdrop: None,
        ready: true,
        started: std::time::Instant::now(),
        now: chrono::Local
            .with_ymd_and_hms(2026, 11, 30, 9, 41, 0)
            .single()
            .unwrap_or_else(chrono::Local::now),
        clock: crate::ui::fmt::ClockFormat::H12,
        units: crate::ui::fmt::Units::default(),
        preview: false,
        power: Some(crate::services::power::State {
            has_battery: true,
            on_battery: true,
            percent: 64.0,
            ..Default::default()
        }),
        net: None,
        media: crate::services::mpris::State {
            players: vec![crate::services::mpris::Player {
                bus: "org.mpris.MediaPlayer2.shots".into(),
                identity: "Music".into(),
                title: "Midnight City".into(),
                artist: "M83".into(),
                playing: true,
                length: 243_000_000,
                ..Default::default()
            }],
        },
        media_seen: 0,
        sent: 0,
        woke: None,
        weather: None,
        live: live::LockLive::default(),
        live_fps: 0,
        battery_holds: false,
        handing: false,
        held_unlock: None,
        handed: None,
        notes: Vec::new(),
        notes_read: None,
        frames: HashMap::new(),
        names: HashMap::new(),
        locked_since: std::time::SystemTime::now(),
        standby: false,
        armed: true,
        outputs: Vec::new(),
        instance: None,
        wallpaper_stamp: None,
    };
    screen(&app, OutputId::for_tests(1), w, h)
}

#[cfg(test)]
mod standby_tests {
    #[test]
    fn no_standby_means_the_locker_locks_by_itself() {
        let none =
            std::env::temp_dir().join(format!("kestrel-standby-{}.sock", std::process::id()));
        let wait = std::time::Duration::from_millis(50);
        // No standby's socket: asked, nobody says yes.
        assert!(!super::wake_at(&none, wait));
        // A standby too stuck to answer: no yes within the wait either.
        let listener = std::os::unix::net::UnixListener::bind(&none).unwrap();
        assert!(!super::wake_at(&none, wait));
        drop(listener);
        let _ = std::fs::remove_file(&none);
    }

    #[test]
    fn the_wallpaper_is_read_again_only_when_its_file_changed() {
        let f = std::env::temp_dir().join(format!("kestrel-wall-{}.png", std::process::id()));
        std::fs::write(&f, b"a").unwrap();
        let p = f.to_string_lossy().to_string();
        let a = super::wallpaper_stamp(Some(&p));
        assert_eq!(a, super::wallpaper_stamp(Some(&p)));
        std::thread::sleep(std::time::Duration::from_millis(20));
        std::fs::write(&f, b"b").unwrap();
        assert_ne!(a, super::wallpaper_stamp(Some(&p)));
        assert_eq!(super::wallpaper_stamp(None), None);
        let _ = std::fs::remove_file(&f);
    }
}
