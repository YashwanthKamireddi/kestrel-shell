//! Sound through PipeWire's own API: the outputs, microphones, apps and cards, their levels
//! and defaults, event sounds and the microphone test. One thread owns the connection
//! (graph.rs); changes arrive as PipeWire's events, and kestrel's commands go to that thread
//! through a channel its loop listens on. It is kestrel's one long-lived PipeWire connection:
//! the camera, screen-share and WirePlumber-settings picture (`crate::pipewire`) is read on it
//! too.

use futures::{SinkExt, Stream};
use std::sync::{Arc, Mutex};

pub(crate) mod capture;
mod graph;
mod mix;
pub use mix::NAME as MIX_NAME;
mod params;
mod play;
mod record;
mod volume;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Device {
    pub name: String,
    pub description: String,
    /// 0.0..=1.5 (1.0 is 100 %).
    pub volume: f32,
    pub muted: bool,
    pub channels: u8,
    pub bluetooth: bool,
    pub headphones: bool,
    /// Something is plugged into it (an HDMI output with no screen, or a jack with nothing in
    /// it, is not), as far as the card can tell.
    pub plugged: bool,
    /// Its sound card (for the card's modes), if it has one.
    pub card: Option<u32>,
    /// Left/right balance, -1 (left) to 1 (right); 0 for mono.
    pub balance: f32,
}

/// A sound card and the modes it can run in (Bluetooth: high-quality playback or headset with
/// microphone; a laptop: analogue, HDMI…).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub index: u32,
    pub name: String,
    /// The mode in use (its name).
    pub active: String,
    /// The modes it can switch to: (name, description), unavailable ones left out.
    pub profiles: Vec<(String, String)>,
}

/// An output or microphone a card has only in another of its profiles: a laptop's speakers
/// while its headphones' profile is on (sound cards driven by UCM, SOF's among them, keep the
/// two in different profiles, and a plug in the jack, even a microphone's alone, picks the
/// headphones' one). Listed beside the outputs that exist, as GNOME's sound settings list a
/// card's every port (gvc-mixer-control.c's UI devices); choosing one switches the card to
/// `profile` and makes the output it brings the default (`Command::Port`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Port {
    pub card: u32,
    /// Its name on the card (`[Out] Speaker`).
    pub name: String,
    /// What it is called to a person ("Speaker").
    pub description: String,
    pub output: bool,
    pub headphones: bool,
    /// The profile that brings it: of the available ones that have it, the one keeping most of
    /// the card's ports in use the other way (the microphone stays when the output changes),
    /// then the card's own ranking.
    pub profile: String,
}

/// An app playing sound (all its streams together, like a volume mixer's row).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct App {
    /// Its name as it gives it ("Chromium", "Spotify").
    pub name: String,
    /// Its icon name, or its program's name to look one up by.
    pub icon: String,
    /// Its streams (a browser has one per tab playing).
    pub streams: Vec<u32>,
    /// The process each of its streams comes from (`application.process.id`), in `streams`'
    /// order; 0 when the stream does not say.
    pub pids: Vec<u32>,
    /// 0.0..=1.5, the loudest of its streams.
    pub volume: f32,
    /// Every stream muted.
    pub muted: bool,
    pub channels: u8,
    /// The output it plays on (a sink name), when all its streams share one.
    pub sink: String,
}

impl App {
    /// Its icon file: the name it gives, else the icon of the desktop entry its name or that
    /// icon name belongs to (Chromium says "chromium-browser", which themes do not have);
    /// `None` without either (its name is not guessed into an icon name).
    pub fn icon_path(&self) -> Option<std::path::PathBuf> {
        crate::icons::lookup(&self.icon).or_else(|| {
            [&self.name, &self.icon]
                .into_iter()
                .filter_map(|c| crate::apps::icon_for_class(c))
                .find_map(|i| crate::icons::lookup(&i))
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Apps playing sound, in a steady order (by name).
    pub apps: Vec<App>,
    /// Apps recording (a microphone), grouped the same way; `sink` is the source they record.
    pub recorders: Vec<App>,
    pub cards: Vec<Card>,
    /// The outputs and microphones another of a card's profiles would bring.
    pub ports: Vec<Port>,
    pub sinks: Vec<Device>,
    pub sources: Vec<Device>,
    pub default_sink: String,
    pub default_source: String,
    /// Apps currently recording from a microphone.
    pub recording: Vec<String>,
}

impl State {
    pub fn sink(&self) -> Option<&Device> {
        self.sinks.iter().find(|d| d.name == self.default_sink)
    }
    pub fn source(&self) -> Option<&Device> {
        self.sources.iter().find(|d| d.name == self.default_source)
    }

    /// The microphone recorder `a` records from (its own when all its streams share one, else
    /// the default).
    fn source_of(&self, a: &App) -> Option<&Device> {
        let name = if a.sink.is_empty() {
            &self.default_source
        } else {
            &a.sink
        };
        self.sources.iter().find(|d| d.name == *name)
    }

    /// The apps recording from a microphone (`recording`) that is muted: they hear nothing.
    pub fn hearing_nothing(&self) -> Vec<&str> {
        self.recording
            .iter()
            .filter(|n| {
                self.recorders
                    .iter()
                    .find(|a| a.name == **n)
                    .and_then(|a| self.source_of(a))
                    .is_some_and(|d| d.muted)
            })
            .map(String::as_str)
            .collect()
    }

    /// The apps recording from a microphone that hears: a muted one is not in use (GNOME 50's
    /// and ChromeOS's privacy indicators leave it out).
    pub fn listening(&self) -> Vec<&str> {
        let deaf = self.hearing_nothing();
        self.recording
            .iter()
            .map(String::as_str)
            .filter(|n| !deaf.contains(n))
            .collect()
    }

    /// The muted microphones apps record from (`hearing_nothing`'s), by name.
    pub fn muted_in_use(&self) -> Vec<String> {
        let mut v: Vec<String> = self
            .recording
            .iter()
            .filter_map(|n| self.recorders.iter().find(|a| a.name == *n))
            .filter_map(|a| self.source_of(a))
            .filter(|d| d.muted)
            .map(|d| d.name.clone())
            .collect();
        v.sort();
        v.dedup();
        v
    }
}

#[derive(Clone, Debug)]
pub enum Command {
    SinkVolume(String, u8, f32),
    SinkMute(String, bool),
    SourceVolume(String, u8, f32),
    SourceMute(String, bool),
    DefaultSink(String),
    DefaultSource(String),
    /// An app's streams (their PipeWire node ids), to this level.
    AppVolume(Vec<u32>, u8, f32),
    AppMute(Vec<u32>, bool),
    /// An app's streams moved to this output.
    AppMove(Vec<u32>, String),
    /// A recording app's streams: level, mute, the microphone they record.
    RecorderVolume(Vec<u32>, u8, f32),
    RecorderMute(Vec<u32>, bool),
    RecorderMove(Vec<u32>, String),
    /// An output's left/right balance (-1 to 1).
    SinkBalance(String, f32),
    /// A card's mode (card index, profile name).
    CardProfile(u32, String),
    /// A port of another profile chosen (`Port`): the card switched to its profile, and the
    /// output or microphone that brings made the default once it is there.
    Port(Port),
    /// An event sound, at this level (0..1, as heard).
    Play(Arc<crate::sounds::Pcm>, f32),
    /// Records this many seconds from the default microphone, answered with the sound.
    Record(u32, Reply<Result<Arc<crate::sounds::Pcm>, String>>),
    /// A source with the computer's sound and the microphone together, for a recording
    /// (`mix`), answered with its name.
    Mix(Reply<Result<String, String>>),
    /// The recording is over: that source goes.
    EndMix,
}

/// What the connection's loop is sent: kestrel's commands, and its own streams' news.
enum Msg {
    Cmd(Command),
    /// An event sound has played (or failed): its stream is closed.
    Played(u64),
    /// The microphone test has heard enough, or its time is up.
    RecordEnd,
    /// A WirePlumber setting, kept across restarts (key, JSON value): `crate::pipewire`'s.
    Setting(String, String),
}

/// `msg` sent to the connection's loop after `after`, on the async runtime's timer (one timer
/// for the whole process, no thread per sound); dropped before then, it is never sent (a
/// sound closed or a recording finished early is not ended again later).
struct Later(tokio::task::AbortHandle);

impl Later {
    fn new(
        rt: &tokio::runtime::Handle,
        after: std::time::Duration,
        tx: &pipewire::channel::Sender<Msg>,
        msg: Msg,
    ) -> Later {
        let tx = tx.clone();
        let task = rt.spawn(async move {
            tokio::time::sleep(after).await;
            let _ = tx.send(msg);
        });
        Later(task.abort_handle())
    }
}

impl Drop for Later {
    fn drop(&mut self) {
        self.0.abort();
    }
}

/// An answer the audio thread sends back once (commands stay cloneable).
pub struct Reply<T>(Arc<Mutex<Option<tokio::sync::oneshot::Sender<T>>>>);

impl<T> Reply<T> {
    pub fn new(tx: tokio::sync::oneshot::Sender<T>) -> Self {
        Self(Arc::new(Mutex::new(Some(tx))))
    }

    fn send(&self, v: T) {
        if let Some(tx) = self
            .0
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        {
            let _ = tx.send(v);
        }
    }
}

impl<T> Clone for Reply<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T> std::fmt::Debug for Reply<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Reply")
    }
}

/// The running connection's commands. Replaced by each new connection: the service is
/// restarted when its connection ends (stream::forever), and commands must reach the new one.
static COMMANDS: Mutex<Option<pipewire::channel::Sender<Msg>>> = Mutex::new(None);

fn set_commands(tx: Option<pipewire::channel::Sender<Msg>>) {
    *COMMANDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = tx;
}

/// A sound source with the computer's sound and the microphone together, for a recording
/// (`mix`): its name, within two seconds, or why not.
pub async fn mix_for_recording() -> Result<String, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    command(Command::Mix(Reply::new(tx)))?;
    match tokio::time::timeout(std::time::Duration::from_secs(2), rx).await {
        Ok(Ok(r)) => r,
        Ok(Err(_)) => Err("the sound service is not running".into()),
        Err(_) => {
            // Not taken only while PipeWire is gone, and the source with it.
            let _ = command(Command::EndMix);
            Err("the sound server did not make the recording's source in time".into())
        }
    }
}

/// Hands `c` to PipeWire's thread: an error (logged) when there is no connection to take it
/// (PipeWire or WirePlumber restarting). Before, it was dropped without a word and the
/// switch showed a value that was never set.
pub fn command(c: Command) -> Result<(), String> {
    send(Msg::Cmd(c))
}

/// A WirePlumber setting set on the connection and kept across restarts
/// (`crate::pipewire::set_setting`).
pub(crate) fn wp_setting(key: &str, json: &str) -> Result<(), String> {
    send(Msg::Setting(key.into(), json.into()))
}

fn send(msg: Msg) -> Result<(), String> {
    let sent = COMMANDS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|tx| tx.send(msg));
    let why = match sent {
        Some(Ok(())) => return Ok(()),
        Some(Err(_)) => "PipeWire's thread has ended",
        None => "not connected to PipeWire",
    };
    log::error!("audio: a command not taken: {why}");
    Err("the sound server is not connected".into())
}

/// One app's stream as the graph reads it (`group_apps` gathers them by app).
struct StreamRow {
    /// Its node.
    id: u32,
    name: String,
    icon: String,
    volume: f32,
    muted: bool,
    channels: u8,
    /// The output (or microphone) node it is linked to.
    target: u32,
    /// Its `application.process.id` (0: not given).
    pid: u32,
}

/// Streams gathered into one row per app, in a steady order.
fn group_apps(streams: &[StreamRow], sinks: &[(u32, String)]) -> Vec<App> {
    let mut apps: Vec<App> = Vec::new();
    for StreamRow {
        id: index,
        name,
        icon,
        volume,
        muted,
        channels,
        target: sink,
        pid,
    } in streams
    {
        let sink_name = sinks
            .iter()
            .find(|(i, _)| i == sink)
            .map(|(_, n)| n.clone())
            .unwrap_or_default();
        match apps.iter_mut().find(|a| a.name == *name) {
            Some(a) => {
                a.streams.push(*index);
                a.pids.push(*pid);
                a.volume = a.volume.max(*volume);
                a.muted &= *muted;
                if a.sink != sink_name {
                    a.sink.clear();
                }
            }
            None => apps.push(App {
                name: name.clone(),
                icon: icon.clone(),
                streams: vec![*index],
                pids: vec![*pid],
                volume: *volume,
                muted: *muted,
                channels: *channels,
                sink: sink_name,
            }),
        }
    }
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// What a window's process plays: of every app in `apps`, the streams whose process is `pid`
/// or one it started (a browser's audio service, an Electron app's helper), each app with
/// only those of its streams. `parent` gives a process's parent (`parent_of`, from /proc); a
/// stream's process is walked up towards the first process (at most `DEPTH` steps), so only
/// the streams' few processes are read, never the whole process table.
pub fn streams_of(apps: &[App], pid: u32, parent: impl Fn(u32) -> Option<u32>) -> Vec<App> {
    const DEPTH: usize = 16;
    if pid == 0 {
        return Vec::new();
    }
    let from = |mut p: u32| {
        for _ in 0..DEPTH {
            if p == pid {
                return true;
            }
            match parent(p) {
                Some(up) if up > 1 && up != p => p = up,
                _ => return false,
            }
        }
        false
    };
    apps.iter()
        .filter_map(|a| {
            let (streams, pids): (Vec<u32>, Vec<u32>) = a
                .streams
                .iter()
                .zip(&a.pids)
                .filter(|&(_, &p)| p != 0 && from(p))
                .map(|(&s, &p)| (s, p))
                .unzip();
            (!streams.is_empty()).then(|| App {
                streams,
                pids,
                ..a.clone()
            })
        })
        .collect()
}

/// A process's parent, from /proc/PID/stat (its fourth field, after the name in brackets,
/// which may itself hold spaces and brackets).
pub fn parent_of(pid: u32) -> Option<u32> {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    stat.rsplit_once(')')?
        .1
        .split_whitespace()
        .nth(1)?
        .parse()
        .ok()
}

/// The service's state stream: a snapshot on start and after every change.
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(8, async |mut out| {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        // The thread's end ends the stream, whoever still holds a sender.
        let (ended, mut end) = tokio::sync::oneshot::channel::<()>();
        // The runtime this stream runs on: its timer ends sounds and the microphone test.
        let rt = tokio::runtime::Handle::current();
        std::thread::Builder::new()
            .name("kestrel-audio".into())
            .spawn(move || {
                if let Err(e) = graph::run(tx, rt) {
                    log::warn!("audio: could not connect to PipeWire: {e}");
                }
                drop(ended);
            })
            .ok();
        loop {
            let s = tokio::select! {
                s = rx.recv() => s,
                _ = &mut end => None,
            };
            let Some(s) = s else { return };
            if out.send(s).await.is_err() {
                return;
            }
        }
    })
}

/// Every output plays in mono (WirePlumber's own setting, kept by it).
pub async fn mono() -> Option<bool> {
    crate::pipewire::setting(MONO)
        .await
        .map(|v| v.trim() == "true")
}

/// Not connected: an error (logged by `send`).
pub async fn set_mono(on: bool) -> Result<(), String> {
    crate::pipewire::set_setting(MONO, if on { "true" } else { "false" })
}

const MONO: &str = "node.features.audio.mono";

#[cfg(test)]
mod tests {
    /// An app recording from a muted microphone hears nothing and is not "listening"; one on
    /// another microphone still is, and Unmute turns on only the muted one in use.
    #[test]
    fn a_muted_microphone_is_not_in_use() {
        let mic = |name: &str, muted| super::Device {
            name: name.into(),
            muted,
            ..Default::default()
        };
        let app = |name: &str, source: &str| super::App {
            name: name.into(),
            sink: source.into(),
            ..Default::default()
        };
        let mut st = super::State {
            sources: vec![mic("laptop", true), mic("usb", false), mic("spare", true)],
            default_source: "laptop".into(),
            recorders: vec![app("Discord", "laptop"), app("OBS", "usb"), app("Zoom", "")],
            recording: vec!["Discord".into(), "OBS".into(), "Zoom".into()],
            ..Default::default()
        };
        // Zoom's streams record from more than one: the default's mute decides.
        assert_eq!(st.hearing_nothing(), ["Discord", "Zoom"]);
        assert_eq!(st.listening(), ["OBS"]);
        assert_eq!(st.muted_in_use(), ["laptop"]);
        st.sources[0].muted = false;
        assert!(st.hearing_nothing().is_empty());
        assert_eq!(st.listening(), ["Discord", "OBS", "Zoom"]);
    }

    #[test]
    fn streams_group_into_one_row_per_app() {
        let sinks = vec![(1, "speaker".to_string()), (2, "pods".to_string())];
        let s = |i: u32, n: &str, v: f32, m: bool, sink: u32| super::StreamRow {
            id: i,
            name: n.to_string(),
            icon: n.to_lowercase(),
            volume: v,
            muted: m,
            channels: 2,
            target: sink,
            pid: 100 + i,
        };
        let apps = super::group_apps(
            &[
                s(10, "Chromium", 0.5, false, 1),
                s(11, "Chromium", 0.8, true, 2),
                s(12, "mpv", 1.0, true, 1),
            ],
            &sinks,
        );
        assert_eq!(apps.len(), 2);
        assert_eq!(apps[0].name, "Chromium");
        assert_eq!(apps[0].streams, vec![10, 11]);
        assert_eq!(apps[0].pids, vec![110, 111]);
        assert!((apps[0].volume - 0.8).abs() < 1e-6);
        assert!(!apps[0].muted, "muted only when every stream is");
        assert!(apps[0].sink.is_empty(), "two outputs: no single one");
        assert_eq!(apps[1].sink, "speaker");
        assert!(apps[1].muted);
    }

    /// A window's process finds the streams it plays itself and those its children play (a
    /// browser's audio service), never another app's.
    #[test]
    fn a_window_finds_its_own_streams_and_its_childrens() {
        let app = |name: &str, streams: Vec<u32>, pids: Vec<u32>| super::App {
            name: name.into(),
            streams,
            pids,
            ..Default::default()
        };
        let apps = [
            // Chromium plays from its audio service (pid 210, a child of 200) and from a
            // second, unrelated profile (pid 300).
            app("Chromium", vec![1, 2], vec![210, 300]),
            app("mpv", vec![3], vec![400]),
            app("Unknown", vec![4], vec![0]),
        ];
        let parent = |p: u32| match p {
            210 => Some(200),
            200 | 300 | 400 => Some(1),
            _ => None,
        };
        let found = super::streams_of(&apps, 200, parent);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "Chromium");
        assert_eq!(found[0].streams, vec![1]);
        let mpv = super::streams_of(&apps, 400, parent);
        assert_eq!(mpv[0].streams, vec![3]);
        assert!(super::streams_of(&apps, 999, parent).is_empty());
        assert!(super::streams_of(&apps, 0, parent).is_empty());
    }

    #[test]
    fn reads_a_parent_from_proc() {
        let me = std::process::id();
        let parent = super::parent_of(me).expect("this test's own parent");
        assert!(parent > 0 && parent != me);
    }
}
