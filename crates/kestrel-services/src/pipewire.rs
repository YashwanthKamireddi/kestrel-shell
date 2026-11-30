//! PipeWire, through its own API (no `pw-dump` or `wpctl` processes): one connection on its own
//! thread, kept for the session, reconnecting when PipeWire restarts.
//!
//! What kestrel reads from it is rebuilt from PipeWire's own picture, never from a chain of
//! start/stop events: the registry announces every object on connecting, each bound object
//! sends its whole state first, and a removal drops the object. Two sync round trips mark the
//! moment that picture is complete (`State::ready`).
//!
//! - The camera: video input streams (`Stream/Input/Video`) whose node is running, by app,
//!   except those fed by a screen.
//! - The screen shared: a video source that is no device (`Video/Source` made by a program:
//!   the screen-cast portal's stream, xdg-desktop-portal-hyprland's "xdph-streaming-N") linked
//!   into an app's video input, by app. It exists exactly while the share does, so the
//!   indicator shows and goes with it (Waybar's privacy module reads the same).
//! - WirePlumber's settings in force (the `sm-settings` metadata) and setting one, as
//!   `wpctl settings --save` does: the value in `sm-settings` and `persistent-sm-settings`
//!   (WirePlumber's lib/wp/settings.c, wp_settings_set and wp_settings_save).

use pipewire as pw;
use pw::metadata::Metadata;
use pw::node::{Node, NodeListener, NodeState};
use pw::types::ObjectType;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock};
use tokio::sync::watch;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Connected, and the first complete picture has arrived.
    pub ready: bool,
    /// The apps whose camera stream is running.
    pub camera: Vec<String>,
    /// The apps the screen is shared with.
    pub screen: Vec<String>,
    /// WirePlumber's settings in force: key → JSON value.
    pub settings: BTreeMap<String, String>,
}

enum Cmd {
    /// A WirePlumber setting, kept across restarts (key, JSON value).
    Setting(String, String),
}

fn state() -> &'static watch::Sender<State> {
    static S: OnceLock<watch::Sender<State>> = OnceLock::new();
    S.get_or_init(|| {
        let (tx, _) = watch::channel(State::default());
        let _ = std::thread::Builder::new()
            .name("kestrel-pipewire".into())
            .spawn(|| {
                pw::init();
                // 1 s between tries, doubling to 30 s while PipeWire cannot be reached, back to
                // 1 s after a connection that lasted (before: every second, logged each time).
                let mut wait = std::time::Duration::from_secs(1);
                loop {
                    let started = std::time::Instant::now();
                    let r = run();
                    if started.elapsed() > std::time::Duration::from_secs(30) {
                        wait = std::time::Duration::from_secs(1);
                    }
                    if let Err(e) = r
                        && wait == std::time::Duration::from_secs(1)
                    {
                        log::warn!("pipewire: {e}");
                    }
                    *CMDS
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    // Nothing is known while it reconnects: said, not the old answer kept.
                    state().send_replace(State::default());
                    std::thread::sleep(wait);
                    wait = (wait * 2).min(std::time::Duration::from_secs(30));
                }
            });
        tx
    })
}

static CMDS: Mutex<Option<pw::channel::Sender<Cmd>>> = Mutex::new(None);

/// The apps the screen is shared with, now and after every change (`State::screen`).
pub fn screen_shared() -> impl futures::Stream<Item = Vec<String>> {
    crate::stream::channel(4, async |mut out| {
        use futures::SinkExt;
        let mut rx = watch();
        let mut shown: Option<Vec<String>> = None;
        loop {
            let now = {
                let s = rx.borrow_and_update();
                s.ready.then(|| s.screen.clone())
            };
            if let Some(now) = now
                && shown.as_ref() != Some(&now)
            {
                shown = Some(now.clone());
                if out.send(now).await.is_err() {
                    return;
                }
            }
            if rx.changed().await.is_err() {
                return;
            }
        }
    })
}

/// PipeWire's state, now and as it changes (the connection starts on first use).
pub fn watch() -> watch::Receiver<State> {
    state().subscribe()
}

/// A WirePlumber setting in force (its JSON), once the picture is complete.
pub async fn setting(key: &str) -> Option<String> {
    let mut rx = watch();
    let wait = rx.wait_for(|s| s.ready);
    let s = tokio::time::timeout(std::time::Duration::from_secs(3), wait)
        .await
        .ok()?
        .ok()?;
    s.settings.get(key).cloned()
}

/// Sets a WirePlumber setting and keeps it across restarts.
pub fn set_setting(key: &str, json: &str) {
    let _ = state();
    if let Some(tx) = CMDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
    {
        let _ = tx.send(Cmd::Setting(key.into(), json.into()));
    }
}

struct Stream {
    app: Option<String>,
    running: bool,
}

#[derive(Default)]
struct Model {
    streams: HashMap<u32, Stream>,
    /// Video sources made by a program, not a device: a screen being cast.
    screens: HashSet<u32>,
    /// Every link: (the node it comes out of, the node it goes into).
    links: HashMap<u32, (u32, u32)>,
    /// The bound camera stream nodes (dropped with their object).
    nodes: HashMap<u32, (Node, NodeListener)>,
    settings: BTreeMap<String, String>,
    /// (`sm-settings`, `persistent-sm-settings`) with their global ids.
    live: Option<(u32, Metadata, pw::metadata::MetadataListener)>,
    persistent: Option<(u32, Metadata)>,
    ready: bool,
}

/// The apps whose camera stream is running (an idle or paused stream is not a camera in use).
fn camera_apps<'a>(streams: impl Iterator<Item = &'a Stream>) -> Vec<String> {
    let mut v: Vec<String> = streams
        .filter(|s| s.running)
        .filter_map(|s| s.app.clone())
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Who the screen goes to: the apps whose video input a screen is linked into (a share paused
/// in the app is still a share). One that names no app still counts.
fn screen_apps<'a>(fed: impl Iterator<Item = &'a Stream>) -> Vec<String> {
    let mut v: Vec<String> = fed
        .map(|s| s.app.clone().unwrap_or_else(|| "An app".into()))
        .collect();
    v.sort();
    v.dedup();
    v
}

impl Model {
    /// Whether stream `id` is fed by a screen.
    fn fed_by_screen(&self, id: u32) -> bool {
        self.links
            .values()
            .any(|(from, to)| *to == id && self.screens.contains(from))
    }

    fn publish(&self) {
        let (fed, own): (Vec<_>, Vec<_>) = self
            .streams
            .iter()
            .partition(|(id, _)| self.fed_by_screen(**id));
        let next = State {
            ready: self.ready,
            camera: camera_apps(own.into_iter().map(|(_, s)| s)),
            screen: screen_apps(fed.into_iter().map(|(_, s)| s)),
            settings: self.settings.clone(),
        };
        state().send_if_modified(|s| {
            let changed = *s != next;
            *s = next;
            changed
        });
    }
}

/// The app a stream belongs to (PipeWire's and WirePlumber's own are not apps).
fn app_of(props: &pw::spa::utils::dict::DictRef) -> Option<String> {
    ["application.name", "application.process.binary"]
        .iter()
        .find_map(|k| props.get(k).filter(|s| !s.is_empty()))
        .filter(|n| !matches!(*n, "pipewire" | "wireplumber"))
        .map(crate::apps::name_for_class)
}

fn run() -> Result<(), pw::Error> {
    let ml = pw::main_loop::MainLoopRc::new(None)?;
    let ctx = pw::context::ContextRc::new(&ml, None)?;
    let core = ctx.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    let model = Rc::new(RefCell::new(Model::default()));

    // The connection lost (PipeWire restarted): the loop ends and is started again.
    let quit = ml.downgrade();
    // Ready after two round trips: the first returns once every object is announced (and the
    // wanted ones bound), the second once those bound objects have sent their state.
    let first = Rc::new(RefCell::new(core.sync(0).ok()));
    let second: Rc<RefCell<Option<pw::spa::utils::result::AsyncSeq>>> = Rc::new(RefCell::new(None));
    let (m, c, f, s2) = (model.clone(), core.clone(), first.clone(), second.clone());
    let _core_listener = core
        .add_listener_local()
        .done(move |id, seq| {
            if id != pw::core::PW_ID_CORE {
                return;
            }
            if f.borrow().as_ref() == Some(&seq) {
                *f.borrow_mut() = None;
                *s2.borrow_mut() = c.sync(0).ok();
            } else if s2.borrow().as_ref() == Some(&seq) {
                *s2.borrow_mut() = None;
                let mut m = m.borrow_mut();
                m.ready = true;
                m.publish();
            }
        })
        .error(move |id, _seq, res, message| {
            if id == pw::core::PW_ID_CORE {
                log::warn!("pipewire: connection error {res}: {message}");
                if let Some(ml) = quit.upgrade() {
                    ml.quit();
                }
            }
        })
        .register();

    let (m, reg) = (model.clone(), registry.downgrade());
    let m_remove = model.clone();
    let _registry_listener = registry
        .add_listener_local()
        .global(move |g| {
            let Some(registry) = reg.upgrade() else {
                return;
            };
            let props = g.props.as_ref();
            match g.type_ {
                ObjectType::Node
                    if props.and_then(|p| p.get("media.class")) == Some("Stream/Input/Video") =>
                {
                    let Ok(node) = registry.bind::<Node, _>(g) else {
                        return;
                    };
                    let id = g.id;
                    let app = props.and_then(|p| app_of(p));
                    m.borrow_mut().streams.insert(
                        id,
                        Stream {
                            app,
                            running: false,
                        },
                    );
                    let m2 = m.clone();
                    let listener = node
                        .add_listener_local()
                        .info(move |info| {
                            let mut m = m2.borrow_mut();
                            if let Some(s) = m.streams.get_mut(&id) {
                                s.running = matches!(info.state(), NodeState::Running);
                                if let Some(app) = info.props().and_then(app_of) {
                                    s.app = Some(app);
                                }
                            }
                            m.publish();
                        })
                        .register();
                    m.borrow_mut().nodes.insert(id, (node, listener));
                }
                // A video source a program makes (no device behind it): a screen being cast.
                ObjectType::Node
                    if props.is_some_and(|p| {
                        p.get("media.class") == Some("Video/Source") && p.get("device.id").is_none()
                    }) =>
                {
                    let mut m = m.borrow_mut();
                    m.screens.insert(g.id);
                    m.publish();
                }
                ObjectType::Link => {
                    let node = |k: &str| {
                        props
                            .and_then(|p| p.get(k))
                            .and_then(|v| v.parse::<u32>().ok())
                    };
                    if let (Some(from), Some(to)) =
                        (node("link.output.node"), node("link.input.node"))
                    {
                        let mut m = m.borrow_mut();
                        m.links.insert(g.id, (from, to));
                        m.publish();
                    }
                }
                ObjectType::Metadata => {
                    let name = props.and_then(|p| p.get("metadata.name"));
                    match name {
                        Some("sm-settings") => {
                            let Ok(md) = registry.bind::<Metadata, _>(g) else {
                                return;
                            };
                            let m2 = m.clone();
                            let listener = md
                                .add_listener_local()
                                .property(move |subject, key, _type, value| {
                                    if subject == 0 {
                                        let mut m = m2.borrow_mut();
                                        match (key, value) {
                                            // No key: everything cleared.
                                            (None, _) => m.settings.clear(),
                                            (Some(k), None) => {
                                                m.settings.remove(k);
                                            }
                                            (Some(k), Some(v)) => {
                                                m.settings.insert(k.into(), v.into());
                                            }
                                        }
                                        m.publish();
                                    }
                                    0
                                })
                                .register();
                            m.borrow_mut().live = Some((g.id, md, listener));
                        }
                        Some("persistent-sm-settings") => {
                            if let Ok(md) = registry.bind::<Metadata, _>(g) {
                                m.borrow_mut().persistent = Some((g.id, md));
                            }
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        })
        .global_remove(move |id| {
            let mut m = m_remove.borrow_mut();
            m.streams.remove(&id);
            m.nodes.remove(&id);
            m.screens.remove(&id);
            m.links.remove(&id);
            if m.live.as_ref().is_some_and(|l| l.0 == id) {
                m.live = None;
                m.settings.clear();
            }
            if m.persistent.as_ref().is_some_and(|p| p.0 == id) {
                m.persistent = None;
            }
            m.publish();
        })
        .register();

    let (tx, rx) = pw::channel::channel::<Cmd>();
    let m = model.clone();
    let _commands = rx.attach(ml.loop_(), move |cmd| match cmd {
        Cmd::Setting(key, json) => {
            let m = m.borrow();
            for md in [
                m.live.as_ref().map(|l| &l.1),
                m.persistent.as_ref().map(|p| &p.1),
            ]
            .into_iter()
            .flatten()
            {
                md.set_property(0, &key, Some("Spa:String:JSON"), Some(&json));
            }
        }
    });
    *CMDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(tx);

    ml.run();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{Stream, camera_apps};

    #[test]
    fn only_running_app_streams_count() {
        let s = |app: Option<&str>, running| Stream {
            app: app.map(str::to_string),
            running,
        };
        let all = [
            s(Some("Chromium"), true),
            s(Some("Snapshot"), false),
            s(Some("Chromium"), true),
            // PipeWire's own (no app name kept for it).
            s(None, true),
        ];
        assert_eq!(camera_apps(all.iter()), vec!["Chromium".to_string()]);
    }

    /// A browser's stream fed by a screen is a share, not a camera; its camera stream beside
    /// it still is one.
    #[test]
    fn a_stream_fed_by_a_screen_is_a_share() {
        let mut m = super::Model::default();
        let s = |app: &str| Stream {
            app: Some(app.into()),
            running: true,
        };
        m.streams.insert(10, s("Brave"));
        m.streams.insert(11, s("Zoom"));
        // 5: xdph's screen source, 6: the webcam.
        m.screens.insert(5);
        m.links.insert(100, (5, 10));
        m.links.insert(101, (6, 11));
        let (fed, own): (Vec<_>, Vec<_>) =
            m.streams.iter().partition(|(id, _)| m.fed_by_screen(**id));
        assert_eq!(
            super::screen_apps(fed.into_iter().map(|(_, s)| s)),
            ["Brave"]
        );
        assert_eq!(camera_apps(own.into_iter().map(|(_, s)| s)), ["Zoom"]);
        // The share stopped: its link and source gone.
        m.links.remove(&100);
        m.screens.remove(&5);
        assert!(!m.fed_by_screen(10));
    }
}

#[cfg(test)]
mod live {
    /// Connects to the running PipeWire and prints its picture (by hand: `--ignored`).
    #[tokio::test]
    #[ignore]
    async fn reads_the_live_picture() {
        let mut rx = super::watch();
        let s = tokio::time::timeout(std::time::Duration::from_secs(5), rx.wait_for(|s| s.ready))
            .await
            .expect("ready in time")
            .unwrap()
            .clone();
        println!("camera: {:?}", s.camera);
        println!("screen: {:?}", s.screen);
        println!("mono: {:?}", s.settings.get("node.features.audio.mono"));
        println!("{} settings", s.settings.len());
    }
}

#[cfg(test)]
mod live_write {
    /// Sets mono to its current value through PipeWire (by hand: `--ignored`).
    #[tokio::test]
    #[ignore]
    async fn sets_a_setting() {
        let now = super::setting("node.features.audio.mono").await.unwrap();
        super::set_setting("node.features.audio.mono", &now);
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
