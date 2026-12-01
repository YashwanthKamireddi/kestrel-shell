//! The live wallpaper under the lock screen, as macOS plays its aerial behind its own: the
//! clip (or shader) the desktop shows, played on from the picture the desktop was at, on a
//! surface under each screen's lock surface (`kestrel_runtime::hand_over_below`), drawn by a
//! thread of its own (`kestrel_scene::live`, the shell's live wallpaper renderer). The lock's
//! words and fields are drawn over it on the lock surface itself, which keeps the keyboard
//! and pointer; nothing here touches the password's path.
//!
//! Locking: the shell is asked where its clip is (`kestrel wallpaper position`, answered
//! from memory, a fraction of a millisecond) and the clip is opened there, a little ahead for
//! the time the open and the first picture take; the lock's first frame waits for that
//! picture (`LiveOn`), so the desktop's picture goes on under the lock with no jump and no
//! still in between. Unlocking: the shell is told where the lock's clip is now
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

/// How long the shell may take to say where its clip is. It answers from memory; a shell that
/// is busy or gone costs the lock this much at most, then the clip starts from its beginning.
const ASK: Duration = Duration::from_millis(150);
/// Added to the shell's position: the time from the answer to the first picture (the open
/// reads the container, the decoder its first pictures), so the lock's first picture is the
/// one the desktop shows then.
const LEAD: Duration = Duration::from_millis(60);
/// How long the shell may take to have the lock's picture ready under the lock when it
/// unlocks (`hand_back`); past it the session is unlocked anyway.
pub const HAND_BACK: Duration = Duration::from_millis(350);

/// What is opened for the lock (a clip's player or a shader), carried in a message.
#[derive(Clone)]
pub struct Opened(pub Option<Show>);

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
    _live: Live,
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
    /// A live picture is on the screens: the lock's still is not drawn.
    pub on: bool,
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
/// desktop shows.
pub fn open(path: Option<String>, live: &crate::config::LiveConfig) -> Option<Task<Message>> {
    let path = crate::config::expand(path.as_deref()?);
    let kind = crate::app::live::kind_of(&path)?;
    let node = crate::app::live::render_node(live);
    Some(Task::perform(
        async move {
            tokio::task::spawn_blocking(move || open_now(&path, kind, node))
                .await
                .ok()
                .flatten()
        },
        |show| Message::LiveOpened(Opened(show)),
    ))
}

fn open_now(
    path: &std::path::Path,
    kind: crate::app::live::Kind,
    node: std::path::PathBuf,
) -> Option<Show> {
    use crate::app::live::Kind;
    match kind {
        Kind::Shader => crate::app::live::read_shader(path)
            .inspect_err(|e| log::warn!("live wallpaper: {e}"))
            .ok()
            .map(Show::Shader),
        Kind::Video => {
            let asked = Instant::now();
            // "SECONDS PATH" when the shell plays this clip; else from its beginning.
            let at = crate::ipc::ask_within("wallpaper position", ASK)
                .and_then(|r| {
                    let (secs, shown) = r.split_once(' ')?;
                    (std::path::Path::new(shown) == path)
                        .then(|| secs.parse::<f64>().ok())
                        .flatten()
                })
                .map_or(Duration::ZERO, |s| {
                    Duration::from_secs_f64(s.max(0.0)) + asked.elapsed() + LEAD
                });
            let options = kestrel_video::Options {
                looped: true,
                render_node: node,
                start: at,
            };
            match Player::open(path, options) {
                Ok(p) => {
                    log::info!(
                        "live wallpaper under the lock from {:.3} s",
                        at.as_secs_f64()
                    );
                    Some(Show::Video(Arc::new(p)))
                }
                Err(e) => {
                    log::warn!("live wallpaper under the lock: {e}");
                    None
                }
            }
        }
    }
}

impl LockLive {
    pub fn opened(&mut self, show: Option<Show>) {
        if show.is_none() {
            // The still then, at once.
            self.expected = false;
        }
        self.show = show;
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
                paused: false,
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
                Event::Live => tell(Message::LiveOn(true)),
                Event::Failed(why) => {
                    log::warn!("live wallpaper under the lock: {why}");
                    tell(Message::LiveOn(false));
                }
                Event::Shown | Event::Poster { .. } => {}
            }) {
                Ok(live) => {
                    self.views.insert(
                        id,
                        View {
                            _live: live,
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
