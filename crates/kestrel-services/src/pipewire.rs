//! PipeWire beyond sound, through its own API (no `pw-dump` or `wpctl` processes), on kestrel's
//! one PipeWire connection: the sound service's (audio/graph.rs), which runs under the
//! supervisor (`stream::forever("audio")`) and connects again when PipeWire restarts. That
//! connection hands this part every object announced and removed (`Model::global`,
//! `Model::removed`) and says when its picture is complete (`Model::announced`); what it reads
//! is published here as a watch (`watch`). Before, this part had a connection and thread of its
//! own, with its own reconnect loop the health table never saw (QA 2026-12-05, item 30).
//!
//! What kestrel reads from it is rebuilt from PipeWire's own picture, never from a chain of
//! start/stop events: the registry announces every object on connecting, each bound object
//! sends its whole state first, and a removal drops the object. Two sync round trips mark the
//! moment that picture is complete (`State::ready`).
//!
//! - The camera: video input streams (`Stream/Input/Video`) whose node is running, by app,
//!   except those fed by a screen. The app is named by the stream or, when it names none, by
//!   its client (a portal's camera stream names only itself: Snapshot's is
//!   "org.gnome.Snapshot" with no `application.*` keys, which sit on its client, so it was
//!   dropped and the camera never showed, 2026-12-18). A stream named by nothing still counts.
//! - The screen shared: a video source that is no device (`Video/Source` made by a program:
//!   the screen-cast portal's stream, xdg-desktop-portal-hyprland's "xdph-streaming-N") linked
//!   into an app's video input, by app. It exists exactly while the share does, so the
//!   indicator shows and goes with it (Waybar's privacy module reads the same).
//! - WirePlumber's settings in force (the `sm-settings` metadata) and setting one, as
//!   `wpctl settings --save` does: the value in `sm-settings` and `persistent-sm-settings`
//!   (WirePlumber's lib/wp/settings.c, wp_settings_set and wp_settings_save).

use pipewire as pw;
use pw::client::{Client, ClientListener};
use pw::metadata::Metadata;
use pw::node::{Node, NodeListener, NodeState};
use pw::types::ObjectType;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::OnceLock;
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

/// Whether a core error event says the connection itself is gone, as pipewire-pulse reads it
/// (module-protocol-pulse/manager.c `on_core_error`: `-EPIPE` or `-EPROTO` on the core). Any
/// other is a request refused on a live connection: protocol-native answers a method on an
/// object already removed with `-ENOENT` "unknown resource" and reads on.
pub(crate) fn connection_lost(id: u32, res: i32) -> bool {
    id == pw::core::PW_ID_CORE && (res == -libc::EPIPE || res == -libc::EPROTO)
}

/// The picture as last published (not ready while the sound service's connection is down).
fn state() -> &'static watch::Sender<State> {
    static S: OnceLock<watch::Sender<State>> = OnceLock::new();
    S.get_or_init(|| watch::channel(State::default()).0)
}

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

/// PipeWire's state, now and as it changes (read on the sound service's connection: not ready
/// while it is not connected).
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

/// Sets a WirePlumber setting and keeps it across restarts (on the sound service's
/// connection; an error, logged, when it is not connected).
pub fn set_setting(key: &str, json: &str) -> Result<(), String> {
    crate::audio::wp_setting(key, json)
}

struct Stream {
    /// Who the stream itself says it belongs to.
    who: Who,
    /// The client that made it (`client.id`): the app's name when the stream gives none.
    client: Option<u32>,
    running: bool,
}

/// A client: who connected (an app, or PipeWire's and WirePlumber's own), from its props,
/// which it sends after it is announced (and a portal adds its app id to), so read from its
/// info, not the announcement.
#[derive(Clone, Debug, Default, PartialEq)]
enum Who {
    /// Not said yet.
    #[default]
    Unknown,
    /// PipeWire's or WirePlumber's own.
    Own,
    App(String),
}

/// This part's picture, kept by the sound service's connection (audio/graph.rs).
#[derive(Default)]
pub(crate) struct Model {
    streams: HashMap<u32, Stream>,
    /// Video sources made by a program, not a device: a screen being cast.
    screens: HashSet<u32>,
    /// Every link: (the node it comes out of, the node it goes into).
    links: HashMap<u32, (u32, u32)>,
    /// The bound camera stream nodes, each with its listener, the listener first so it is
    /// dropped first (`audio::play::Playing`).
    nodes: HashMap<u32, (NodeListener, Node)>,
    /// Every client, bound with its listener (the listener first, dropped first).
    clients: HashMap<u32, (ClientListener, Client)>,
    /// Who each client is, as its info last said.
    client_who: HashMap<u32, Who>,
    settings: BTreeMap<String, String>,
    /// (`sm-settings`, `persistent-sm-settings`) with their global ids.
    /// Its listener before it, so dropped first (`audio::play::Playing`).
    live: Option<(u32, pw::metadata::MetadataListener, Metadata)>,
    persistent: Option<(u32, Metadata)>,
    ready: bool,
}

/// The apps whose camera stream is running (an idle or paused stream is not a camera in use),
/// each as `Model::who` names it; PipeWire's own are not apps, and one named by nothing is
/// still a camera in use.
fn camera_apps<'a>(streams: impl Iterator<Item = (&'a Stream, Who)>) -> Vec<String> {
    let mut v: Vec<String> = streams
        .filter(|(s, _)| s.running)
        .filter_map(|(_, who)| match who {
            Who::Own => None,
            Who::App(a) => Some(a),
            Who::Unknown => Some("An app".into()),
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

/// Who the screen goes to: the apps whose video input a screen is linked into (a share paused
/// in the app is still a share). One that names no app still counts.
fn screen_apps(fed: impl Iterator<Item = Who>) -> Vec<String> {
    let mut v: Vec<String> = fed
        .map(|who| match who {
            Who::App(a) => a,
            Who::Own | Who::Unknown => "An app".into(),
        })
        .collect();
    v.sort();
    v.dedup();
    v
}

impl Model {
    /// Who a stream belongs to: the app it names, else its client's.
    fn who(&self, s: &Stream) -> Who {
        match &s.who {
            Who::Unknown => s
                .client
                .and_then(|c| self.client_who.get(&c))
                .map_or(Who::Unknown, Who::clone),
            w => w.clone(),
        }
    }

    /// The app client `id` is, as its info last said (None: PipeWire's own, or not said).
    pub(crate) fn client_app(&self, id: u32) -> Option<String> {
        match self.client_who.get(&id) {
            Some(Who::App(a)) => Some(a.clone()),
            _ => None,
        }
    }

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
            camera: camera_apps(own.into_iter().map(|(_, s)| (s, self.who(s)))),
            screen: screen_apps(fed.into_iter().map(|(_, s)| self.who(s))),
            settings: self.settings.clone(),
        };
        state().send_if_modified(|s| {
            let changed = *s != next;
            *s = next;
            changed
        });
    }
}

/// Who a stream's or a client's props name: the portal's app id first (the app's desktop
/// entry, "org.gnome.Snapshot" → "Camera"), then its name, then its program.
fn who_of(props: &pw::spa::utils::dict::DictRef) -> Who {
    match [
        "pipewire.access.portal.app_id",
        "application.name",
        "application.process.binary",
    ]
    .iter()
    .find_map(|k| props.get(k).filter(|s| !s.is_empty()))
    {
        None => Who::Unknown,
        Some("pipewire" | "wireplumber") => Who::Own,
        Some(n) => Who::App(crate::apps::name_for_class(n)),
    }
}

/// A stream's client (`client.id`).
fn client_of(props: &pw::spa::utils::dict::DictRef) -> Option<u32> {
    props.get("client.id").and_then(|v| v.parse().ok())
}

/// A registry global as the connection hands it over.
pub(crate) type Global<'a> = pw::registry::GlobalObject<&'a pw::spa::utils::dict::DictRef>;

impl Model {
    /// An object announced on the connection: kept (and bound) when it is one this part reads.
    pub(crate) fn global(
        this: &Rc<RefCell<Model>>,
        registry: &pw::registry::RegistryRc,
        g: &Global<'_>,
    ) {
        let props = g.props;
        match g.type_ {
            ObjectType::Node
                if props.and_then(|p| p.get("media.class")) == Some("Stream/Input/Video") =>
            {
                let Ok(node) = registry.bind::<Node, _>(g) else {
                    return;
                };
                let id = g.id;
                this.borrow_mut().streams.insert(
                    id,
                    Stream {
                        who: props.map_or(Who::Unknown, who_of),
                        client: props.and_then(client_of),
                        running: false,
                    },
                );
                let m2 = this.clone();
                let listener = node
                    .add_listener_local()
                    .info(move |info| {
                        let mut m = m2.borrow_mut();
                        if let Some(s) = m.streams.get_mut(&id) {
                            s.running = matches!(info.state(), NodeState::Running);
                            if let Some(p) = info.props() {
                                match who_of(p) {
                                    Who::Unknown => {}
                                    w => s.who = w,
                                }
                                s.client = client_of(p).or(s.client);
                            }
                        }
                        m.publish();
                    })
                    .register();
                this.borrow_mut().nodes.insert(id, (listener, node));
            }
            // Who connected: its props come after its announcement (and the portal's app id
            // after those), so they are read from its info as they change.
            ObjectType::Client => {
                let Ok(client) = registry.bind::<Client, _>(g) else {
                    return;
                };
                let id = g.id;
                let m2 = this.clone();
                let listener = client
                    .add_listener_local()
                    .info(move |info| {
                        let mut m = m2.borrow_mut();
                        let who = info.props().map_or(Who::Unknown, who_of);
                        if m.client_who.get(&id) != Some(&who) {
                            m.client_who.insert(id, who);
                            m.publish();
                        }
                    })
                    .register();
                this.borrow_mut().clients.insert(id, (listener, client));
            }
            // A video source a program makes (no device behind it): a screen being cast.
            ObjectType::Node
                if props.is_some_and(|p| {
                    p.get("media.class") == Some("Video/Source") && p.get("device.id").is_none()
                }) =>
            {
                let mut m = this.borrow_mut();
                m.screens.insert(g.id);
                m.publish();
            }
            ObjectType::Link => {
                let node = |k: &str| {
                    props
                        .and_then(|p| p.get(k))
                        .and_then(|v| v.parse::<u32>().ok())
                };
                if let (Some(from), Some(to)) = (node("link.output.node"), node("link.input.node"))
                {
                    let mut m = this.borrow_mut();
                    m.links.insert(g.id, (from, to));
                    m.publish();
                }
            }
            ObjectType::Metadata => match props.and_then(|p| p.get("metadata.name")) {
                Some("sm-settings") => {
                    let Ok(md) = registry.bind::<Metadata, _>(g) else {
                        return;
                    };
                    let m2 = this.clone();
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
                    this.borrow_mut().live = Some((g.id, listener, md));
                }
                Some("persistent-sm-settings") => {
                    if let Ok(md) = registry.bind::<Metadata, _>(g) {
                        this.borrow_mut().persistent = Some((g.id, md));
                    }
                }
                _ => {}
            },
            _ => {}
        }
    }

    /// Object `id` is gone from the connection.
    pub(crate) fn removed(&mut self, id: u32) {
        self.streams.remove(&id);
        self.nodes.remove(&id);
        self.clients.remove(&id);
        self.client_who.remove(&id);
        self.screens.remove(&id);
        self.links.remove(&id);
        if self.live.as_ref().is_some_and(|l| l.0 == id) {
            self.live = None;
            self.settings.clear();
        }
        if self.persistent.as_ref().is_some_and(|p| p.0 == id) {
            self.persistent = None;
        }
        self.publish();
    }

    /// The connection's two round trips are back: every object is announced and the bound ones
    /// have sent their state.
    pub(crate) fn announced(&mut self) {
        self.ready = true;
        self.publish();
    }

    /// A WirePlumber setting set as `wpctl settings --save` does: in force and kept.
    pub(crate) fn set_setting(&self, key: &str, json: &str) {
        for md in [
            self.live.as_ref().map(|l| &l.2),
            self.persistent.as_ref().map(|p| &p.1),
        ]
        .into_iter()
        .flatten()
        {
            md.set_property(0, key, Some("Spa:String:JSON"), Some(json));
        }
    }

    /// The connection ended: the bound objects (and their listeners, which hold the model) go,
    /// and nothing is known until the next one is ready (said, not the old answer kept).
    pub(crate) fn end(&mut self) {
        let gone = std::mem::take(self);
        state().send_replace(State::default());
        drop(gone);
    }
}

#[cfg(test)]
mod tests {
    use super::{Model, Stream, Who, camera_apps};

    /// Only a broken connection is one to make again; a refused request is not.
    #[test]
    fn only_a_broken_connection_is_lost() {
        let core = pipewire::core::PW_ID_CORE;
        assert!(super::connection_lost(core, -libc::EPIPE));
        assert!(super::connection_lost(core, -libc::EPROTO));
        assert!(
            !super::connection_lost(core, -libc::ENOENT),
            "unknown resource"
        );
        assert!(
            !super::connection_lost(24, -libc::EPIPE),
            "an object's own error"
        );
    }

    fn app(n: &str) -> Who {
        Who::App(n.into())
    }

    fn stream(who: Who, client: Option<u32>, running: bool) -> Stream {
        Stream {
            who,
            client,
            running,
        }
    }

    #[test]
    fn only_running_app_streams_count() {
        let m = Model::default();
        let all = [
            stream(app("Chromium"), None, true),
            stream(app("Snapshot"), None, false),
            stream(app("Chromium"), None, true),
            // PipeWire's own.
            stream(Who::Own, None, true),
        ];
        assert_eq!(
            camera_apps(all.iter().map(|s| (s, m.who(s)))),
            vec!["Chromium".to_string()]
        );
    }

    /// A portal's camera stream names no app (Snapshot's: "org.gnome.Snapshot", its
    /// `application.*` keys on its client): its client names it, and one named by nothing
    /// still shows the camera in use.
    #[test]
    fn a_stream_naming_no_app_is_named_by_its_client() {
        let mut m = Model::default();
        m.streams.insert(129, stream(Who::Unknown, Some(111), true));
        assert_eq!(
            camera_apps(m.streams.values().map(|s| (s, m.who(s)))),
            ["An app"]
        );
        // The client as its info says: kept only bound, so set as the listener would.
        let named = |m: &Model| camera_apps(m.streams.values().map(|s| (s, m.who(s))));
        let who = |m: &mut Model, w: Who| {
            m.streams.insert(129, stream(Who::Unknown, Some(111), true));
            m.client_who.insert(111, w);
        };
        who(&mut m, app("Camera"));
        assert_eq!(named(&m), ["Camera"]);
        who(&mut m, Who::Own);
        assert!(named(&m).is_empty());
    }

    /// A browser's stream fed by a screen is a share, not a camera; its camera stream beside
    /// it still is one.
    #[test]
    fn a_stream_fed_by_a_screen_is_a_share() {
        let mut m = Model::default();
        m.streams.insert(10, stream(app("Brave"), None, true));
        m.streams.insert(11, stream(app("Zoom"), None, true));
        // 5: xdph's screen source, 6: the webcam.
        m.screens.insert(5);
        m.links.insert(100, (5, 10));
        m.links.insert(101, (6, 11));
        let (fed, own): (Vec<_>, Vec<_>) =
            m.streams.iter().partition(|(id, _)| m.fed_by_screen(**id));
        assert_eq!(
            super::screen_apps(fed.into_iter().map(|(_, s)| m.who(s))),
            ["Brave"]
        );
        assert_eq!(
            camera_apps(own.into_iter().map(|(_, s)| (s, m.who(s)))),
            ["Zoom"]
        );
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
        use futures::StreamExt;
        // The picture comes from the sound service's connection.
        tokio::spawn(crate::audio::stream().for_each(|_| async {}));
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
        use futures::StreamExt;
        tokio::spawn(crate::audio::stream().for_each(|_| async {}));
        let now = super::setting("node.features.audio.mono").await.unwrap();
        super::set_setting("node.features.audio.mono", &now).unwrap();
        tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    }
}
