//! Live wallpapers on the app's side (docs/LIVE-WALLPAPER.md): what kind of wallpaper a path
//! is, the clip's player (one per clip, shared by every screen that shows it), the pause
//! policy, the still and colours taken from the first picture, and `kestrel wallpaper
//! play | pause | toggle | status`. The drawing is each screen's live thread's
//! (`render::Lives`, `kestrel_scene::live`).

use super::*;
use crate::api;
pub use crate::shell::live::{Kind, kind_of, read_shader, render_node};
use kestrel_scene::live::{Event as SceneEvent, Show};
use kestrel_video::Player;
use std::path::{Path, PathBuf};

/// A value shared into a message (messages are cloned and printed; players and pictures are
/// neither).
pub struct Shared<T>(pub Arc<T>);

impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        Shared(self.0.clone())
    }
}

impl<T> std::fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Shared")
    }
}

/// A live wallpaper read off the UI thread (`load_wallpaper`).
pub struct Loaded {
    pub path: PathBuf,
    pub kind: Kind,
    /// The still and its colours from the cache (the clip's first picture), if there.
    pub poster: Option<(Seed, Arc<Wallpaper>, (Seed, Scheme))>,
    /// With no still of its own: the last picture shown, kept up until the clip's first.
    pub shown_until_first: Option<Arc<Wallpaper>>,
    /// A shader's source, or why it could not be read.
    pub shader: Option<Result<Arc<str>, String>>,
}

/// What a live surface's thread said.
#[derive(Clone, Debug)]
pub enum Said {
    /// The first live picture of what the surface shows now is on it.
    Live,
    Poster(u32, u32, Shared<Vec<u8>>),
    Failed(String),
}

/// A clip's first picture made its still: the clip, its seed, the picture and its colours.
pub type Seeded = (PathBuf, Seed, Arc<Wallpaper>, (Seed, Scheme));

/// A still picture read: its seed, the picture and its colours (`Message::WallpaperLoaded`'s).
pub type Picture = (Seed, Arc<Wallpaper>, (Seed, Scheme));

#[derive(Clone, Debug)]
pub enum Msg {
    Loaded(Shared<Loaded>),
    /// A clip that cannot be read: the wallpaper stays as it was.
    Unplayable(PathBuf, String),
    /// The wallpaper's file is not there (deleted, renamed, on a drive not mounted), why, and
    /// the last picture shown (from the cache), which stays.
    Missing(PathBuf, String, Option<Box<Picture>>),
    /// The clip at this path opened (its container read), or why not.
    Opened(PathBuf, Result<Shared<Player>, String>),
    /// A surface's thread said something.
    Said(SurfaceId, Said),
    /// The first picture made the still: its seed, the picture and its colours.
    Seeded(Box<Seeded>),
    /// The shader's file was saved.
    ShaderSaved,
    /// The shader's file read again.
    ShaderRead(PathBuf, Result<Arc<str>, String>),
    /// The session locked or unlocked.
    Locked(bool),
    /// A deadline passed (the decoder's release): the policy looked at again.
    Tick,
    /// A screen's picture for the lock screen is written (`wallpaper_frame`): its surface, its
    /// output's name and the file.
    FrameWritten(SurfaceId, String, PathBuf),
    /// The lock's question `id` is due (`FRAME_WITHIN`): answered with what it has.
    FrameDue(u64),
}

/// The lock screen's question for the desktop's picture of this moment (`kestrel wallpaper
/// frame`): who asked, when, the wallpaper surfaces still to read back, the files written
/// (by output name), and the clip's place then.
pub(crate) struct FrameAsk {
    id: u64,
    asked: Instant,
    pending: Vec<SurfaceId>,
    written: Vec<(String, PathBuf)>,
    at: Duration,
}

/// How long the lock screen waits for the pictures (its `live::ASK`): later ones are not
/// written.
const FRAME_WITHIN: Duration = Duration::from_millis(250);

/// The live wallpaper's state.
#[derive(Default)]
pub struct State {
    /// The live wallpaper in effect (none: the wallpaper is a picture).
    pub current: Option<(PathBuf, Kind)>,
    /// Players by clip, shared by every screen showing it.
    players: HashMap<PathBuf, Arc<Player>>,
    opening: Option<PathBuf>,
    shader: Option<Arc<str>>,
    /// The still (the clip's first picture), shared with the live threads.
    pub poster: Option<Arc<kestrel_scene::tiny_skia::Pixmap>>,
    /// No still of its own yet: the last picture shown, which the live surfaces show until the
    /// clip's first picture is on them, a clip slow to it never leaving the screen black
    /// meanwhile. Only a transition: it goes with the first
    /// picture, when the clip fails, or when its decoder has no picture by `first_by` (both
    /// said, `live_failed`), and the surfaces then show black, never this kept for good.
    shown_until_first: Option<Arc<kestrel_scene::tiny_skia::Pixmap>>,
    /// The clip opened with no still of its own: its decoder's first picture is due by then
    /// (`FIRST_PICTURE_WITHIN`), else it failed.
    first_by: Option<Instant>,
    /// No still was cached: the first live picture is read back for it.
    want_poster: bool,
    /// `FrameAsk`, and every wallpaper surface asked to read its next picture back for it.
    frame_for: Option<FrameAsk>,
    frame_wanted: bool,
    /// Where the clip was when its decoder was freed (`release_after`): opened again there.
    resume: Option<(PathBuf, Duration)>,
    /// What scripts were last told (`kestrel.on("wallpaper")`): state, reason, path.
    told: Option<(&'static str, String, String)>,
    /// The wallpaper file that is not there, and why (said once per path).
    missing: Option<(PathBuf, String)>,
    /// Held by `kestrel wallpaper pause`.
    pub manual: bool,
    pub locked: bool,
    /// Why the clip cannot play (said once, in a notification and the journal).
    pub failed: Option<String>,
    /// The last clip asked for that could not be read, and why (the wallpaper stayed).
    unplayable: Option<(PathBuf, String)>,
    /// Every screen has held it since then (the decoder is freed after `release_after`).
    held_since: Option<Instant>,
    /// The lock screen's question (`kestrel wallpaper from`), answered once the clip's
    /// picture at the place asked is on the wallpaper's surfaces.
    handing: Option<u64>,
    /// `resume` is where the lock screen's clip was at this moment, playing on since
    /// (`wallpaper_from`): the clip opens in step with it (`Options::running_since`).
    resume_running: Option<Instant>,
    /// When the lock screen last handed its clip over (`wallpaper_from`): the clip plays on
    /// under the lock, in step with the lock's, for `HANDED_FOR` (the lock screen dissolves into
    /// it on unlock), the "locked" hold waiting meanwhile.
    handed_at: Option<Instant>,
}

/// How long an opened clip's decoder may take to its first picture before the clip counts as
/// failed (`State::first_by`): 0.2-1 s cold, more under load; this long is a hang.
const FIRST_PICTURE_WITHIN: Duration = Duration::from_secs(30);

/// See `State::handed_at` (the lock screen's `live::HANDED_FOR`).
const HANDED_FOR: Duration = Duration::from_secs(45);

/// Where the threads' events go: the subscription's sender (`event_stream`).
type Tx = futures::channel::mpsc::UnboundedSender<Msg>;
static TX: std::sync::Mutex<Option<Tx>> = std::sync::Mutex::new(None);

/// The threads' events as a stream (`subs::live_events`).
pub fn event_stream() -> impl futures::Stream<Item = Msg> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    if let Ok(mut t) = TX.lock() {
        *t = Some(tx);
    }
    rx
}

/// What surface `id`'s thread tells, sent to the app.
fn events(id: SurfaceId) -> Box<dyn Fn(SceneEvent) + Send> {
    Box::new(move |e| {
        let said = match e {
            SceneEvent::Live => Said::Live,
            // Each picture: nothing for the shell (its wallpaper surfaces commit themselves).
            SceneEvent::Drawn => return,
            SceneEvent::Poster {
                width,
                height,
                rgba,
            } => Said::Poster(width, height, Shared(Arc::new(rgba))),
            SceneEvent::Failed(why) => Said::Failed(why),
        };
        if let Ok(t) = TX.lock()
            && let Some(tx) = t.as_ref()
        {
            let _ = tx.unbounded_send(Msg::Said(id, said));
        }
    })
}

impl App {
    /// Whether a live wallpaper is in effect or still on a surface (not let go yet).
    pub(crate) fn live_active(&self) -> bool {
        self.live.current.is_some() || self.lives.len() > 0
    }

    /// A live wallpaper read: it becomes the wallpaper,
    /// its colours from its cached still, or from its first picture once decoded.
    pub(crate) fn live_loaded(&mut self, l: &Loaded) -> Task<Message> {
        let restoring = std::mem::take(&mut self.wall.restoring);
        self.wall.pending = false;
        self.wall.released = false;
        let same = self
            .live
            .current
            .as_ref()
            .is_some_and(|(p, _)| *p == l.path);
        let shader = match &l.shader {
            Some(Ok(s)) => Some(s.clone()),
            Some(Err(e)) => {
                return self.live_failed(format!("{}: {e}", l.path.display()));
            }
            None => None,
        };
        if restoring && same {
            if let Some((_, wall, _)) = &l.poster {
                self.live.poster = Some(wall.pixels.clone());
            }
            return Task::none();
        }
        if !same {
            self.live.players.clear();
            self.live.opening = None;
            self.live.failed = None;
            self.live.held_since = None;
            self.live.resume = None;
            self.live.first_by = None;
        }
        self.live.missing = None;
        // The last picture shown stays up until the clip's first picture (kept when the same
        // clip is read again with none yet).
        if l.poster.is_some() {
            self.live.shown_until_first = None;
            self.live.first_by = None;
        } else if !same {
            self.live.shown_until_first = l.shown_until_first.as_ref().map(|w| w.pixels.clone());
        }
        self.live.current = Some((l.path.clone(), l.kind));
        self.live.unplayable = None;
        self.live.shader = shader;
        // Its picture is the live threads' (they show it as the still): none kept here.
        self.wall.picture = None;
        self.wall.id += 1;
        let colours = match &l.poster {
            Some((seed, wall, (used, scheme))) => {
                self.live.poster = Some(wall.pixels.clone());
                self.live.want_poster = false;
                self.seed = *seed;
                self.apply_colours(*used, *scheme)
            }
            None => {
                self.live.poster = None;
                self.live.want_poster = true;
                Task::none()
            }
        };
        log::info!("live wallpaper: {} ({:?})", l.path.display(), l.kind);
        Task::batch([colours, self.live_open()])
    }

    /// The wallpaper is a picture again (or none): the clip is let go.
    pub(crate) fn live_stop(&mut self) {
        if self.live.current.take().is_some() {
            log::info!("live wallpaper: off");
        }
        self.live.players.clear();
        self.live.opening = None;
        self.live.shader = None;
        self.live.poster = None;
        self.live.shown_until_first = None;
        self.live.first_by = None;
        self.live.failed = None;
        self.live.held_since = None;
        self.live.resume = None;
    }

    /// Opens the clip off the UI thread (its container is read: up to 150 ms cold), unless it
    /// is open or opening, held everywhere, or failed.
    fn live_open(&mut self) -> Task<Message> {
        let Some((path, Kind::Video)) = self.live.current.clone() else {
            return Task::none();
        };
        if self.live.players.contains_key(&path)
            || self.live.opening.as_ref() == Some(&path)
            || self.live.failed.is_some()
            || self.live.held_since.is_some()
        {
            return Task::none();
        }
        self.live_open_now(path)
    }

    /// Opens the clip now, at `resume`'s place if set: a player open already is replaced
    /// once the new one is ready (its surfaces keep the old picture until the new one's
    /// first: `kestrel_scene::live`).
    fn live_open_now(&mut self, path: PathBuf) -> Task<Message> {
        self.live.opening = Some(path.clone());
        // Where it was when its decoder was freed, if it was.
        let start = self
            .live
            .resume
            .as_ref()
            .filter(|(p, _)| *p == path)
            .map_or(Duration::ZERO, |(_, t)| *t);
        let options = kestrel_video::Options {
            looped: true,
            render_node: render_node(&self.config.live),
            start,
            // Said by the lock screen as it unlocks: its clip plays on while this one opens.
            running_since: self.live.resume_running.take(),
        };
        Task::perform(
            async move {
                let p = path.clone();
                let r = tokio::task::spawn_blocking(move || Player::open(&p, options))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r)
                    .map(|p| Shared(Arc::new(p)));
                (path, r)
            },
            |(path, r)| Message::Live(Msg::Opened(path, r)),
        )
    }

    /// Says once why the live wallpaper cannot play. Its still stays; with none of its own the
    /// last picture shown goes too (it was up only until the clip's first picture), and the
    /// wallpaper is black (`Show::Failed`).
    fn live_failed(&mut self, why: String) -> Task<Message> {
        if self.live.failed.is_some() {
            return Task::none();
        }
        log::warn!("live wallpaper: {why}");
        self.live.failed = Some(why.clone());
        self.live.shown_until_first = None;
        self.live.first_by = None;
        let stays = if self.live.poster.is_some() {
            "Its still picture stays."
        } else {
            "It has no still picture of its own yet."
        };
        self.live_notice("The live wallpaper cannot play", &format!("{why}. {stays}"))
    }

    /// The first picture of the clip is on the wallpaper (or is its still now): the last
    /// picture shown is not needed any more.
    fn live_first_picture(&mut self) {
        self.live.shown_until_first = None;
        self.live.first_by = None;
    }

    /// The live wallpaper's one notice (each takes the place of the last: `Said::LiveWallpaper`).
    fn live_notice(&mut self, summary: &str, body: &str) -> Task<Message> {
        self.say(super::Said::LiveWallpaper(Notice::new(summary, body)));
        Task::none()
    }

    pub(crate) fn live_message(&mut self, m: Msg) -> Task<Message> {
        match m {
            Msg::Loaded(l) => self.live_loaded(&l.0),
            Msg::Unplayable(path, why) => {
                self.wall.pending = false;
                self.wall.restoring = false;
                log::warn!("live wallpaper: {}: {why}", path.display());
                self.live.unplayable = Some((path.clone(), why.clone()));
                self.live_notice(
                    "This video cannot be a wallpaper",
                    &format!("{}: {why}. The wallpaper stays as it was.", path.display()),
                )
            }
            Msg::Missing(path, why, last) => {
                let restoring = self.wall.restoring;
                log::warn!("wallpaper: {}: {why}", path.display());
                // The last picture shown, as a still (the cache's copy); none cached: the
                // plain background.
                let show = Task::done(Message::WallpaperLoaded(last.map(|b| *b).ok_or(None)));
                if restoring || self.live.missing.as_ref().is_some_and(|(p, _)| *p == path) {
                    return show;
                }
                self.live.missing = Some((path.clone(), why.clone()));
                let notice = self.live_notice(
                    "The wallpaper is not there",
                    &format!("{}: {why}. The last wallpaper stays.", path.display()),
                );
                Task::batch([show, notice])
            }
            Msg::Opened(path, r) => {
                if self.live.opening.as_ref() == Some(&path) {
                    self.live.opening = None;
                }
                let current = self.live.current.as_ref().is_some_and(|(p, _)| *p == path);
                match r {
                    Ok(p) if current => {
                        let i = p.0.info();
                        log::info!(
                            "live wallpaper: {:?} {}x{} at {} fps",
                            i.codec,
                            i.size.0,
                            i.size.1,
                            i.fps.map_or("?".into(), |f| format!("{f:.2}"))
                        );
                        self.live.resume = None;
                        // No still of its own: its first picture is due (`first_by`).
                        if self.live.poster.is_none() {
                            self.live.first_by = Some(Instant::now() + FIRST_PICTURE_WITHIN);
                        }
                        self.live.players.insert(path, p.0);
                        Task::none()
                    }
                    Ok(_) => {
                        self.answer_handing("not the wallpaper");
                        Task::none()
                    }
                    Err(e) if current => {
                        self.answer_handing("failed");
                        self.live_failed(e)
                    }
                    Err(_) => {
                        self.answer_handing("failed");
                        Task::none()
                    }
                }
            }
            Msg::Said(id, said) => {
                self.touched = Touched::NONE;
                match said {
                    // The picture the lock screen handed over is ready under it.
                    Said::Live => {
                        if self.lives.has(id) {
                            self.answer_handing("ok");
                        }
                        if self.roles.get(&id).is_some_and(|r| r.1 == Role::Wallpaper) {
                            self.live_first_picture();
                        }
                        Task::none()
                    }
                    Said::Failed(why) => self.live_failed(why),
                    Said::Poster(w, h, rgba) => {
                        // For the lock screen (`wallpaper_frame`), not the still.
                        if let Some(task) = self.frame_read(id, w, h, &rgba) {
                            return task;
                        }
                        self.live.want_poster = false;
                        let Some((path, _)) = self.live.current.clone() else {
                            return Task::none();
                        };
                        // Only the current wallpaper's surfaces' pictures count.
                        if !self.lives.has(id) {
                            return Task::none();
                        }
                        let accent = self.config.accent.clone();
                        Task::perform(
                            async move {
                                tokio::task::spawn_blocking(move || {
                                    let img = image::RgbaImage::from_raw(w, h, rgba.0.to_vec())?;
                                    let img = image::DynamicImage::ImageRgba8(img);
                                    let seed = crate::theme::seed_from_image(&img)?;
                                    wallpaper_cache_write(&path, &img, seed);
                                    let pixels =
                                        crate::ui::picture_rgba(w, h, img.into_rgba8().into_raw())?;
                                    let colours = super::system::colours(seed, accent.as_deref());
                                    Some(Message::Live(Msg::Seeded(Box::new((
                                        path,
                                        seed,
                                        Arc::new(Wallpaper::new(pixels)),
                                        colours,
                                    )))))
                                })
                                .await
                                .ok()
                                .flatten()
                            },
                            |m| m.unwrap_or(Message::Batch(Vec::new())),
                        )
                    }
                }
            }
            Msg::Seeded(b) => {
                let (path, seed, wall, (used, scheme)) = *b;
                if self.live.current.as_ref().is_none_or(|(p, _)| *p != path) {
                    return Task::none();
                }
                log::info!(
                    "wallpaper seed (live): hue {:.0} chroma {:.3} coverage {:.4}",
                    seed.hue,
                    seed.chroma,
                    seed.coverage
                );
                self.live.poster = Some(wall.pixels.clone());
                self.live_first_picture();
                self.seed = seed;
                self.backdrop = wall.backdrop;
                self.apply_colours(used, scheme)
            }
            Msg::ShaderSaved => {
                self.touched = Touched::NONE;
                let Some((path, Kind::Shader)) = self.live.current.clone() else {
                    return Task::none();
                };
                Task::perform(
                    async move {
                        let p = path.clone();
                        let r = tokio::task::spawn_blocking(move || read_shader(&p))
                            .await
                            .map_err(|e| e.to_string())
                            .and_then(|r| r);
                        (path, r)
                    },
                    |(path, r)| Message::Live(Msg::ShaderRead(path, r)),
                )
            }
            Msg::ShaderRead(path, r) => {
                self.touched = Touched::NONE;
                if self.live.current.as_ref().is_none_or(|(p, _)| *p != path) {
                    return Task::none();
                }
                match r {
                    Ok(src) => {
                        // A new try: a broken edit says why again.
                        self.live.failed = None;
                        self.live.shader = Some(src);
                        Task::none()
                    }
                    Err(e) => self.live_failed(e),
                }
            }
            Msg::Locked(l) => {
                // Told to the scripts as it changes (`api::Event::Session`).
                if self.live.locked != l {
                    let what = if l { "lock" } else { "unlock" };
                    crate::api::emit(crate::api::Kind::Session, || crate::api::Event::Session {
                        what,
                    });
                }
                self.live.locked = l;
                // Nothing shown changed, but for the island's return digest (`attention`).
                self.touched = if self.away_changed(None, Some(l)) {
                    Touched::BARS
                } else {
                    Touched::NONE
                };
                // A new lock: its own hand-over to come.
                if l {
                    self.live.handed_at = None;
                }
                Task::none()
            }
            Msg::Tick => {
                self.touched = Touched::NONE;
                self.live_first_due()
            }
            Msg::FrameDue(id) => {
                if self.live.frame_for.as_ref().is_some_and(|a| a.id == id) {
                    log::warn!("lock's picture question: not every screen posted in time");
                    self.frame_answer();
                }
                Task::none()
            }
            Msg::FrameWritten(id, name, file) => {
                self.touched = Touched::NONE;
                if let Some(ask) = self.live.frame_for.as_mut() {
                    ask.pending.retain(|s| *s != id);
                    if !name.is_empty() {
                        ask.written.push((name, file));
                    }
                    if ask.pending.is_empty() {
                        self.frame_answer();
                    }
                } else if !name.is_empty() {
                    // Written after its question was answered: nobody reads it, so it goes
                    // (~33 MB at 4K, in the runtime folder's RAM).
                    if let Err(e) = std::fs::remove_file(&file) {
                        log::error!("lock picture {}: {e}", file.display());
                    }
                }
                Task::none()
            }
        }
    }

    /// Why the live wallpaper holds still wherever it is seen, the lock screen too (which
    /// shows the desktop's picture of the moment instead of playing it: `frame_answer`).
    fn live_held(&self) -> Option<&'static str> {
        let c = &self.config.live;
        if self.live.manual {
            return Some("paused with kestrel wallpaper pause");
        }
        if self.switches.game_mode && c.pauses_for("game") {
            return Some("game mode");
        }
        if self.power.on_battery && c.pauses_for("battery") {
            return Some("on battery");
        }
        None
    }

    /// Why the live wallpaper holds still on monitor `monitor`, if it does.
    pub(crate) fn live_pause_reason(&self, monitor: &str) -> Option<&'static str> {
        let c = &self.config.live;
        if let Some(why) = self.live_held() {
            return Some(why);
        }
        let handed = self
            .live
            .handed_at
            .is_some_and(|t| t.elapsed() < HANDED_FOR);
        if self.live.locked && c.pauses_for("locked") && !handed {
            return Some("the session is locked");
        }
        let active = self.hypr.active_on(monitor);
        let covering = |level: u8| {
            self.hypr.windows.iter().any(|w| {
                Some(w.workspace) == active && w.special.is_empty() && w.fullscreen >= level
            })
        };
        if c.pauses_for("fullscreen") && covering(2) {
            return Some("a fullscreen window");
        }
        if c.pauses_for("maximized") && covering(1) {
            return Some("a maximized window");
        }
        None
    }

    /// What each wallpaper surface should show now, the clip's clock held when every screen
    /// holds it, and the decoder freed after `release_after` held (opened again on play).
    pub(crate) fn live_wants(&mut self) -> (Vec<(SurfaceId, crate::render::Want)>, Task<Message>) {
        let Some((path, kind)) = self.live.current.clone() else {
            self.live.held_since = None;
            return (Vec::new(), Task::none());
        };
        let walls: Vec<(SurfaceId, bool)> = self
            .roles
            .iter()
            .filter(|(_, (_, r))| *r == Role::Wallpaper)
            .map(|(id, (out, _))| {
                let name = self
                    .outputs
                    .iter()
                    .find(|o| o.id == *out)
                    .map(|o| o.name.as_str())
                    .unwrap_or_default();
                (*id, self.live_pause_reason(name).is_some())
            })
            .collect();
        let all_held = !walls.is_empty() && walls.iter().all(|(_, p)| *p);
        let mut open = Task::none();
        if all_held {
            let since = *self.live.held_since.get_or_insert_with(Instant::now);
            let after = self.config.live.release_after;
            if after > 0
                && since.elapsed() >= Duration::from_secs(after)
                && let Some(p) = self.live.players.remove(&path)
            {
                // Played again from the picture on screen (`Options::start`).
                let at = p.position();
                log::info!(
                    "live wallpaper: held {after} s, its decoder freed at {:.3} s",
                    at.as_secs_f64()
                );
                self.live.resume = Some((path.clone(), at));
            }
        } else {
            self.live.held_since = None;
            open = self.live_open();
        }
        let show = match kind {
            // Failed: its still, or black with none (never the last picture kept for good).
            Kind::Video if self.live.failed.is_some() => Show::Failed,
            Kind::Video => match self.live.players.get(&path) {
                Some(p) => {
                    if p.paused() != all_held {
                        p.set_paused(all_held);
                    }
                    Show::Video(p.clone())
                }
                None => Show::Still,
            },
            Kind::Shader => match &self.live.shader {
                Some(s) => Show::Shader(s.clone()),
                None => Show::Still,
            },
        };
        let a = self.scheme.accent;
        let accent = [a.r, a.g, a.b];
        let mut want_poster = self.live.want_poster;
        // The lock screen's question: every screen's next picture read back.
        let every = std::mem::take(&mut self.live.frame_wanted);
        // Its own still, else the last picture shown until its first, when that is due.
        let poster = self
            .live
            .poster
            .clone()
            .or_else(|| self.live.shown_until_first.clone());
        let wants = walls
            .into_iter()
            .map(|(id, paused)| {
                // One screen reads its first picture back for the still.
                let w = crate::render::Want {
                    show: show.clone(),
                    poster: poster.clone(),
                    paused,
                    fps: self.config.live.fps,
                    accent,
                    want_poster: std::mem::take(&mut want_poster) || every,
                };
                (id, w)
            })
            .collect();
        (wants, open)
    }

    /// The decoder's release, or the clip's first picture, whichever is due first (a wake
    /// then: `subs::at`).
    pub(crate) fn live_deadline(&self) -> Option<Instant> {
        let (path, _) = self.live.current.as_ref()?;
        let after = self.config.live.release_after;
        let release = self
            .live
            .held_since
            .filter(|_| after > 0 && self.live.players.contains_key(path))
            .map(|since| since + Duration::from_secs(after));
        match (release, self.live.first_by) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// `first_by` passed: a decoder still without its first picture has hung, and the clip
    /// fails (said, the last picture shown gone) instead of that picture staying for good.
    fn live_first_due(&mut self) -> Task<Message> {
        let Some(by) = self.live.first_by else {
            return Task::none();
        };
        if Instant::now() < by {
            return Task::none();
        }
        self.live.first_by = None;
        let Some((path, _)) = self.live.current.clone() else {
            return Task::none();
        };
        let starting = self
            .live
            .players
            .get(&path)
            .is_some_and(|p| matches!(p.status(), kestrel_video::Status::Starting));
        if !starting {
            return Task::none();
        }
        self.live.players.clear();
        self.live_failed(format!(
            "{}: no picture decoded in {} s",
            path.display(),
            FIRST_PICTURE_WITHIN.as_secs()
        ))
    }

    /// The live surfaces follow what they should show (`render::Lives`). Surfaces still owned
    /// by the still host are left to the next pass, after it has let them go.
    pub(crate) fn sync_live(&mut self) -> Task<Message> {
        if !self.live_active() {
            return Task::none();
        }
        let (wants, task) = self.live_wants();
        let wants: Vec<_> = wants
            .into_iter()
            .filter(|(id, _)| !self.stills.has(*id))
            .collect();
        self.lives.sync(wants, events);
        task
    }

    /// Lets go of the live surfaces that are no longer live: not a wallpaper surface of the
    /// live wallpaper.
    pub(crate) fn retain_live(&mut self) {
        let live = self.live.current.is_some();
        let roles = &self.roles;
        self.lives.retain(
            |id| match roles.get(&id).map(|r| r.1) {
                Some(Role::Wallpaper) => live,
                _ => false,
            },
            |id| roles.get(&id).is_some_and(|r| r.1 == Role::Wallpaper),
        );
    }

    /// `kestrel wallpaper play | pause | toggle | status`: answered on the socket.
    pub(crate) fn wallpaper_command(&mut self, id: u64, what: api::Wallpaper) -> Task<Message> {
        let reply = match what {
            // Answered once the picture is there (`Said::Live`), or at once when it cannot be.
            api::Wallpaper::From(at) => {
                return match self.wallpaper_from(id, &at) {
                    Ok(open) => open,
                    Err(e) => {
                        crate::ipc::answer(id, e);
                        Task::none()
                    }
                };
            }
            api::Wallpaper::Frame => return self.wallpaper_frame(id),
            api::Wallpaper::Status => self.live_status(),
            api::Wallpaper::Position => self.wallpaper_position(),
            api::Wallpaper::Live(l) => {
                self.wallpaper_do(l);
                "ok".to_string()
            }
        };
        crate::ipc::answer(id, reply);
        Task::none()
    }

    /// The lock screen's question (`kestrel wallpaper frame`): the place, as `position`, then
    /// each screen's picture of this moment read back off its next frame and written to a
    /// file ("OUTPUT\tFILE\tW\tH" lines), so the lock covers the screen with it at once,
    /// before its own clip is in step; held, its held picture is read back (drawn once for
    /// it). The first line is "held" when the clip holds still wherever it is seen
    /// (`live_held`: the lock plays nothing then). Answered without pictures when no clip is
    /// open (a still, or the decoder freed after `release_after`).
    fn wallpaper_frame(&mut self, id: u64) -> Task<Message> {
        // Playing or held (its last picture on screen): read back either way.
        let open = match &self.live.current {
            Some((path, Kind::Video)) => self.live.players.contains_key(path),
            _ => false,
        };
        let walls: Vec<SurfaceId> = self
            .roles
            .iter()
            .filter(|(_, (_, r))| *r == Role::Wallpaper)
            .map(|(id, _)| *id)
            .collect();
        if !open || walls.is_empty() {
            let reply = if self.live.current.is_some() && self.live_held().is_some() {
                "held".into()
            } else {
                self.wallpaper_position()
            };
            crate::ipc::answer(id, reply);
            return Task::none();
        }
        let at = match &self.live.current {
            Some((path, _)) => self
                .live
                .players
                .get(path)
                .map_or(Duration::ZERO, |p| p.position()),
            None => Duration::ZERO,
        };
        // A question left over is answered with what it had.
        self.frame_answer();
        self.live.frame_for = Some(FrameAsk {
            id,
            asked: Instant::now(),
            pending: walls,
            written: Vec::new(),
            at,
        });
        self.live.frame_wanted = true;
        // Answered by then with what it has: a screen that never posts left the question
        // open for good and its written pictures in the runtime folder (QA 2026-12-05).
        Task::perform(tokio::time::sleep(FRAME_WITHIN), move |()| {
            Message::Live(Msg::FrameDue(id))
        })
    }

    /// A wallpaper surface's picture read back: for the lock screen's question when one waits
    /// on it (written off the UI thread), else none (the still's).
    fn frame_read(
        &mut self,
        id: SurfaceId,
        w: u32,
        h: u32,
        rgba: &Shared<Vec<u8>>,
    ) -> Option<Task<Message>> {
        let ask = self.live.frame_for.as_mut()?;
        if !ask.pending.contains(&id) {
            return None;
        }
        if ask.asked.elapsed() > FRAME_WITHIN {
            self.frame_answer();
            return Some(Task::none());
        }
        let name = self
            .roles
            .get(&id)
            .and_then(|(out, _)| self.outputs.iter().find(|o| o.id == *out))
            .map(|o| o.name.clone())
            .unwrap_or_default();
        let rgba = rgba.clone();
        Some(Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let dir = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from)?;
                    let file = dir.join(format!("kestrel-frame-{}.rgba", name.replace('/', "_")));
                    let mut bytes = Vec::with_capacity(8 + rgba.0.len());
                    bytes.extend_from_slice(&w.to_le_bytes());
                    bytes.extend_from_slice(&h.to_le_bytes());
                    bytes.extend_from_slice(&rgba.0[..]);
                    std::fs::write(&file, bytes).ok()?;
                    Some((name, file))
                })
                .await
                .ok()
                .flatten()
            },
            move |r| match r {
                Some((name, file)) => Message::Live(Msg::FrameWritten(id, name, file)),
                None => Message::Live(Msg::FrameWritten(id, String::new(), PathBuf::new())),
            },
        ))
    }

    /// Answers the lock screen's question for the pictures with the place and those written.
    fn frame_answer(&mut self) {
        let Some(ask) = self.live.frame_for.take() else {
            return;
        };
        // "held": the lock shows these pictures and plays nothing.
        let mut reply = match &self.live.current {
            Some(_) if self.live_held().is_some() => "held".into(),
            Some((path, _)) => format!("{:.3} {}", ask.at.as_secs_f64(), path.display()),
            None => "still".into(),
        };
        for (name, file) in &ask.written {
            reply.push_str(&format!("\n{name}\t{}", file.display()));
        }
        crate::ipc::answer(ask.id, reply);
    }

    /// Where the clip is (`kestrel wallpaper position`): its time in seconds and its path,
    /// or "still" when the wallpaper is not a clip. The lock screen plays it on from there.
    fn wallpaper_position(&self) -> String {
        let Some((path, Kind::Video)) = &self.live.current else {
            return "still".into();
        };
        let at = match self.live.players.get(path) {
            Some(p) => p.position(),
            None => self
                .live
                .resume
                .as_ref()
                .filter(|(p, _)| p == path)
                .map_or(Duration::ZERO, |(_, t)| *t),
        };
        format!("{:.3} {}", at.as_secs_f64(), path.display())
    }

    /// The clip goes on from `at` seconds (`kestrel wallpaper from`, said by the lock screen
    /// as it unlocks, having played it meanwhile): opened there now, its first picture drawn
    /// under the lock even while held, so the desktop shows on at the picture the lock
    /// screen showed last. Question `id` is answered once that picture is there.
    pub(crate) fn wallpaper_from(&mut self, id: u64, at: &str) -> Result<Task<Message>, String> {
        let at: f64 = at.trim().parse().map_err(|_| format!("not a time: {at}"))?;
        let Some((path, Kind::Video)) = self.live.current.clone() else {
            return Err("still".into());
        };
        if self.live.failed.is_some() {
            return Err("failed".into());
        }
        self.answer_handing("replaced");
        self.live.handing = Some(id);
        self.live.resume = Some((path.clone(), Duration::from_secs_f64(at.max(0.0))));
        self.live.resume_running = Some(Instant::now());
        self.live.handed_at = Some(Instant::now());
        // Freed after `release_after` held from now, not from when the lock began.
        if self.live.held_since.is_some() {
            self.live.held_since = Some(Instant::now());
        }
        Ok(self.live_open_now(path))
    }

    /// Answers the lock screen's question, if one waits.
    fn answer_handing(&mut self, reply: &str) {
        if let Some(id) = self.live.handing.take() {
            crate::ipc::answer(id, reply.to_string());
        }
    }

    /// The live wallpaper held or played by hand: `play`, `pause` or `toggle` (the socket's
    /// `kestrel wallpaper …` and scripts' `kestrel.wallpaper`). The pause policy applies it at
    /// the end of this turn (`sync_live`).
    pub(crate) fn wallpaper_do(&mut self, what: api::Live) {
        self.live.manual = match what {
            api::Live::Play => false,
            api::Live::Pause => true,
            api::Live::Toggle => !self.live.manual,
        };
    }

    /// What the wallpaper is doing, for scripts: its state (`playing`, `paused`, `failed`, or
    /// `still` for a picture), why (the pause reasons, the failure; a clip held on some screens
    /// only says which), and its path.
    /// The configured wallpaper when it could not be shown at all (a clip that cannot be read,
    /// a file that is not there), and why: the last wallpaper stayed.
    fn wallpaper_refused(&self) -> Option<(&Path, &str)> {
        let configured = self.config.wallpaper.as_deref().map(config::expand)?;
        [&self.live.unplayable, &self.live.missing]
            .into_iter()
            .flatten()
            .find(|(p, _)| *p == configured)
            .map(|(p, why)| (p.as_path(), why.as_str()))
    }

    pub(crate) fn wallpaper_state(&self) -> (&'static str, String, String) {
        let Some((path, _)) = &self.live.current else {
            if let Some((p, why)) = self.wallpaper_refused() {
                return ("failed", why.to_string(), p.display().to_string());
            }
            let configured = self.config.wallpaper.as_deref().map(config::expand);
            let path = configured.map(|p| p.display().to_string());
            return ("still", String::new(), path.unwrap_or_default());
        };
        let shown = path.display().to_string();
        if let Some(e) = &self.live.failed {
            return ("failed", e.clone(), shown);
        }
        let held: Vec<String> = self
            .outputs
            .iter()
            .filter_map(|o| {
                self.live_pause_reason(&o.name)
                    .map(|r| format!("{}: {r}", o.name))
            })
            .collect();
        if !held.is_empty() && held.len() == self.outputs.len() {
            ("paused", held.join(", "), shown)
        } else {
            ("playing", held.join(", "), shown)
        }
    }

    /// Scripts hear the wallpaper's state when it changes (`kestrel.on("wallpaper")`), and
    /// `kestrel.wallpaper.status()` reads the latest: looked at after every turn, sent only on
    /// a change.
    pub(crate) fn tell_wallpaper_state(&mut self) {
        let (state, reason, path) = self.wallpaper_state();
        if self
            .live
            .told
            .as_ref()
            .is_some_and(|(s, r, p)| *s == state && *r == reason && *p == path)
        {
            return;
        }
        crate::lua::set_wallpaper_status(state, &reason, &path);
        // The first state (at start) is the status's only: an event is a change.
        if self.live.told.is_some() {
            crate::api::emit(crate::api::Kind::Wallpaper, || {
                crate::api::Event::Wallpaper {
                    state,
                    reason: reason.clone(),
                    path: path.clone(),
                }
            });
        }
        self.live.told = Some((state, reason, path));
    }

    fn live_status(&self) -> String {
        let Some((path, kind)) = &self.live.current else {
            if let Some((p, why)) = self.wallpaper_refused() {
                return format!(
                    "cannot show ({why}): {}; the wallpaper stayed as it was",
                    p.display()
                );
            }
            return match &self.config.wallpaper {
                Some(w) => format!("still picture: {w}"),
                None => "no wallpaper".into(),
            };
        };
        let what = match kind {
            Kind::Video => "video",
            Kind::Shader => "shader",
        };
        if let Some(e) = &self.live.failed {
            return format!("failed ({e}): {what} {}", path.display());
        }
        let reasons: Vec<String> = self
            .outputs
            .iter()
            .filter_map(|o| {
                self.live_pause_reason(&o.name)
                    .map(|r| format!("{}: {r}", o.name))
            })
            .collect();
        let freed = matches!(kind, Kind::Video) && !self.live.players.contains_key(path);
        if reasons.len() == self.outputs.len() && !reasons.is_empty() {
            format!(
                "paused ({}){}: {what} {}",
                reasons.join(", "),
                if freed { ", decoder freed" } else { "" },
                path.display()
            )
        } else if reasons.is_empty() {
            format!("playing: {what} {}", path.display())
        } else {
            format!(
                "playing, paused on {}: {what} {}",
                reasons.join(", "),
                path.display()
            )
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wallpaper_is_live_by_its_content_or_a_shader_by_its_name() {
        let dir = std::env::temp_dir().join(format!("kestrel-live-kind-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mp4 = dir.join("clip.jpg");
        std::fs::write(&mp4, b"\0\0\0\x20ftypisom\0\0").unwrap();
        let png = dir.join("picture.mp4");
        std::fs::write(&png, b"\x89PNG\r\n\x1a\n\0\0\0\0").unwrap();
        let mkv = dir.join("clip");
        std::fs::write(&mkv, [0x1a, 0x45, 0xdf, 0xa3, 0, 0, 0, 0]).unwrap();
        assert_eq!(kind_of(&mp4), Some(Kind::Video));
        assert_eq!(kind_of(&png), None);
        assert_eq!(kind_of(&mkv), Some(Kind::Video));
        assert_eq!(kind_of(&dir.join("waves.frag")), Some(Kind::Shader));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
