//! The sound service's PipeWire connection: the audio part of PipeWire's graph kept as a
//! model, published as `State` after every change, and kestrel's commands carried out on it.
//!
//! What is read, and from where (the same sources pipewire-pulse reads to answer PulseAudio
//! clients, module-protocol-pulse/collect.c, so every number matches what pactl showed):
//! - Outputs and microphones: `Audio/Sink`, `Audio/Source` (and `Audio/Source/Virtual`,
//!   `Audio/Duplex`) nodes. Their volume and mute: the card's active route for the node's
//!   device (`Route` param, matched by `card.profile.device`) when it has one, else the node's
//!   `Props`. Its port: the card's port (`EnumRoute`) for the node's device in the active
//!   profile that is the active route, else the first of them; plugged in: that port's
//!   availability.
//! - Apps playing and recording: `Stream/Output/Audio` and `Stream/Input/Audio` nodes, their
//!   `Props`, and the device each is linked to (the graph's links).
//! - Cards and their profiles: `Audio/Device` devices (`EnumProfile`, `Profile`).
//! - The defaults: WirePlumber's `default` metadata (`default.audio.sink` / `.source`).
//!
//! Params are read as pipewire-pulse's manager reads them: when an object's info says a param
//! changed (its flags' serial bit flips), it is enumerated afresh under a new sequence number,
//! and the new list replaces the old only once a core sync after it returns, so a list is never
//! seen half-read.
//!
//! What is set, and how (pipewire-pulse's and wpctl's own ways): volume and mute through the
//! card's route (saved, so WirePlumber restores it) or the node's `Props`; the default
//! through `default.configured.audio.sink` / `.source`; an app moved through its
//! `target.object` / `target.node` metadata; a card's profile through its `Profile` param.
//!
//! The connection is kestrel's one long-lived PipeWire connection: every object announced and
//! removed is handed to the camera, screen-share and settings picture as well
//! (`crate::pipewire::Model`), which is ready with the same two round trips and ends with it.

use super::{
    Card, Command, Device, Msg, Port, State, group_apps, mix, params, play, record, volume,
};
use pipewire as pw;
use pw::device::{Device as PwDevice, DeviceListener};
use pw::metadata::{Metadata, MetadataListener};
use pw::node::{Node, NodeListener};
use pw::spa::param::{ParamInfo, ParamInfoFlags, ParamType};
use pw::spa::pod::Pod;
use pw::spa::sys::SPA_PARAM_AVAILABILITY_no as UNAVAILABLE;
use pw::spa::utils::result::{SpaResult, SpaSuccess};
use pw::types::ObjectType;
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

const NODE_PARAMS: &[ParamType] = &[ParamType::Props];
const DEVICE_PARAMS: &[ParamType] = &[
    ParamType::EnumProfile,
    ParamType::Profile,
    ParamType::EnumRoute,
    ParamType::Route,
];

/// The node classes the service follows.
const CLASSES: &[&str] = &[
    "Audio/Sink",
    "Audio/Source",
    "Audio/Source/Virtual",
    "Audio/Duplex",
    "Stream/Output/Audio",
    "Stream/Input/Audio",
];

/// The app's own name in an ALSA client's: pipewire-alsa names every app that reaches PipeWire
/// through ALSA "PipeWire ALSA [program]" (pcm_pipewire.c, `PipeWire ALSA [%s]` with the
/// program's name), so voxtype's dictation read "PipeWire ALSA [voxtype]" in the privacy menu.
fn alsa_client(name: &str) -> &str {
    name.strip_prefix("PipeWire ALSA [")
        .and_then(|n| n.strip_suffix(']'))
        .filter(|n| !n.is_empty())
        .unwrap_or(name)
}

fn is_sink(class: &str) -> bool {
    matches!(class, "Audio/Sink" | "Audio/Duplex")
}

fn is_source(class: &str) -> bool {
    matches!(
        class,
        "Audio/Source" | "Audio/Source/Virtual" | "Audio/Duplex"
    )
}

/// An object's params of interest: the lists in force, and the ones being read.
#[derive(Default)]
struct Params {
    /// Each param's flags as last announced (a flipped serial bit: it changed).
    flags: HashMap<u32, u32>,
    have: HashMap<u32, Vec<Vec<u8>>>,
    pending: HashMap<u32, Pending>,
}

/// A param list being read: its enumeration's sequence number, what has arrived, and the core
/// sync whose return says all of it has.
struct Pending {
    seq: i32,
    pods: Vec<Vec<u8>>,
    sync: i32,
}

impl Params {
    /// The wanted params that are new or changed since last read, with their flags as
    /// announced (recorded by `read_params` once each one's reading is asked for, so one whose
    /// asking failed is asked for again at the next announcement).
    fn changed(&self, infos: &[ParamInfo], wanted: &[ParamType]) -> Vec<(ParamType, u32)> {
        infos
            .iter()
            .filter(|p| wanted.contains(&p.id()) && p.flags().contains(ParamInfoFlags::READ))
            .filter(|p| self.flags.get(&p.id().as_raw()) != Some(&p.flags().bits()))
            .map(|p| (p.id(), p.flags().bits()))
            .collect()
    }

    fn add(&mut self, seq: i32, id: ParamType, pod: &Pod) {
        if let Some(p) = self.pending.get_mut(&id.as_raw())
            && p.seq == seq
        {
            p.pods.push(pod.as_bytes().to_vec());
        }
    }

    /// The lists whose reading ended with core sync `sync` take effect; whether any did.
    fn commit(&mut self, sync: i32) -> bool {
        let done: Vec<u32> = self
            .pending
            .iter()
            .filter(|(_, p)| p.sync == sync)
            .map(|(k, _)| *k)
            .collect();
        for k in &done {
            if let Some(p) = self.pending.remove(k) {
                self.have.insert(*k, p.pods);
            }
        }
        !done.is_empty()
    }

    fn pods(&self, id: ParamType) -> impl Iterator<Item = &Pod> {
        self.have
            .get(&id.as_raw())
            .into_iter()
            .flatten()
            .filter_map(|b| Pod::from_bytes(b))
    }
}

struct NodeObj {
    class: String,
    props: HashMap<String, String>,
    params: Params,
    /// Before its object: dropped first (`audio::play::Playing`).
    _listener: NodeListener,
    proxy: Node,
}

impl NodeObj {
    fn prop(&self, k: &str) -> &str {
        self.props.get(k).map_or("", String::as_str)
    }

    /// Its `Props` (the first object to carry each field), once read.
    fn volume(&self) -> Option<params::Volume> {
        let mut it = self.params.pods(ParamType::Props).map(params::volume);
        let first = it.next()?;
        Some(it.fold(first, |v, next| v.or(&next)))
    }
}

struct DeviceObj {
    name: String,
    params: Params,
    /// Before its object: dropped first (`audio::play::Playing`).
    _listener: DeviceListener,
    proxy: PwDevice,
}

struct Model {
    out: tokio::sync::mpsc::UnboundedSender<State>,
    nodes: BTreeMap<u32, NodeObj>,
    devices: BTreeMap<u32, DeviceObj>,
    /// Every link: (the node it comes out of, the node it goes into).
    links: HashMap<u32, (u32, u32)>,
    /// The default metadata: its id, its listener and itself, the listener before it so it is
    /// dropped first (`audio::play::Playing`).
    default: Option<(u32, MetadataListener, Metadata)>,
    default_sink: String,
    default_source: String,
    /// The last param enumeration's own sequence number (the one the protocol replaces).
    seq: i32,
    ready: bool,
    sent: Option<State>,
    /// A port of another profile chosen (`Command::Port`): its card is switching, and the
    /// output or microphone it brings is made the default once it is there.
    wanted: Option<Port>,
    playing: HashMap<u64, play::Playing>,
    sounds: u64,
    recording: Option<record::Recording>,
    /// Every port (`mix` links ports), and the recording's source: its proxy, its node's id.
    ports: HashMap<u32, mix::Port>,
    mix: Option<mix::Mix>,
    mix_node: Option<u32>,
    /// The connection's registry (`mix` destroys its source through it).
    registry: Option<pw::registry::RegistryRc>,
    /// The connection's loop, ended when the connection turns out broken (`read_params`).
    lost: pw::main_loop::MainLoopWeak,
    /// The async runtime whose timer ends sounds and the microphone test (`super::Later`).
    rt: tokio::runtime::Handle,
    /// The picture beside this one on the connection: who each client is, the name of an app
    /// whose stream names none (`crate::pipewire::Model::client_app`).
    picture: Rc<RefCell<crate::pipewire::Model>>,
}

/// The `name` in a default's JSON value (`{ "name": "alsa_output…" }`).
fn json_name(v: &str) -> String {
    serde_json::from_str::<serde_json::Value>(v)
        .ok()
        .and_then(|j| j.get("name")?.as_str().map(str::to_string))
        .unwrap_or_default()
}

impl Model {
    fn publish(&mut self) {
        if !self.ready {
            return;
        }
        self.finish_switch();
        let s = self.snapshot();
        if self.sent.as_ref() != Some(&s) {
            self.sent = Some(s.clone());
            let _ = self.out.send(s);
        }
    }

    /// The card's active route serving node `n`, with the card.
    fn route(&self, n: &NodeObj) -> Option<(&DeviceObj, params::Route)> {
        let card = self
            .devices
            .get(&n.prop("device.id").parse::<u32>().ok()?)?;
        let device: i32 = n.prop("card.profile.device").parse().ok()?;
        let r = card
            .params
            .pods(ParamType::Route)
            .filter_map(params::route)
            .find(|r| r.device == device)?;
        Some((card, r))
    }

    /// The port a device node plays or records through, as pipewire-pulse names its active
    /// port (collect.c, `collect_port_info`): of the card's ports serving the node's device in
    /// the active profile, in the node's direction, the active route's, else the first. None
    /// for a node with no card (a virtual output) or a card that lists no ports for it.
    fn port(&self, n: &NodeObj, output: bool) -> Option<params::Port> {
        let card = self
            .devices
            .get(&n.prop("device.id").parse::<u32>().ok()?)?;
        let device: i32 = n.prop("card.profile.device").parse().ok()?;
        let profile = card
            .params
            .pods(ParamType::Profile)
            .find_map(params::active_profile)?;
        let active = self.route(n).map(|(_, r)| r.index);
        let direction = if output {
            pw::spa::sys::SPA_DIRECTION_OUTPUT
        } else {
            pw::spa::sys::SPA_DIRECTION_INPUT
        };
        let mut ports = card
            .params
            .pods(ParamType::EnumRoute)
            .filter_map(params::port)
            .filter(|p| {
                p.direction == direction
                    && p.profiles.contains(&profile)
                    && p.devices.contains(&device)
            });
        let first = ports.next()?;
        if Some(first.index) == active {
            return Some(first);
        }
        Some(ports.find(|p| Some(p.index) == active).unwrap_or(first))
    }

    /// Card `d`'s ports that only another of its profiles has (`State::ports`): available (or
    /// not known to be unplugged), each with the profile that brings it. None for a Bluetooth
    /// card (its profiles are its modes, offered as such) or one switched off.
    fn other_ports(&self, index: u32, d: &DeviceObj) -> Vec<Port> {
        if d.name.starts_with("bluez_") {
            return Vec::new();
        }
        let Some(active) = d
            .params
            .pods(ParamType::Profile)
            .find_map(params::active_profile)
        else {
            return Vec::new();
        };
        let profiles: Vec<params::Profile> = d
            .params
            .pods(ParamType::EnumProfile)
            .filter_map(params::profile)
            .filter(|p| p.available != UNAVAILABLE && p.name != "off" && p.name != "pro-audio")
            .collect();
        let ports: Vec<params::Port> = d
            .params
            .pods(ParamType::EnumRoute)
            .filter_map(params::port)
            .collect();
        let output = pw::spa::sys::SPA_DIRECTION_OUTPUT;
        ports
            .iter()
            .filter(|p| p.available != UNAVAILABLE && !p.profiles.contains(&active))
            .filter_map(|p| {
                // Of the profiles with it, the one keeping most of the active profile's ports
                // the other way, then the card's ranking (GNOME keeps the other direction's
                // profile part too: gvc_mixer_ui_device_get_best_profile).
                let kept = |f: i32| {
                    ports
                        .iter()
                        .filter(|q| q.direction != p.direction)
                        .filter(|q| q.profiles.contains(&active) && q.profiles.contains(&f))
                        .count()
                };
                let best = profiles
                    .iter()
                    .filter(|f| p.profiles.contains(&f.index))
                    .max_by_key(|f| (kept(f.index), f.priority))?;
                let name = p.name.to_lowercase();
                Some(Port {
                    card: index,
                    name: p.name.clone(),
                    description: if p.description.is_empty() {
                        p.name.clone()
                    } else {
                        p.description.clone()
                    },
                    output: p.direction == output,
                    headphones: p.direction == output && name.contains("headphone"),
                    profile: best.name.clone(),
                })
            })
            .collect()
    }

    /// The switch `Command::Port` started, finished: once a node of the chosen card plays (or
    /// records) through the chosen port, it is made the default (WirePlumber would otherwise
    /// pick by its own ranking, which may be another output), as GNOME does once the profile's
    /// sink appears.
    fn finish_switch(&mut self) {
        let Some(want) = self.wanted.as_ref() else {
            return;
        };
        let found = self
            .nodes
            .values()
            .filter(|n| {
                if want.output {
                    is_sink(&n.class)
                } else {
                    is_source(&n.class)
                }
            })
            .filter(|n| n.prop("device.id").parse::<u32>().ok() == Some(want.card))
            .find(|n| {
                self.port(n, want.output)
                    .is_some_and(|p| p.name == want.name)
            })
            .map(|n| n.prop("node.name").to_string());
        if let Some(name) = found {
            let key = if want.output {
                "default.configured.audio.sink"
            } else {
                "default.configured.audio.source"
            };
            self.set_default(key, &name);
            self.wanted = None;
        }
    }

    /// A device node's volume, mute and channel map: its route's when it has one, else its own.
    fn device_volume(&self, n: &NodeObj) -> Option<params::Volume> {
        let own = n.volume()?;
        Some(match self.route(n) {
            Some((_, r)) => r.props.or(&own),
            None => own,
        })
    }

    fn device(&self, n: &NodeObj, output: bool) -> Option<Device> {
        let v = self.device_volume(n)?;
        let port = self.port(n, output);
        let gains = v.volumes.unwrap_or_else(|| vec![1.0]);
        let name = n.prop("node.name").to_string();
        let description = [n.prop("node.description"), n.prop("node.nick")]
            .into_iter()
            .find(|s| !s.is_empty())
            .unwrap_or(&name)
            .to_string();
        let plugged = port.as_ref().is_none_or(|p| p.available != UNAVAILABLE);
        let port = port.map(|p| p.name.to_lowercase()).unwrap_or_default();
        Some(Device {
            plugged,
            card: n.prop("device.id").parse().ok(),
            balance: if output {
                volume::balance(&gains, v.map.as_deref().unwrap_or(&[]))
            } else {
                0.0
            },
            bluetooth: name.starts_with("bluez_"),
            headphones: output && (port.contains("headphone") || name.starts_with("bluez_")),
            description,
            volume: volume::level(&gains),
            muted: v.mute.unwrap_or(false),
            channels: u8::try_from(gains.len()).unwrap_or(u8::MAX),
            name,
        })
    }

    /// The node a stream is linked to (its output for a playing one, its source for a
    /// recording one); `u32::MAX` while it is linked to none.
    fn linked(&self, id: u32, playing: bool) -> u32 {
        self.links
            .values()
            .find_map(|&(from, to)| match playing {
                true if from == id => Some(to),
                false if to == id => Some(from),
                _ => None,
            })
            .unwrap_or(u32::MAX)
    }

    fn snapshot(&self) -> State {
        let mut st = State {
            default_sink: self.default_sink.clone(),
            default_source: self.default_source.clone(),
            ..State::default()
        };
        for (&index, d) in &self.devices {
            let profiles: Vec<params::Profile> = d
                .params
                .pods(ParamType::EnumProfile)
                .filter_map(params::profile)
                .collect();
            let active = d
                .params
                .pods(ParamType::Profile)
                .find_map(params::active_profile);
            st.cards.push(Card {
                index,
                name: d.name.clone(),
                active: profiles
                    .iter()
                    .find(|p| Some(p.index) == active)
                    .map(|p| p.name.clone())
                    .unwrap_or_default(),
                profiles: profiles
                    .iter()
                    .filter(|p| p.available != UNAVAILABLE && p.name != "off")
                    .map(|p| (p.name.clone(), p.description.clone()))
                    .collect(),
            });
            st.ports.extend(self.other_ports(index, d));
        }
        let mut sink_names = Vec::new();
        let mut source_names = Vec::new();
        let mut streams = Vec::new();
        let mut recordings = Vec::new();
        for (&id, n) in &self.nodes {
            if is_sink(&n.class)
                && let Some(d) = self.device(n, true)
            {
                sink_names.push((id, d.name.clone()));
                st.sinks.push(d);
            }
            if is_source(&n.class)
                && let Some(d) = self.device(n, false)
            {
                source_names.push((id, d.name.clone()));
                st.sources.push(d);
            }
            let playing = n.class == "Stream/Output/Audio";
            if !playing && n.class != "Stream/Input/Audio" {
                continue;
            }
            let Some(v) = n.volume() else {
                continue;
            };
            let gains = v.volumes.unwrap_or_else(|| vec![1.0]);
            // A stream naming no app (a GStreamer `pipewiresrc`'s, a portal's): its client's
            // name, as the camera's are named (crate::pipewire).
            let client = || {
                n.prop("client.id")
                    .parse::<u32>()
                    .ok()
                    .and_then(|c| self.picture.borrow().client_app(c))
            };
            let icon = Some(n.prop("application.icon_name"))
                .filter(|s| !s.is_empty())
                .unwrap_or(n.prop("application.process.binary"))
                .to_string();
            let name = if playing {
                // System sounds (a notification's ding, kestrel's own) and level meters are
                // not apps.
                let role = n.prop("media.role").to_lowercase();
                if role == "event"
                    || role == "notification"
                    || n.prop("application.id") == "org.PulseAudio.pavucontrol"
                {
                    continue;
                }
                [
                    alsa_client(n.prop("application.name")),
                    n.prop("application.process.binary"),
                ]
                .into_iter()
                .find(|s| !s.is_empty())
                .map(str::to_string)
                .or_else(client)
                .unwrap_or_else(|| "An app".into())
            } else {
                match Some(alsa_client(n.prop("application.name"))).filter(|s| !s.is_empty()) {
                    // kestrel's own level meters, visualiser and microphone test are not
                    // "recording".
                    Some(raw) if raw.starts_with("kestrel") => continue,
                    // The app's own name: no stream suffix ("Chromium input"), and its
                    // desktop entry's name for a program name ("vesktop").
                    Some(raw) => crate::apps::name_for_class(
                        raw.trim_end_matches(" input").trim_end_matches(" capture"),
                    ),
                    None => client().unwrap_or_else(|| "An app".into()),
                }
            };
            let row = super::StreamRow {
                id,
                name,
                icon,
                volume: volume::level(&gains),
                muted: v.mute.unwrap_or(false),
                channels: u8::try_from(gains.len()).unwrap_or(u8::MAX),
                target: self.linked(id, playing),
                // The process it comes from (a window's, or one that window started).
                pid: n.prop("application.process.id").parse().unwrap_or(0),
            };
            if playing {
                streams.push(row);
            } else {
                recordings.push(row);
            }
        }
        let mut rec: Vec<String> = recordings
            .iter()
            .filter(|r| source_names.iter().any(|(i, _)| *i == r.target))
            .map(|r| r.name.clone())
            .collect();
        rec.sort();
        rec.dedup();
        st.recording = rec;
        st.apps = group_apps(&streams, &sink_names);
        st.recorders = group_apps(&recordings, &source_names);
        st
    }

    /// The output (or microphone) named `name`.
    /// Links the recording's source once its ports are there (`mix::Mix::wire`).
    fn wire_mix(&mut self, core: &pw::core::CoreRc) {
        let (Some(node), true) = (
            self.mix_node,
            self.mix.as_ref().is_some_and(mix::Mix::waiting),
        ) else {
            return;
        };
        let sink = self.find(&self.default_sink, true);
        let source = self.find(&self.default_source, false);
        if let Some(m) = self.mix.as_mut() {
            m.wire(core, &self.ports, node, sink, source);
        }
    }

    fn find(&self, name: &str, sink: bool) -> Option<u32> {
        self.nodes
            .iter()
            .find(|(_, n)| {
                (if sink {
                    is_sink(&n.class)
                } else {
                    is_source(&n.class)
                }) && n.prop("node.name") == name
            })
            .map(|(id, _)| *id)
    }

    /// Sets a node's volumes and/or mute: through its card's route when it has one (saved
    /// with it), else on the node.
    fn set_volume(&self, id: u32, gains: Option<&[f32]>, mute: Option<bool>) {
        let Some(n) = self.nodes.get(&id) else {
            return;
        };
        if let Some((card, r)) = self.route(n) {
            if let Some(b) = params::route_pod(r.index, r.device, gains, mute)
                && let Some(pod) = Pod::from_bytes(&b)
            {
                card.proxy.set_param(ParamType::Route, 0, pod);
            }
        } else if let Some(b) = params::props_pod(gains, mute)
            && let Some(pod) = Pod::from_bytes(&b)
        {
            n.proxy.set_param(ParamType::Props, 0, pod);
        }
    }

    /// The configured default output or microphone (WirePlumber makes it the default, and
    /// keeps it).
    fn set_default(&self, key: &str, name: &str) {
        if let Some((_, _, md)) = &self.default {
            let json = serde_json::json!({ "name": name }).to_string();
            md.set_property(0, key, Some("Spa:String:JSON"), Some(&json));
        }
    }

    /// Streams moved to the output (or microphone) `name`. Moved to the default, a stream
    /// forgets any target of its own and follows the default again (PulseAudio's behaviour,
    /// as pipewire-pulse keeps it).
    fn move_to(&self, ids: &[u32], name: &str, sink: bool) {
        let (Some((_, _, md)), Some(target)) = (&self.default, self.find(name, sink)) else {
            return;
        };
        let default = if sink {
            &self.default_sink
        } else {
            &self.default_source
        };
        let (node, object) = if name == default {
            ("-1".to_string(), "-1".to_string())
        } else {
            let serial = self
                .nodes
                .get(&target)
                .map_or("-1", |n| n.prop("object.serial"));
            (target.to_string(), serial.to_string())
        };
        for id in ids {
            if self
                .nodes
                .get(id)
                .is_some_and(|n| n.prop("node.dont-reconnect") == "true")
            {
                continue;
            }
            md.set_property(*id, "target.node", Some("Spa:Id"), Some(&node));
            md.set_property(*id, "target.object", Some("Spa:Id"), Some(&object));
        }
    }

    fn apply(&mut self, cmd: Command, core: &pw::core::CoreRc, tx: &pw::channel::Sender<Msg>) {
        match cmd {
            Command::SinkVolume(n, ch, v) => {
                if let Some(id) = self.find(&n, true) {
                    self.set_volume(id, Some(&volume::gains(ch, v)), None);
                }
            }
            Command::SinkMute(n, m) => {
                if let Some(id) = self.find(&n, true) {
                    self.set_volume(id, None, Some(m));
                }
            }
            Command::SourceVolume(n, ch, v) => {
                if let Some(id) = self.find(&n, false) {
                    self.set_volume(id, Some(&volume::gains(ch, v)), None);
                }
            }
            Command::SourceMute(n, m) => {
                if let Some(id) = self.find(&n, false) {
                    self.set_volume(id, None, Some(m));
                }
            }
            Command::DefaultSink(n) => {
                self.wanted = None;
                self.set_default("default.configured.audio.sink", &n);
            }
            Command::DefaultSource(n) => {
                self.wanted = None;
                self.set_default("default.configured.audio.source", &n);
            }
            Command::Port(p) => {
                let Some(d) = self.devices.get(&p.card) else {
                    return;
                };
                let index = d
                    .params
                    .pods(ParamType::EnumProfile)
                    .filter_map(params::profile)
                    .find(|f| f.name == p.profile)
                    .map(|f| f.index);
                if let Some(b) = index.and_then(params::profile_pod)
                    && let Some(pod) = Pod::from_bytes(&b)
                {
                    d.proxy.set_param(ParamType::Profile, 0, pod);
                    self.wanted = Some(p);
                }
            }
            Command::AppVolume(ids, ch, v) | Command::RecorderVolume(ids, ch, v) => {
                let gains = volume::gains(ch, v);
                for id in ids {
                    self.set_volume(id, Some(&gains), None);
                }
            }
            Command::AppMute(ids, m) | Command::RecorderMute(ids, m) => {
                for id in ids {
                    self.set_volume(id, None, Some(m));
                }
            }
            Command::AppMove(ids, sink) => self.move_to(&ids, &sink, true),
            Command::RecorderMove(ids, source) => self.move_to(&ids, &source, false),
            Command::SinkBalance(name, b) => {
                let Some(id) = self.find(&name, true) else {
                    return;
                };
                let set = self
                    .nodes
                    .get(&id)
                    .and_then(|n| self.device_volume(n))
                    .and_then(|v| {
                        volume::with_balance(v.volumes.as_deref()?, v.map.as_deref()?, b)
                    });
                if let Some(gains) = set {
                    self.set_volume(id, Some(&gains), None);
                }
            }
            Command::CardProfile(card, profile) => {
                let Some(d) = self.devices.get(&card) else {
                    return;
                };
                let index = d
                    .params
                    .pods(ParamType::EnumProfile)
                    .filter_map(params::profile)
                    .find(|p| p.name == profile)
                    .map(|p| p.index);
                if let Some(b) = index.and_then(params::profile_pod)
                    && let Some(pod) = Pod::from_bytes(&b)
                {
                    d.proxy.set_param(ParamType::Profile, 0, pod);
                }
            }
            Command::Play(pcm, level) => {
                self.sounds += 1;
                let id = self.sounds;
                if let Some(p) = play::start(core, &self.rt, id, pcm, level, tx) {
                    self.playing.insert(id, p);
                }
            }
            Command::Mix(reply) => {
                if self.mix.is_some() {
                    reply.send(Ok(mix::NAME.to_string()));
                    return;
                }
                match mix::make(core, reply.clone()) {
                    Ok(m) => {
                        self.mix = Some(m);
                        self.wire_mix(core);
                    }
                    Err(e) => reply.send(Err(e)),
                }
            }
            Command::EndMix => {
                self.mix = None;
                // Its proxy dropped, the object would stay with the connection: destroyed.
                if let (Some(id), Some(r)) = (self.mix_node.take(), self.registry.as_ref()) {
                    let _ = r.destroy_global(id);
                }
            }
            Command::Record(secs, reply) => {
                if self.recording.is_some() {
                    reply.send(Err("The microphone is already being tested".into()));
                } else {
                    self.recording = record::record(core, &self.rt, secs, reply, tx);
                }
            }
        }
    }

    /// Asks for the params of `ids` that changed (`enumerate` sends each enumeration and
    /// returns its result), then a core sync that closes them all. Each list is matched to its
    /// enumeration by the sequence number the call returns, as pipewire-pulse matches them: the
    /// native protocol sends its own message's number in place of the one given, and the
    /// replies carry that. A param whose enumeration could not be sent keeps its old flags, so
    /// its next announcement asks again. A sync that cannot be sent means the connection is
    /// broken (nothing would ever close the lists, and the service would never be ready):
    /// `lost`'s loop is ended, and the service connects again (`run`).
    fn read_params(
        seq: &mut i32,
        params: &mut Params,
        ids: Vec<(ParamType, u32)>,
        core: &pw::core::CoreRc,
        lost: &pw::main_loop::MainLoopWeak,
        enumerate: impl Fn(i32, ParamType) -> SpaResult,
    ) {
        if ids.is_empty() {
            return;
        }
        let mut started = Vec::with_capacity(ids.len());
        for (id, flags) in ids {
            *seq = seq.wrapping_add(1).max(1);
            let replies = match enumerate(*seq, id).into_result() {
                Ok(SpaSuccess::Async(s)) => s.raw(),
                Ok(SpaSuccess::Sync(_)) => *seq,
                Err(e) => {
                    log::warn!("audio: reading {id:?}: {e}");
                    continue;
                }
            };
            params.flags.insert(id.as_raw(), flags);
            started.push((id, replies));
        }
        if started.is_empty() {
            return;
        }
        let sync = match core.sync(0) {
            Ok(s) => s.seq(),
            Err(e) => {
                log::warn!("audio: the connection is broken ({e}); connecting again");
                if let Some(ml) = lost.upgrade() {
                    ml.quit();
                }
                return;
            }
        };
        for (id, seq) in started {
            params.pending.insert(
                id.as_raw(),
                Pending {
                    seq,
                    pods: Vec::new(),
                    sync,
                },
            );
        }
    }
}

type Global<'a> = pw::registry::GlobalObject<&'a pw::spa::utils::dict::DictRef>;

/// The node announced as `g`, bound and followed (its info and params).
fn bind_node(
    m: &Rc<RefCell<Model>>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    g: &Global<'_>,
    class: &str,
) {
    let Ok(node) = registry.bind::<Node, _>(g) else {
        return;
    };
    let id = g.id;
    let (mi, mp, c) = (m.clone(), m.clone(), core.clone());
    let listener = node
        .add_listener_local()
        .info(move |info| {
            let mut guard = mi.borrow_mut();
            let model = &mut *guard;
            let Some(n) = model.nodes.get_mut(&id) else {
                return;
            };
            if let Some(p) = info.props() {
                for (k, v) in p.iter() {
                    n.props.insert(k.to_string(), v.to_string());
                }
            }
            let ids = n.params.changed(info.params(), NODE_PARAMS);
            let proxy = &n.proxy;
            Model::read_params(
                &mut model.seq,
                &mut n.params,
                ids,
                &c,
                &model.lost,
                |seq, t| proxy.enum_params(seq, Some(t), 0, u32::MAX),
            );
            model.publish();
        })
        .param(move |seq, t, _, _, pod| {
            if let Some(pod) = pod
                && let Some(n) = mp.borrow_mut().nodes.get_mut(&id)
            {
                n.params.add(seq, t, pod);
            }
        })
        .register();
    let props = g
        .props
        .map(|p| {
            p.iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect()
        })
        .unwrap_or_default();
    m.borrow_mut().nodes.insert(
        id,
        NodeObj {
            class: class.to_string(),
            props,
            params: Params::default(),
            proxy: node,
            _listener: listener,
        },
    );
}

/// The sound card announced as `g`, bound and followed.
fn bind_device(
    m: &Rc<RefCell<Model>>,
    core: &pw::core::CoreRc,
    registry: &pw::registry::RegistryRc,
    g: &Global<'_>,
) {
    let Ok(device) = registry.bind::<PwDevice, _>(g) else {
        return;
    };
    let id = g.id;
    let (mi, mp, c) = (m.clone(), m.clone(), core.clone());
    let listener = device
        .add_listener_local()
        .info(move |info| {
            let mut guard = mi.borrow_mut();
            let model = &mut *guard;
            let Some(d) = model.devices.get_mut(&id) else {
                return;
            };
            if let Some(name) = info.props().and_then(|p| p.get("device.name")) {
                d.name = name.to_string();
            }
            let ids = d.params.changed(info.params(), DEVICE_PARAMS);
            let proxy = &d.proxy;
            Model::read_params(
                &mut model.seq,
                &mut d.params,
                ids,
                &c,
                &model.lost,
                |seq, t| proxy.enum_params(seq, Some(t), 0, u32::MAX),
            );
            model.publish();
        })
        .param(move |seq, t, _, _, pod| {
            if let Some(pod) = pod
                && let Some(d) = mp.borrow_mut().devices.get_mut(&id)
            {
                d.params.add(seq, t, pod);
            }
        })
        .register();
    let name = g
        .props
        .and_then(|p| p.get("device.name"))
        .unwrap_or_default()
        .to_string();
    m.borrow_mut().devices.insert(
        id,
        DeviceObj {
            name,
            params: Params::default(),
            proxy: device,
            _listener: listener,
        },
    );
}

/// WirePlumber's `default` metadata, bound and followed (the defaults in force).
fn bind_default(m: &Rc<RefCell<Model>>, registry: &pw::registry::RegistryRc, g: &Global<'_>) {
    let Ok(md) = registry.bind::<Metadata, _>(g) else {
        return;
    };
    let m2 = m.clone();
    let listener = md
        .add_listener_local()
        .property(move |subject, key, _type, value| {
            if subject == 0 {
                let mut m = m2.borrow_mut();
                let value = value.map(json_name).unwrap_or_default();
                match key {
                    // No key: everything cleared.
                    None => {
                        m.default_sink.clear();
                        m.default_source.clear();
                    }
                    Some("default.audio.sink") => m.default_sink = value,
                    Some("default.audio.source") => m.default_source = value,
                    Some(_) => return 0,
                }
                m.publish();
            }
            0
        })
        .register();
    m.borrow_mut().default = Some((g.id, listener, md));
}

/// Runs the connection until PipeWire goes away (restarted, crashed): then it returns, the
/// state stream ends with it, and stream::forever connects again.
pub(super) fn run(
    out: tokio::sync::mpsc::UnboundedSender<State>,
    rt: tokio::runtime::Handle,
) -> Result<(), pw::Error> {
    pw::init();
    let ml = pw::main_loop::MainLoopRc::new(None)?;
    let ctx = pw::context::ContextRc::new(&ml, None)?;
    let core = ctx.connect_rc(None)?;
    let registry = core.get_registry_rc()?;
    // The camera, screen-share and settings picture read on this connection; emptied (its
    // listeners freed) and said unknown when the connection ends.
    let picture = Rc::new(RefCell::new(crate::pipewire::Model::default()));
    let model = Rc::new(RefCell::new(Model {
        out,
        nodes: BTreeMap::new(),
        devices: BTreeMap::new(),
        links: HashMap::new(),
        default: None,
        default_sink: String::new(),
        default_source: String::new(),
        seq: 0,
        ready: false,
        sent: None,
        wanted: None,
        playing: HashMap::new(),
        sounds: 0,
        recording: None,
        ports: HashMap::new(),
        mix: None,
        mix_node: None,
        registry: Some(registry.clone()),
        lost: ml.downgrade(),
        rt,
        picture: picture.clone(),
    }));

    struct Ends(Rc<RefCell<crate::pipewire::Model>>);
    impl Drop for Ends {
        fn drop(&mut self) {
            self.0.borrow_mut().end();
        }
    }
    let _ends = Ends(picture.clone());

    let quit = ml.downgrade();
    // Ready once everything is read: the first round trip returns once every object is
    // announced (and bound), the second once those bound objects have sent their info, and the
    // params that info asked for are in once nothing is left pending (their own syncs, issued
    // during the second round trip, return after it).
    let first = Rc::new(RefCell::new(Some(core.sync(0)?.seq())));
    let second: Rc<RefCell<Option<i32>>> = Rc::new(RefCell::new(None));
    let announced = Cell::new(false);
    let (m, c, p) = (model.clone(), core.clone(), picture.clone());
    let _core_listener = core
        .add_listener_local()
        .done(move |id, seq| {
            if id != pw::core::PW_ID_CORE {
                return;
            }
            let seq = seq.seq();
            let mut m = m.borrow_mut();
            let mut changed = false;
            for n in m.nodes.values_mut() {
                changed |= n.params.commit(seq);
            }
            for d in m.devices.values_mut() {
                changed |= d.params.commit(seq);
            }
            if *first.borrow() == Some(seq) {
                *first.borrow_mut() = None;
                match c.sync(0) {
                    Ok(s) => *second.borrow_mut() = Some(s.seq()),
                    // Never ready on this connection: connected again.
                    Err(e) => {
                        log::warn!("audio: the connection is broken ({e}); connecting again");
                        if let Some(ml) = m.lost.upgrade() {
                            ml.quit();
                        }
                        return;
                    }
                }
            } else if *second.borrow() == Some(seq) {
                *second.borrow_mut() = None;
                announced.set(true);
                p.borrow_mut().announced();
            }
            if announced.get()
                && !m.ready
                && m.nodes.values().all(|n| n.params.pending.is_empty())
                && m.devices.values().all(|d| d.params.pending.is_empty())
            {
                m.ready = true;
                changed = true;
            }
            if changed {
                m.publish();
            }
        })
        .error(move |id, _seq, res, message| {
            if crate::pipewire::connection_lost(id, res) {
                log::warn!("audio: connection error {res}: {message}; connecting again");
                if let Some(ml) = quit.upgrade() {
                    ml.quit();
                }
            } else if id == pw::core::PW_ID_CORE {
                // A request PipeWire refused, the connection kept (a volume set on a stream
                // that ended a moment before: "unknown resource"). It was taken as the
                // connection lost: kestrel connected again, and a change made meanwhile was
                // refused as "not connected" (the user's journal, 2026-12-18 19:20).
                log::warn!("audio: PipeWire refused a request ({res}): {message}");
            } else {
                log::warn!("audio: object {id}: error {res}: {message}");
            }
        })
        .register();

    let (m, reg, c, p) = (
        model.clone(),
        registry.downgrade(),
        core.clone(),
        picture.clone(),
    );
    let (m_remove, p_remove) = (model.clone(), picture.clone());
    let _registry_listener = registry
        .add_listener_local()
        .global(move |g| {
            let Some(registry) = reg.upgrade() else {
                return;
            };
            crate::pipewire::Model::global(&p, &registry, g);
            let get = |k: &str| g.props.and_then(|p| p.get(k));
            match g.type_ {
                // The recording's own source (`mix`): not a device to list.
                ObjectType::Node if get("node.name") == Some(mix::NAME) => {
                    let mut m = m.borrow_mut();
                    m.mix_node = Some(g.id);
                    m.wire_mix(&c);
                }
                ObjectType::Port => {
                    let node = get("node.id").and_then(|v| v.parse::<u32>().ok());
                    if let (Some(node), Some(name)) = (node, get("port.name")) {
                        let mut m = m.borrow_mut();
                        m.ports.insert(
                            g.id,
                            mix::Port {
                                node,
                                name: name.to_string(),
                                out: get("port.direction") == Some("out"),
                            },
                        );
                        if m.mix_node == Some(node) {
                            m.wire_mix(&c);
                        }
                    }
                }
                ObjectType::Node => {
                    if let Some(class) = get("media.class").filter(|k| CLASSES.contains(k)) {
                        bind_node(&m, &c, &registry, g, class);
                    }
                }
                ObjectType::Device if get("media.class") == Some("Audio/Device") => {
                    bind_device(&m, &c, &registry, g);
                }
                ObjectType::Link => {
                    let node = |k: &str| get(k).and_then(|v| v.parse::<u32>().ok());
                    if let (Some(from), Some(to)) =
                        (node("link.output.node"), node("link.input.node"))
                    {
                        let mut m = m.borrow_mut();
                        m.links.insert(g.id, (from, to));
                        m.publish();
                    }
                }
                ObjectType::Metadata if get("metadata.name") == Some("default") => {
                    bind_default(&m, &registry, g);
                }
                _ => {}
            }
        })
        .global_remove(move |id| {
            p_remove.borrow_mut().removed(id);
            let mut m = m_remove.borrow_mut();
            let node = m.nodes.remove(&id);
            let device = m.devices.remove(&id);
            m.links.remove(&id);
            m.ports.remove(&id);
            if m.mix_node == Some(id) {
                m.mix_node = None;
                m.mix = None;
            }
            let default = if m.default.as_ref().is_some_and(|d| d.0 == id) {
                m.default_sink.clear();
                m.default_source.clear();
                m.default.take()
            } else {
                None
            };
            m.publish();
            // Freed outside the model's borrow (their listeners hold it).
            drop(m);
            drop((node, device, default));
        })
        .register();

    let (tx, rx) = pw::channel::channel::<Msg>();
    let (m, c, t, p) = (model.clone(), core.clone(), tx.clone(), picture.clone());
    let _commands = rx.attach(ml.loop_(), move |msg| match msg {
        Msg::Cmd(cmd) => m.borrow_mut().apply(cmd, &c, &t),
        Msg::Setting(key, json) => p.borrow().set_setting(&key, &json),
        Msg::Played(id) => {
            let p = m.borrow_mut().playing.remove(&id);
            drop(p);
        }
        Msg::RecordEnd => {
            let r = m.borrow_mut().recording.take();
            if let Some(r) = r {
                record::finish_recording(r);
            }
        }
    });
    super::set_commands(Some(tx));

    ml.run();

    super::set_commands(None);
    // The listeners hold the model and the model holds them: emptied, so both are freed.
    let mut m = model.borrow_mut();
    let held = (
        std::mem::take(&mut m.playing),
        m.recording.take(),
        std::mem::take(&mut m.nodes),
        std::mem::take(&mut m.devices),
        m.default.take(),
    );
    drop(m);
    drop(held);
    Ok(())
}
