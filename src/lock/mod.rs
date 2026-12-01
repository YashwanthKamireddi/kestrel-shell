//! The lock screen (`kestrel lock`): its own small process, as the prompt process is
//! (docs/ARCHITECTURE.md, Stability), started by the idle manager on logind's `Lock`
//! (hypridle's `lock_cmd`, or `kestrel idle`: docs/LOCK.md, docs/IDLE.md).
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
//! screens; the pick B from a picture, 2026-11-28): one line with the date, the weather last
//! read, Wi-Fi and the battery; a large light clock; the music under it; the password field
//! near the bottom. No account picture, keyboard layout or power buttons (one user, one
//! layout; the machine sleeps by its lid and keys). The readers behind it (UPower,
//! NetworkManager, MPRIS) run in the background and may fail or go away: none of them is on
//! the password's path, which is the compositor and PAM alone.

mod live;
mod pam;
mod secret;
mod state;

use crate::theme::{self, Scheme, text, tok};
use crate::ui::core::{View, icon, label, label_w, rgba};
use crate::ui::icon::Icon;
use kestrel_runtime::{LockEvent, OutputEvent, OutputId, Subscription, SurfaceId, Task};
use kestrel_scene::tiny_skia::Pixmap;
use kestrel_ui::{col, el, row};
use state::{Effect, Input, Lock, Session, Status};
use std::collections::HashMap;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The wallpaper is shown sharp, as macOS and iOS show it behind their lock screens: the
/// shell's screen-sized copy as it is, or a picture file brought to at most this width. A
/// blurred 480-pixel copy under a flat veil of the base colour read as a grey wash (a
/// report 2026-12-01).
const MAX_WIDTH: u32 = 3840;
/// Shade behind the date and clock, from the top edge down to `SHADE_TOP` of the height,
/// fading to nothing: the light clock reads on a bright picture, and the picture keeps its
/// colours everywhere else.
const SHADE: f32 = 0.5;
const SHADE_TOP: f32 = 0.5;
/// Down to here the top shade keeps most of its strength (the clock ends about here).
const SHADE_HELD: f32 = 0.3;
/// Shade under the password field and its words, from `SHADE_FOOT` of the height up from the
/// bottom edge, fading in towards the edge.
const SHADE_LOW: f32 = 0.55;
const SHADE_FOOT: f32 = 0.32;
/// How far the lock's words glide as they arrive (`arrive`), and how long the field waits
/// after the clock.
const ARRIVE: f32 = 18.0;
const ARRIVE_AFTER: std::time::Duration = std::time::Duration::from_millis(60);
/// The pills' tint over the picture (`glass`).
const PILL: f32 = 0.62;
/// Where the date begins and how far the field sits from the bottom, as parts of
/// the height.
const TOP: f32 = 0.12;
const FOOT: f32 = 0.12;
/// The pills' height and distance from the screen's edges: the bar's (`tok::BAR` less its
/// inset, about where the bar's pills sit).
const PILL_H: f32 = tok::BAR - 6.0;
/// The password field's width, the typed dots' size.
const FIELD_W: f32 = 260.0;
const DOT: f32 = 7.0;
/// The clock's weight (`theme::CLOCK_FONT` holds only this one).
const CLOCK_WEIGHT: crate::theme::Weight = 300;
/// The music pill: its width, cover and round buttons.
const MUSIC_W: f32 = 360.0;
const ART: f32 = 40.0;
const SIDE: f32 = 32.0;
/// The first frame waits for the wallpaper at most this long (a slow or broken file never
/// holds the lock back).
const HOLD: std::time::Duration = std::time::Duration::from_millis(300);
/// With a live wallpaper, the first frame waits for its first picture at most this long (the
/// clip is opened and its first picture decoded: about 100 ms warm); past it the still shows
/// and the clip takes its place when it comes.
const HOLD_LIVE: std::time::Duration = std::time::Duration::from_millis(600);
/// At most this many dots for the typed characters (the field's width).
const MAX_DOTS: usize = 18;

/// Set when the compositor refused the lock (another lock screen holds the session).
static REFUSED: AtomicBool = AtomicBool::new(false);

pub struct App {
    lock: Lock,
    scheme: Scheme,
    /// The login name PAM checks.
    user: String,
    surfaces: HashMap<OutputId, SurfaceId>,
    /// The screens, drawn on the core.
    host: crate::render::Bars,
    wallpaper: Option<Arc<Pixmap>>,
    /// The screens may be drawn: the wallpaper is in, or there is none, or `HOLD` has passed.
    /// Until then nothing is drawn, so the first frame is the whole lock screen (it drew plain
    /// colour first and the wallpaper a moment later: a flash at every lock, a report
    /// 2026-11-23; Noctalia's `holdFirstFrameUntil` waits for its wallpaper the same way).
    ready: bool,
    /// When the lock started (the log says how long the first frame waited).
    started: std::time::Instant,
    now: chrono::DateTime<chrono::Local>,
    h12: bool,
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
    /// The weather the shell last read (its cache file).
    weather: Option<crate::services::web::Weather>,
    /// The live wallpaper playing under the screens (`live`).
    live: live::LockLive,
    /// `[live] fps`.
    live_fps: u32,
    /// The desktop is being told where the lock's clip is (`live::hand_back`); an accepted
    /// password waits for that (at most `live::HAND_BACK`) in `held_unlock`.
    handing: bool,
    held_unlock: Option<pam::Accepted>,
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
    /// The wallpaper, blurred.
    Wallpaper(Option<Arc<Pixmap>>),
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
    LiveOn(bool),
    /// The desktop has the lock's picture (or did not answer in time): an accepted password
    /// unlocks now.
    HandedBack,
}

#[cfg(feature = "devtools")]
fn preview_on() -> bool {
    std::env::var("KESTREL_PREVIEW").is_ok_and(|v| v == "lock")
}

#[cfg(not(feature = "devtools"))]
fn preview_on() -> bool {
    false
}

fn boot(user: String) -> (App, Task<Message>) {
    let (scheme, _) = crate::prompt::look();
    let config = crate::config::load();
    let app = App {
        lock: Lock::default(),
        scheme,
        user,
        surfaces: HashMap::new(),
        host: crate::render::Bars::named("lock"),
        wallpaper: None,
        ready: config.wallpaper.is_none(),
        started: std::time::Instant::now(),
        now: chrono::Local::now(),
        h12: config.clock.format == crate::config::ClockFormat::H12,
        preview: preview_on(),
        power: None,
        net: None,
        media: crate::services::mpris::State::default(),
        media_seen: 0,
        sent: 0,
        weather: crate::services::web::cached_weather(),
        live: live::LockLive::default(),
        live_fps: config.live.fps,
        handing: false,
        held_unlock: None,
    };
    let mut app = app;
    let live_open = live::open(config.wallpaper.clone(), &config.live);
    app.live.expected = live_open.is_some();
    let hold = if app.live.expected { HOLD_LIVE } else { HOLD };
    // The lock first: nothing else is waited for before the screen is locked.
    let task = Task::batch([
        kestrel_runtime::task::lock_session(),
        load_wallpaper(config.wallpaper),
        live_open.unwrap_or_else(Task::none),
        Task::perform(tokio::time::sleep(hold), |()| Message::Ready),
        crate::render::priority(false),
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
                    None => image::open(&path).ok()?,
                };
                if img.width() > MAX_WIDTH {
                    let h = (u64::from(MAX_WIDTH) * u64::from(img.height())
                        / u64::from(img.width().max(1)))
                    .max(1) as u32;
                    img = img.resize_exact(MAX_WIDTH, h, image::imageops::FilterType::CatmullRom);
                }
                let rgba = img.into_rgba8();
                let (w, h) = rgba.dimensions();
                crate::render::pixmap(w, h, rgba.into_raw())
            })
            .await
            .ok()
            .flatten()
        },
        Message::Wallpaper,
    )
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
            // While the password is checked, the desktop readies the lock's picture under it
            // (`live::hand_back`): unlocked, it shows on from there.
            match app.live.position() {
                Some(at) => {
                    app.handing = true;
                    Task::batch([check, live::hand_back(at)])
                }
                None => check,
            }
        }
        // Once the desktop has the lock's picture (never later than `live::HAND_BACK`).
        Effect::Unlock(proof) if app.handing => {
            app.held_unlock = Some(proof);
            Task::none()
        }
        Effect::Unlock(proof) => unlock(proof),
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
/// flushes the unlock before it stops).
fn unlock(_proof: pam::Accepted) -> Task<Message> {
    log::info!("unlocked");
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
    let live: Vec<(SurfaceId, OutputId)> = if app.ready {
        app.surfaces.iter().map(|(o, s)| (*s, *o)).collect()
    } else {
        Vec::new()
    };
    let mut host = std::mem::take(&mut app.host);
    let _ = host.sync(&live, |_, w, h| Some(screen(app, w, h)));
    app.live.link(&host);
    app.host = host;
    task
}

fn handle(app: &mut App, m: Message) -> Task<Message> {
    match m {
        Message::Session(LockEvent::Locked) => {
            log::info!("session locked");
            let e = app.lock.locked();
            effect(app, e)
        }
        Message::Session(LockEvent::Finished) => {
            if app.lock.session() == Session::Asked {
                log::error!("the compositor refused the lock (another lock screen holds it)");
                REFUSED.store(true, Ordering::Relaxed);
            } else {
                log::warn!("the compositor ended the lock");
            }
            kestrel_runtime::task::exit()
        }
        Message::Output(OutputEvent::Added(info)) => {
            if app.surfaces.contains_key(&info.id) {
                return Task::none();
            }
            let (id, task) = kestrel_runtime::task::new_lock_surface(info.id);
            app.surfaces.insert(info.id, id);
            task
        }
        Message::Output(OutputEvent::Removed(output)) => match app.surfaces.remove(&output) {
            Some(id) => {
                app.live.detach(id);
                kestrel_runtime::task::destroy_layer_surface(id)
            }
            None => Task::none(),
        },
        Message::Output(_) => Task::none(),
        Message::Key(input, caps) => {
            app.lock.caps_lock = caps;
            if matches!(input, Input::Submit) {
                app.sent = app.lock.input.chars();
            }
            let e = app.lock.key(input);
            effect(app, e)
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
            if !app.ready {
                log::info!(
                    "first frame held {} ms for the wallpaper{}",
                    app.started.elapsed().as_millis(),
                    if w.is_some() {
                        ""
                    } else {
                        " (unreadable: plain colour)"
                    }
                );
            }
            app.wallpaper = w;
            // A live wallpaper's first frame waits for its first picture instead (`LiveOn`).
            if !app.live.expected || app.live.on {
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
        Message::LiveOpened(o) => {
            if o.0.is_none() && !app.ready && app.wallpaper.is_some() {
                app.ready = true;
            }
            app.live.opened(o.0);
            Task::none()
        }
        Message::LiveOn(on) => {
            if on && !app.ready {
                log::info!(
                    "first frame held {} ms for the live wallpaper",
                    app.started.elapsed().as_millis()
                );
            }
            app.live.on = on;
            if on || app.wallpaper.is_some() {
                app.ready = true;
            }
            Task::none()
        }
        Message::HandedBack => {
            app.handing = false;
            match app.held_unlock.take() {
                Some(proof) => unlock(proof),
                None => Task::none(),
            }
        }
        Message::Tick => {
            app.now = chrono::Local::now();
            Task::none()
        }
        Message::Configured | Message::Nothing => Task::none(),
        Message::Pointer(id, e, at) => {
            let mut host = std::mem::take(&mut app.host);
            let asked = host.input(id, &e, at);
            app.host = host;
            Task::batch(asked.into_iter().filter_map(|m| match m {
                crate::app::Message::Ipc(cmd) => Some(act(app, &cmd)),
                _ => None,
            }))
        }
        Message::Power(p) => {
            app.power = Some(p);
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

fn time_text(app: &App) -> String {
    if app.h12 {
        app.now.format("%-I:%M").to_string()
    } else {
        app.now.format("%H:%M").to_string()
    }
}

/// The status line under the field, in its colour: what went wrong, else that Caps Lock is on.
/// Empty keeps its height (nothing moves).
fn status_line(app: &App) -> (String, crate::theme::Color) {
    let s = app.scheme;
    match &app.lock.status {
        Status::Wrong(None) => ("Wrong password".into(), s.bad),
        Status::Wrong(Some(why)) => (format!("Wrong password. {why}"), s.bad),
        Status::Failed(why) => (format!("Could not check the password: {why}"), s.bad),
        // No words while checking (as macOS): the dots dim until the answer.
        Status::None | Status::Checking if app.lock.caps_lock => {
            ("Caps Lock is on".into(), s.ink_dim)
        }
        Status::None | Status::Checking => (String::new(), s.ink_dim),
    }
}

/// The shell's one floating material (`modules::kit::frost`, the bar's pills): its dark tint
/// with a faint rim, denser than the bar's (`PILL`): no compositor blur reaches a lock
/// surface, and over the sharp wallpaper the bar's tint let a bright picture through the
/// words.
fn glass(s: Scheme, e: View, radius: f32) -> View {
    e.radius(radius)
        .fill(rgba(s.base.scale_alpha(PILL.max(tok::GLASS * s.opacity))))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::FILL * s.opacity)))
}

/// The password field: a capsule in the bar's material, as tall as the bar's pills, with the
/// typed dots (or what to type) and Enter as a round button at its end, as the bar's round
/// buttons. A wrong password turns its rim red.
fn field(app: &App) -> View {
    let s = app.scheme;
    let checking = app.lock.is_checking();
    let n = if checking {
        app.sent
    } else {
        app.lock.input.chars()
    };
    let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
    let ease = |t: f32| kestrel_ui::Motion::EaseOut(secs(t));
    // The placeholder and the dots are two layers in one place that cross-fade, so nothing
    // moves when the first key is typed or the field is cleared after a wrong password (they
    // took each other's place in the row: a jump and a flash at every Enter, a report).
    let placeholder = el()
        .layer()
        .key("placeholder")
        .center()
        .child(label("Enter password", text::BODY, s.ink_faint))
        .away(kestrel_ui::Away::FADE)
        .enter(ease(tok::MORPH_IN))
        .leave(ease(tok::MORPH_OUT));
    let dot = rgba(if checking { s.ink_faint } else { s.ink });
    let dots = el().layer().key("dots").center().child(
        row()
            .gap(tok::XS + tok::XXS)
            .center_cross()
            .children((0..n.min(MAX_DOTS)).map(|i| {
                // Each dot pops in as its key is typed and shrinks away when deleted (iOS's
                // passcode dots); while the password is checked they dim together, smoothly.
                let d = el()
                    .key(format!("dot{i}"))
                    .size(DOT, DOT)
                    .radius(tok::FULL)
                    .fill(dot)
                    .tones(ease(tok::MORPH_IN));
                match crate::modules::kit::spring(tok::SPRING_SYMBOL) {
                    Some(pop) => d
                        .away(kestrel_ui::Away::FADE.scale(0.3))
                        .enter(pop)
                        .leave(ease(tok::MORPH_OUT)),
                    None => d,
                }
            })),
    );
    let mut inside = el().grow().h_full();
    inside = if n == 0 && !checking {
        inside.child(placeholder)
    } else {
        inside.child(dots)
    };
    // Enter, there while there is something to send; it fades in and out in its own place.
    let slot = el().size(tok::BAR_ITEM, tok::BAR_ITEM);
    let go = if n > 0 && !checking {
        slot.child(
            el().layer()
                .key("go")
                .radius(tok::FULL)
                .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG)))
                .center()
                .child(icon(Icon::ChevronRight, tok::ICON, s.ink))
                .away(kestrel_ui::Away::FADE.scale(0.6))
                .enter(ease(tok::MORPH_IN))
                .leave(ease(tok::MORPH_OUT))
                // Pressed, it sends the password as Enter does.
                .on_press(crate::ui::core::send(crate::app::Message::Ipc(
                    "submit".into(),
                ))),
        )
    } else {
        slot
    };
    let wrong = matches!(app.lock.status, Status::Wrong(_) | Status::Failed(_));
    let edge = if wrong {
        s.bad
    } else {
        s.ink.scale_alpha(tok::FILL)
    };
    glass(
        s,
        row()
            .w(FIELD_W)
            .h(PILL_H)
            .padding(tok::XXS, tok::XXS)
            .center_cross()
            // As wide as the button on the right, so the dots sit in the middle.
            .child(el().w(tok::BAR_ITEM))
            .child(inside)
            .child(go),
        tok::FULL,
    )
    // The red edge of a wrong password comes and goes smoothly.
    .border(tok::HAIR, rgba(edge))
    .tones(ease(tok::MORPH_IN))
}

/// The music playing (or paused), under the clock: one quiet pill in the lock's own glass, as
/// the password field is, with the cover, the title over the artist, and previous, play/pause
/// and next as plain round buttons (the shell's ghost controls). No accent block and no wash
/// of the cover's colour: on a lock screen the music is a footnote to the clock, as iOS's
/// compact player (a report 2026-11-28: the big tinted card read loud and out of place).
fn music(app: &App) -> Option<View> {
    use crate::ui::control::Kind;
    use crate::ui::core::{kind, send};
    let s = app.scheme;
    let p = app.media.main().filter(|p| !p.title.is_empty())?;
    let art = match crate::panels::media::art_pixmap(p, ART, tok::R_CONTROL()) {
        Some(pic) => kestrel_ui::image(pic).size(ART, ART),
        None => el()
            .size(ART, ART)
            .radius(tok::R_CONTROL())
            .fill(rgba(s.ink.scale_alpha(tok::FILL)))
            .center()
            .child(icon(Icon::Music, tok::ICON, s.ink_faint)),
    };
    let words_w = MUSIC_W - 2.0 * tok::M - ART - tok::L - 3.0 * SIDE - tok::S;
    let mut words = col().w(words_w).gap(tok::XXS).child(label_w(
        crate::ui::fit(&p.title, text::BODY, words_w),
        text::BODY,
        s.ink,
        theme::SEMIBOLD,
    ));
    if !p.artist.is_empty() {
        words = words.child(label(
            crate::ui::fit(&p.artist, text::SMALL, words_w),
            text::SMALL,
            s.ink_dim,
        ));
    }
    let button = |i: Icon, cmd: &'static str, can: bool| {
        let b = kind(
            el().size(SIDE, SIDE).center().radius(tok::FULL).child(icon(
                i,
                tok::ICON_M,
                if can { s.ink } else { s.ink_faint },
            )),
            s,
            Kind::Ghost,
        );
        if can {
            b.on_press(send(crate::app::Message::Ipc(cmd.into())))
        } else {
            b
        }
    };
    let body = row()
        .w(MUSIC_W)
        .h(ART + 2.0 * tok::M)
        .padding(tok::M, tok::M)
        .gap(tok::L)
        .center_cross()
        .child(art)
        .child(words)
        .child(
            row()
                .gap(tok::XXS)
                .center_cross()
                .child(button(Icon::SkipBack, "media previous", p.can_prev))
                .child(button(
                    if p.playing { Icon::Pause } else { Icon::Play },
                    "media play-pause",
                    true,
                ))
                .child(button(Icon::SkipForward, "media next", p.can_next)),
        );
    Some(appear(glass(s, body, tok::R_CARD()).key("music")))
}

/// Comes in and goes with a short fade (the shell's appearing motion), nothing while motion is
/// off.
fn appear(e: View) -> View {
    let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
    e.away(kestrel_ui::Away::FADE)
        .enter(kestrel_ui::Motion::EaseOut(secs(tok::MORPH_IN)))
        .leave(kestrel_ui::Motion::EaseOut(secs(tok::MORPH_OUT)))
}

/// The date, with the weather the shell last read beside it (its picture, as the bar's).
fn date_line(app: &App) -> View {
    let s = app.scheme;
    let mut r = row().gap(tok::M).center_cross().child(label_w(
        app.now.format("%A, %-d %B").to_string(),
        text::HEADING,
        s.ink,
        theme::MEDIUM,
    ));
    if let Some(wx) = &app.weather {
        let pic = match crate::ui::weather_picture(wx.code, wx.is_day, tok::WEATHER_BAR) {
            Some(p) => kestrel_ui::image(p).size(tok::WEATHER_BAR, tok::WEATHER_BAR),
            None => icon(crate::ui::weather_icon(wx), tok::ICON_M, s.ink),
        };
        r = r.child(
            row()
                .gap(tok::XS)
                .center_cross()
                .child(pic)
                .child(crate::ui::core::figures(
                    format!("{:.0}°", wx.temp),
                    text::HEADING,
                    s.ink,
                    theme::MEDIUM,
                )),
        );
    }
    r
}

/// The clock: Rubik Light (`theme::CLOCK_FONT`), large, its digits all one width.
fn clock(app: &App) -> View {
    let mut run = text::run(time_text(app), text::HERO, CLOCK_WEIGHT).tabular();
    run.family = Some(theme::CLOCK_FAMILY.to_string());
    kestrel_ui::text(run, rgba(app.scheme.ink))
}

/// One screen, `w` × `h`: the wallpaper (sharp, shaded only behind the words); one line
/// with the date, the weather, Wi-Fi and the battery over a large light clock and the music;
/// the password field near the bottom with its status line under it (keeping its height:
/// nothing moves). One centred column, nothing in the corners.
fn screen(app: &App, w: f32, h: f32) -> View {
    let s = app.scheme;
    let mut root = el().size(w, h).clip();
    // The picture covers the screen (cut to its shape, centred); a live wallpaper playing
    // under the lock surface shows through instead (`live`).
    if let Some(p) = app.wallpaper.as_ref().filter(|_| !app.live.on) {
        let (pw, ph) = (p.width() as f32, p.height() as f32);
        let k = (w / pw.max(1.0)).max(h / ph.max(1.0));
        let (cw, ch) = (pw * k, ph * k);
        root = root.child(
            el().layer().child(
                kestrel_ui::image(p.clone())
                    .size(cw, ch)
                    .at((w - cw) / 2.0, (h - ch) / 2.0),
            ),
        );
    }
    if app.wallpaper.is_some() || app.live.on {
        // Shade only where the words are: behind the clock at the top, under the field at the
        // bottom; the picture between keeps its own colours.
        let clear = rgba(s.base.scale_alpha(0.0));
        // The top shade holds most of its strength down past the clock, then fades out (two
        // straight gradients: one straight fade from the edge left the clock's middle on
        // almost nothing).
        let top = (h * SHADE_TOP).round();
        let held = (h * SHADE_HELD).round();
        let foot = (h * SHADE_FOOT).round();
        root = root
            .child(
                el().layer()
                    .size(w, held)
                    .fill(rgba(s.base.scale_alpha(SHADE)))
                    .gradient(rgba(s.base.scale_alpha(SHADE * 0.7))),
            )
            .child(
                el().layer()
                    .at(0.0, held)
                    .size(w, top - held)
                    .fill(rgba(s.base.scale_alpha(SHADE * 0.7)))
                    .gradient(clear),
            )
            .child(
                el().layer()
                    .at(0.0, h - foot)
                    .size(w, foot)
                    .fill(clear)
                    .gradient(rgba(s.base.scale_alpha(SHADE_LOW))),
            );
    } else {
        root = root.child(el().layer().fill(rgba(s.base)));
    }
    // One line at the top (the date, the weather, Wi-Fi and the battery), the clock, the
    // music: everything in one centred column, nothing in the corners.
    let mut line = row().gap(tok::XL).center_cross().child(date_line(app));
    if let Some(st) = quiet_status(app) {
        line = line.child(st);
    }
    let mut top = col().w(w).center_cross().child(line).child(clock(app));
    if let Some(m) = music(app) {
        top = top.child(el().h(tok::XL)).child(m);
    }
    root = root.child(el().layer().at(0.0, (h * TOP).round()).child(arrive(
        top,
        "arrive-top",
        -ARRIVE,
        std::time::Duration::ZERO,
    )));
    // The field and its line, near the bottom.
    let (said, said_color) = status_line(app);
    let bottom = col().gap(tok::L).center_cross().child(field(app)).child(
        el().h(tok::H_SMALL)
            .child(label(said, text::SMALL, said_color)),
    );
    root.child(
        el().layer().child(
            col()
                .size(w, h)
                .center_cross()
                .child(el().grow())
                .child(arrive(bottom, "arrive-field", ARRIVE, ARRIVE_AFTER))
                .child(el().h(h * FOOT)),
        ),
    )
}

/// The lock's words arriving with its first frame, over the wallpaper that plays on from the
/// desktop's (`live`): faded in as they glide `by` pixels into place (down from above for the
/// clock, up for the field), on the shell's opening spring, `after` a moment. The desktop's
/// windows and bar are gone at once; only what is new moves.
fn arrive(e: View, key: &str, by: f32, after: std::time::Duration) -> View {
    let wrapped = el().key(key).child(e);
    match crate::modules::kit::spring(tok::SPRING_OPEN) {
        Some(m) => wrapped
            .away(kestrel_ui::Away::FADE.rise(by))
            .enter(if after.is_zero() { m } else { m.after(after) }),
        None => wrapped,
    }
}

/// Wi-Fi and the battery, quiet (no pill): what a locked machine may want to know at a glance.
fn quiet_status(app: &App) -> Option<View> {
    let s = app.scheme;
    let mut r = row().gap(tok::L).center_cross();
    let mut any = false;
    if let Some(n) = app.net.as_ref().filter(|n| n.available) {
        r = r.child(icon(crate::panels::control::wifi_icon(n), tok::ICON, s.ink));
        any = true;
    }
    if let Some(p) = app.power.as_ref().filter(|p| p.has_battery) {
        r = r.child(
            row()
                .gap(tok::XS)
                .center_cross()
                .child(crate::ui::core::figures(
                    format!("{:.0}%", p.percent),
                    text::HEADING,
                    s.ink,
                    theme::MEDIUM,
                ))
                .child(icon(
                    crate::panels::control::battery_icon(p),
                    tok::ICON_M,
                    s.ink,
                )),
        );
        any = true;
    }
    any.then_some(r)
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

pub fn subscription(_app: &App) -> Subscription<Message> {
    Subscription::batch([
        kestrel_runtime::time::every(std::time::Duration::from_secs(1)).map(|_| Message::Tick),
        // What the status line and the music show (none of it on the password's path).
        crate::subs::power().map(Message::Power),
        crate::subs::network().map(|n| Message::Net(Box::new(n))),
        crate::subs::mpris().map(Message::Media),
        Subscription::run(live::said),
    ])
}

/// Runs the lock screen until the password is accepted. An error when it could not lock.
pub fn run() -> anyhow::Result<()> {
    // One lock screen per display: a second `kestrel lock` (hypridle's lock_cmd again, the
    // power menu) ends at once. Held until this process ends, however it ends.
    let Some(_instance) = single_instance() else {
        log::info!("a lock screen is already running");
        return Ok(());
    };
    // Who to check, before anything is locked: without it the screen could never unlock.
    let Some((user, _)) = pam::current_user() else {
        anyhow::bail!("kestrel lock: cannot tell which user this is; not locking");
    };
    kestrel_runtime::application(move || boot(user), update)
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
    let Some(dir) = std::env::var_os("XDG_RUNTIME_DIR") else {
        return Some(None);
    };
    let display = std::env::var("WAYLAND_DISPLAY").unwrap_or_default();
    let name = format!("kestrel-lock-{}.lock", display.replace('/', "_"));
    let Ok(file) = std::fs::OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(std::path::Path::new(&dir).join(name))
    else {
        return Some(None);
    };
    // Safety: a valid descriptor we own.
    let rc = unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) };
    if rc == 0 {
        return Some(Some(file));
    }
    // Only "held by another" means another lock screen; any other failure must not stop the
    // screen from locking.
    let held = std::io::Error::last_os_error().raw_os_error() == Some(libc::EWOULDBLOCK);
    if held { None } else { Some(None) }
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
        surfaces: HashMap::new(),
        host: crate::render::Bars::named("lock"),
        wallpaper: None,
        ready: true,
        started: std::time::Instant::now(),
        now: chrono::Local
            .with_ymd_and_hms(2026, 11, 30, 9, 41, 0)
            .single()
            .unwrap_or_else(chrono::Local::now),
        h12: false,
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
        weather: None,
        live: live::LockLive::default(),
        live_fps: 0,
        handing: false,
        held_unlock: None,
    };
    screen(&app, w, h)
}
