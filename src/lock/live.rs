//! The live wallpaper under the lock screen, as macOS plays its aerial behind its own: the
//! clip (or shader) the desktop shows, played on from the picture the desktop was at, on a
//! surface under each screen's lock surface (`kestrel_runtime::hand_over_below`), drawn by a
//! thread of its own (`kestrel_scene::live`, the shell's live wallpaper renderer). The lock's
//! words and fields are drawn over it on the lock surface itself, which keeps the keyboard
//! and pointer; nothing here touches the password's path.
//!
//! Locking: the shell is asked where its clip is (`kestrel wallpaper position`, answered
//! from memory, a fraction of a millisecond) and the clip is opened there, running on from
//! that moment (`Options::running_since`: the first picture shown is the one due when the
//! decoder has caught up, whatever that took); the lock's first frame waits for that picture
//! (`LiveOn`), so the desktop's picture goes on under the lock with no jump and no still in
//! between. Unlocking: the shell is told where the lock's clip is now
//! (`kestrel wallpaper from`) when the password is sent, and draws that picture under the
//! lock while the password is checked, so the desktop shows on from it.
//!
//! The shell holds its own clip while the session is locked (`[live] pause`'s "locked"):
//! one clip is decoded at a time.

use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

use kestrel_runtime::{Below, SurfaceId, Task};
use kestrel_scene::live::{Event, Live, Show, Start};
use kestrel_video::Player;

use super::Message;
use kestrel_scene::wayland::Target;

/// How long the shell may take to say where its clip is, with each screen's picture of this
/// moment (`kestrel wallpaper frame`: read back off its next frame, ~20-40 ms). A shell that is
/// busy or gone costs the lock this much at most, then the clip starts from its beginning.
const ASK: Duration = Duration::from_millis(300);
/// How long the shell may take to have the lock's picture ready under the lock when it
/// unlocks (`hand_back`); past it the session is unlocked anyway. The shell decodes its clip
/// from the key picture before that place, as the lock did (300-600 ms for a 4K clip with key
/// pictures 8 s apart, much of it while the password is checked); at 350 ms it was late, and
/// the desktop showed its picture from the moment of locking, then jumped (rig 2026-12-04).
pub const HAND_BACK: Duration = Duration::from_millis(800);
/// How long the desktop plays its clip on under the lock once told where the lock's is (the
/// shell's `[live]` "locked" hold waits meanwhile): the time to type a password, with room.
pub const HANDED_FOR: Duration = Duration::from_secs(45);

/// Each screen's picture of the moment of locking, by output name (`read_frames`).
pub type Frames = HashMap<String, Arc<kestrel_scene::tiny_skia::Pixmap>>;

/// What is opened for the lock (a clip's player or a shader), carried in a message; with the
/// screens' pictures when nothing plays (held: they are the lock's whole wallpaper, and come
/// with this so the lock never shows another still first).
#[derive(Clone)]
pub struct Opened(pub Option<Show>, pub Frames);

impl std::fmt::Debug for Opened {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(if self.0.is_some() {
            "Opened(show)"
        } else {
            "Opened(none)"
        })
    }
}

/// One screen's live surface. The thread first, then the surface under it: fields drop in
/// order, so the surface goes only once its thread has stopped drawing it.
struct View {
    /// Held for its thread (dropped: the thread ends and is joined).
    live: Live,
    _below: Below,
    /// Commits the lock surface over it with a pixel of damage (`Bars::toucher`), once the
    /// lock's first frame is drawn: Hyprland repaints a lock screen only for the lock surface's
    /// own damage (its `SessionLockManager` damages the monitor on the lock surface's commit;
    /// a commit with no damage, or a subsurface's, repaints nothing), so each picture under it
    /// is followed by one, or it is seen only when the clock changes.
    above: Arc<std::sync::Mutex<Option<Above>>>,
}

type Above = Box<dyn Fn() + Send + Sync>;

#[derive(Default)]
pub struct LockLive {
    /// The wallpaper is live: the lock waits for its first picture (or `super::HOLD_LIVE`).
    pub expected: bool,
    show: Option<Show>,
    views: HashMap<SurfaceId, View>,
    /// The screens whose live picture is drawing (their lock surfaces): the lock's still is
    /// not drawn there. Each screen keeps its still until its own video shows: one flag for all
    /// left a second screen see-through until its video came (audit 2026-12-03).
    pub on: std::collections::HashSet<SurfaceId>,
    /// Held on its picture: on battery with `[live] pause` holding for it (`set_paused`).
    paused: bool,
}

/// Where the threads' events go (`said`).
type Tx = futures::channel::mpsc::UnboundedSender<Message>;
static TX: std::sync::Mutex<Option<Tx>> = std::sync::Mutex::new(None);

/// The live surfaces' news, as the lock's messages.
pub fn said() -> impl futures::Stream<Item = Message> {
    let (tx, rx) = futures::channel::mpsc::unbounded();
    if let Ok(mut t) = TX.lock() {
        *t = Some(tx);
    }
    rx
}

fn tell(m: Message) {
    if let Ok(t) = TX.lock()
        && let Some(tx) = t.as_ref()
    {
        let _ = tx.unbounded_send(m);
    }
}

/// The wallpaper at `path`, if it is live: opened off the UI thread, a clip at the place the
/// desktop shows. Not played when it holds still where it is seen (`held`: on battery with
/// `[live] pause` holding for it; or the desktop says it holds it: paused by hand, game
/// mode): the screens' pictures of the moment are the lock's wallpaper then, as the desktop
/// shows it (a 4K clip decoded behind a lock nobody watches, on battery, was the audit's
/// 2026-12-03 finding 9).
pub fn open(
    path: Option<String>,
    live: &crate::config::LiveConfig,
    held: bool,
) -> Option<Task<Message>> {
    let path = crate::config::expand(path.as_deref()?);
    let kind = crate::shell::live::kind_of(&path)?;
    let node = crate::shell::live::render_node(live);
    Some(Task::perform(
        async move {
            tokio::task::spawn_blocking(move || open_now(&path, kind, node, held))
                .await
                .unwrap_or_else(|_| Opened(None, Frames::new()))
        },
        Message::LiveOpened,
    ))
}

/// The screens' pictures the shell wrote ("OUTPUT\tFILE" lines after the first; each file
/// its width and height, then straight RGBA), read and removed.
fn read_frames(answer: &str) -> Frames {
    answer
        .lines()
        .skip(1)
        .filter_map(|l| {
            let (name, file) = l.split_once('\t')?;
            let bytes = std::fs::read(file).ok();
            let _ = std::fs::remove_file(file);
            let bytes = bytes?;
            let w = u32::from_le_bytes(bytes.get(0..4)?.try_into().ok()?);
            let h = u32::from_le_bytes(bytes.get(4..8)?.try_into().ok()?);
            let size = kestrel_scene::tiny_skia::IntSize::from_wh(w, h)?;
            // Opaque: straight and premultiplied are the same.
            let p = kestrel_scene::tiny_skia::Pixmap::from_vec(bytes[8..].to_vec(), size)?;
            Some((name.to_string(), Arc::new(p)))
        })
        .collect()
}

fn open_now(
    path: &std::path::Path,
    kind: crate::shell::live::Kind,
    node: std::path::PathBuf,
    held: bool,
) -> Opened {
    use crate::shell::live::Kind;
    // "SECONDS PATH" when the shell plays this clip ("held" when it holds it), then
    // "OUTPUT\tFILE" for each screen's picture of that moment. The place is read when the
    // question arrives: the clip runs on from then.
    let now = Instant::now();
    let answer = crate::ipc::ask_within("wallpaper frame", ASK);
    // Said: without it the clip jumped to its start under the lock with nothing in the log
    // (QA 2026-12-05).
    if answer.is_none() {
        log::warn!(
            "the shell did not answer \"wallpaper frame\" within {} ms: the clip starts from \
             its beginning, with no picture of the desktop's moment",
            ASK.as_millis()
        );
    }
    let frames = answer.as_deref().map(read_frames).unwrap_or_default();
    let first = answer.as_deref().and_then(|r| r.lines().next());
    if held || first == Some("held") {
        log::info!("live wallpaper held under the lock: the desktop's picture of the moment");
        return Opened(None, frames);
    }
    // The pictures first: the lock covers the screens with them at once.
    if !frames.is_empty() {
        tell(Message::Frames(frames));
    }
    let show = match kind {
        Kind::Shader => crate::shell::live::read_shader(path)
            .inspect_err(|e| log::warn!("live wallpaper: {e}"))
            .ok()
            .map(Show::Shader),
        Kind::Video => {
            let at = first
                .and_then(|r| {
                    let (secs, shown) = r.split_once(' ')?;
                    (std::path::Path::new(shown) == path)
                        .then(|| secs.parse::<f64>().ok())
                        .flatten()
                })
                .map(|s| Duration::from_secs_f64(s.max(0.0)));
            let options = kestrel_video::Options {
                looped: true,
                render_node: node,
                start: at.unwrap_or_default(),
                running_since: at.map(|_| now),
            };
            match Player::open(path, options) {
                Ok(p) => {
                    log::info!(
                        "live wallpaper under the lock from {:.3} s",
                        at.unwrap_or_default().as_secs_f64()
                    );
                    Some(Show::Video(Arc::new(p)))
                }
                Err(e) => {
                    log::warn!("live wallpaper under the lock: {e}");
                    None
                }
            }
        }
    };
    Opened(show, Frames::new())
}

impl LockLive {
    /// Every live surface and the clip let go (back on standby): the decoder and its frames
    /// (~130 MB of GPU memory) were kept from one lock to the next, and the next lock opened a
    /// second one anyway (audit 2026-12-03).
    pub fn release(&mut self) {
        self.views.clear();
        self.on.clear();
        self.show = None;
        self.expected = false;
    }

    pub fn opened(&mut self, show: Option<Show>) {
        if show.is_none() {
            // The still then, at once.
            self.expected = false;
        }
        if let Some(Show::Video(p)) = &show
            && self.paused
        {
            p.set_paused(true);
        }
        self.show = show;
    }

    /// Holds the clip on its picture, or plays it on from there (on battery, or back on
    /// power, while locked): its pictures and its clock alike, as the desktop holds its own.
    pub fn set_paused(&mut self, paused: bool) {
        if self.paused == paused {
            return;
        }
        self.paused = paused;
        for v in self.views.values() {
            v.live.set_paused(paused);
        }
        if let Some(Show::Video(p)) = &self.show {
            p.set_paused(paused);
        }
    }

    /// A live surface under each screen that has none yet (once the screen is configured).
    pub fn attach(&mut self, screens: impl Iterator<Item = SurfaceId>, accent: [f32; 3], fps: u32) {
        let Some(show) = self.show.clone() else {
            return;
        };
        for id in screens {
            if self.views.contains_key(&id) {
                continue;
            }
            let Some((h, below)) = kestrel_runtime::hand_over_below(id) else {
                continue;
            };
            let Ok(target) = Target::new(&h.conn, h.surface, h.size.0, h.size.1)
                .map(|t| t.leased(h.lease))
                .inspect_err(|e| log::warn!("live wallpaper under the lock: {e}"))
            else {
                continue;
            };
            let start = Start {
                show: show.clone(),
                poster: None,
                fps,
                paused: self.paused,
                accent,
                want_poster: false,
            };
            let above: Arc<std::sync::Mutex<Option<Above>>> = Arc::default();
            let commit = above.clone();
            match Live::spawn(target, start, move |e| match e {
                Event::Drawn => {
                    if let Ok(c) = commit.lock()
                        && let Some(c) = c.as_ref()
                    {
                        c();
                    }
                }
                Event::Live => tell(Message::LiveOn(id, true)),
                Event::Failed(why) => {
                    log::warn!("live wallpaper under the lock: {why}");
                    tell(Message::LiveOn(id, false));
                }
                Event::Poster { .. } => {}
            }) {
                Ok(live) => {
                    self.views.insert(
                        id,
                        View {
                            live,
                            _below: below,
                            above,
                        },
                    );
                }
                Err(e) => log::warn!("live wallpaper under the lock: no thread: {e}"),
            }
        }
    }

    /// Each live surface's lock surface, committed after each picture once the lock draws
    /// it (`View::above`).
    pub fn link(&self, host: &crate::render::Bars) {
        for (id, v) in &self.views {
            if let Ok(mut a) = v.above.lock()
                && a.is_none()
                && let Some(c) = host.toucher(*id)
            {
                *a = Some(Box::new(c));
            }
        }
    }

    /// A screen gone: its live surface with it.
    pub fn detach(&mut self, id: SurfaceId) {
        self.views.remove(&id);
        self.on.remove(&id);
    }

    /// Where the lock's clip is now, for the desktop to go on from.
    pub fn position(&self) -> Option<Duration> {
        match &self.show {
            Some(Show::Video(p)) => Some(p.position()),
            _ => None,
        }
    }
}

/// Tells the shell to show the lock's clip from `at` (`kestrel wallpaper from`): answered
/// once that picture is under the lock, or after `HAND_BACK`.
pub fn hand_back(at: Duration) -> Task<Message> {
    Task::perform(
        async move {
            let t = Instant::now();
            let cmd = format!("wallpaper from {:.3}", at.as_secs_f64());
            let reply =
                tokio::task::spawn_blocking(move || crate::ipc::ask_within(&cmd, HAND_BACK))
                    .await
                    .ok()
                    .flatten();
            log::info!(
                "live wallpaper handed back to the desktop at {:.3} s: {} in {} ms",
                at.as_secs_f64(),
                reply.as_deref().unwrap_or("no answer"),
                t.elapsed().as_millis()
            );
        },
        |()| Message::HandedBack,
    )
}
