//! Hyprland, through its two IPC sockets: events arrive on `.socket2.sock`; state is read and
//! commands are sent on `.socket.sock`. No `hyprctl` processes.

use futures::{FutureExt, SinkExt, Stream};
use serde::Deserialize;
use std::path::PathBuf;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::UnixStream;

mod binds;
mod requests;
pub mod version;
pub use binds::*;
pub use requests::*;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Workspace {
    pub id: i32,
    pub monitor: String,
    pub windows: u32,
    /// Window class of the workspace's most recently focused window (empty when none).
    pub app: String,
}

/// A window, as the overview needs it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Window {
    pub address: String,
    pub class: String,
    pub title: String,
    /// Its workspace's id; 0 on a special workspace (`special`).
    pub workspace: i32,
    /// The special workspace it is on ("special:special", the scratchpad), else empty.
    /// Hyprland names special workspaces and gives them no id.
    pub special: String,
    /// 0 = focused now; higher = longer ago.
    pub focus: i32,
    /// Position and size on its monitor, in logical pixels.
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
    pub floating: bool,
    /// Pinned: shown on every workspace, over the others.
    pub pinned: bool,
    /// 0 normal, 1 maximized, 2 fullscreen (it covers the others on its workspace).
    pub fullscreen: u8,
    /// Its process (0: not known): which window a process runs in (an agent's terminal).
    pub pid: u32,
    /// It keeps the screen on (a Wayland idle inhibitor, or Hyprland's `idle_inhibit` rule):
    /// Caffeine's page says so.
    pub inhibiting_idle: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub workspaces: Vec<Workspace>,
    pub windows: Vec<Window>,
    /// Active workspace id per monitor name.
    pub active: Vec<(String, i32)>,
    pub focused_monitor: String,
    pub window_title: String,
    pub window_class: String,
    /// The focused window's address ("0x…"), to send it something directly.
    pub window_address: String,
    /// Windows by recent use, the most recent first, counted only after a dwell (the app keeps
    /// it: `App::note_focus`); empty until known, then Hyprland's own focus order stands in.
    pub recent: Vec<String>,
    /// The focused monitor shows a fullscreen window.
    pub fullscreen: Vec<String>,
    /// The screen is being recorded or shared (a capture that has lasted over a second, so a
    /// screenshot does not count). From Hyprland's `screencast` events.
    pub screencast: bool,
    /// A monitor shows a copy of another (a mirror: a projector, a shared screen).
    pub mirrored: bool,
    /// How many monitors are plugged in, on or off (a laptop's panel turned off while a
    /// monitor is in counts): two or more and the Desk offers Present.
    pub connected: usize,
    /// The file a running wf-recorder is writing (shown when it stops).
    pub recording: Option<String>,
    /// When that recorder started (its process's start), for the bar's timer.
    pub recording_since: Option<std::time::SystemTime>,
    /// That recorder's process (stopping it stops only this one).
    pub recording_pid: Option<u32>,
    /// When the screen was last captured outside a recording (a screenshot): an image copied
    /// right after it is a screenshot.
    pub captured_at: Option<std::time::SystemTime>,
    /// The keyboard layout in use ("English (US)"); empty until known.
    pub layout: String,
    /// The namespaces of the layer surfaces mapped now ("kestrel-panel"…): what the compositor
    /// shows, so the shell can wait until one of its own is really gone.
    pub layers: Vec<String>,
    /// Each monitor's top-left corner in the compositor's layout (logical pixels), by name:
    /// where a place on that monitor is for tools that take layout coordinates (wf-recorder).
    pub origins: Vec<(String, (f32, f32))>,
    /// Each monitor's scale (buffer pixels per logical pixel), by name.
    pub scales: Vec<(String, f32)>,
    /// The special workspace (the scratchpad: "special:special") shown over each monitor's
    /// own, by monitor name; only monitors showing one.
    pub special: Vec<(String, String)>,
    /// Windows asking for attention ("0x…" addresses: Hyprland's `urgent` event, a chat that
    /// got a message, a build that finished) until they are focused or closed. Hyprland's
    /// window list does not say it; only the event does.
    pub urgent: Vec<String>,
    /// The monitors whose screen is turned off (DPMS), by name: nothing on them is shown, so
    /// nothing drawn there reaches the screen (its presentation feedback waits for the next
    /// page flip) until they are turned on.
    pub screens_off: Vec<String>,
    /// The key-binding mode (Hyprland's submap) in force, empty in the normal one: while one
    /// is, the keys do what that mode says (a virtual machine's pass-through takes every
    /// key), so the shell says so (ROADMAP-v4 U7). From the `submap` event.
    pub submap: String,
    /// The keys that leave that mode, as readable names ("Super", "Alt", "F1"): its bind that
    /// resets it, else its only bind; empty when that cannot be told.
    pub submap_exit: Vec<String>,
    /// What Hyprland found wrong in its configuration at its last load (`j/configerrors`, one
    /// line each, as it says them); empty when nothing. Read when Hyprland starts being
    /// followed and after every `configreloaded` (a file kestrel wrote, an edit by hand).
    pub config_errors: Vec<String>,
}

impl State {
    /// Whether a window on workspace `id` asks for attention.
    pub fn urgent_on(&self, id: i32) -> bool {
        self.windows
            .iter()
            .any(|w| w.workspace == id && self.urgent.contains(&w.address))
    }

    pub fn active_on(&self, monitor: &str) -> Option<i32> {
        self.active
            .iter()
            .find(|(m, _)| m == monitor)
            .map(|(_, id)| *id)
    }
}

// Every field has a default: while a monitor is being switched on or off Hyprland briefly
// reports entries without some of them (an `activeWorkspace` of `{}`), and one such entry
// made the whole state unreadable, freezing the workspaces in the bar.
#[derive(Deserialize)]
struct JWorkspace {
    #[serde(default)]
    id: i32,
    #[serde(default)]
    monitor: String,
    #[serde(default)]
    windows: u32,
}

/// A workspace as Hyprland 0.57 writes one (`CCommandFormatter`, src/ipc/s1/Commands.cpp):
/// `address` is how it is reached ("3", a named one's own name, "special:special"); `type`
/// says "normal" or "special"; `id` is there only for a numbered workspace (named and special
/// ones have none since 0.57, where they had negative ids before), so it reads 0 for them.
/// Everything has a default: a monitor switching on or off says `{}`.
#[derive(Deserialize, Default)]
struct JRef {
    #[serde(default)]
    id: i32,
    #[serde(default)]
    address: String,
    #[serde(rename = "type", default)]
    kind: String,
}

impl JRef {
    /// A special workspace (the scratchpad), by the type Hyprland gives it, not by its name
    /// (a workspace may be named "specials").
    fn special(&self) -> bool {
        self.kind == "special"
    }

    /// A window there is listed: on a numbered workspace (the only kind the bar, the overview
    /// and the window lists know; a named one, `workspace name:music`, has no number and is
    /// left out with its windows), or on a special one (`Window::special`).
    fn lists_windows(&self) -> bool {
        self.id > 0 || self.special()
    }
}

#[derive(Deserialize)]
struct JMonitor {
    #[serde(default)]
    name: String,
    #[serde(default)]
    focused: bool,
    #[serde(rename = "activeWorkspace", default)]
    active: JRef,
    /// The special workspace shown over it (the scratchpad), no name when none.
    #[serde(rename = "specialWorkspace", default)]
    special: JRef,
    /// Its screen is on (false: turned off, DPMS).
    #[serde(rename = "dpmsStatus", default = "on")]
    dpms: bool,
}

fn on() -> bool {
    true
}

#[derive(Deserialize, Default)]
struct JWindow {
    #[serde(default)]
    address: String,
    #[serde(default)]
    title: String,
    #[serde(default)]
    class: String,
    #[serde(default)]
    fullscreen: u8,
    #[serde(default)]
    monitor: i32,
}

#[derive(Deserialize)]
struct JMonitorId {
    #[serde(default)]
    id: i32,
    #[serde(default)]
    name: String,
    #[serde(default)]
    x: f32,
    #[serde(default)]
    y: f32,
    #[serde(default = "one")]
    scale: f32,
    #[serde(default)]
    disabled: bool,
    /// The monitor it shows a copy of (Hyprland's id, or "none").
    #[serde(rename = "mirrorOf", default)]
    mirror_of: String,
}

impl JMonitorId {
    fn mirrors(&self) -> bool {
        !self.mirror_of.is_empty() && self.mirror_of != "none"
    }
}

fn one() -> f32 {
    1.0
}

#[derive(Deserialize)]
struct JClient {
    #[serde(default)]
    address: String,
    workspace: JRef,
    #[serde(default)]
    class: String,
    #[serde(default)]
    title: String,
    #[serde(rename = "focusHistoryID", default)]
    focus: i32,
    #[serde(default)]
    at: (f32, f32),
    #[serde(default)]
    size: (f32, f32),
    #[serde(default)]
    floating: bool,
    #[serde(default)]
    pinned: bool,
    #[serde(rename = "inhibitingIdle", default)]
    inhibiting_idle: bool,
    #[serde(default)]
    fullscreen: u8,
    #[serde(default)]
    monitor: i32,
    #[serde(default)]
    pid: i64,
}

/// A fresh snapshot (window positions change without an event, e.g. on resize).
/// The namespaces in `j/layers` (monitor → levels → surfaces).
fn layer_names(raw: &str) -> Vec<String> {
    let Ok(v) = serde_json::from_str::<serde_json::Value>(raw) else {
        return Vec::new();
    };
    let mut names: Vec<String> = v
        .as_object()
        .into_iter()
        .flat_map(|m| m.values())
        .filter_map(|mon| mon.get("levels")?.as_object())
        .flat_map(|levels| levels.values())
        .filter_map(|level| level.as_array())
        .flatten()
        .filter_map(|l| l.get("namespace")?.as_str().map(String::from))
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

/// What Hyprland found wrong in its configuration (`j/configerrors`: a list of lines, `[""]`
/// when nothing); nothing when it cannot be asked.
async fn config_errors() -> Vec<String> {
    let Ok(raw) = request("j/configerrors").await else {
        return Vec::new();
    };
    serde_json::from_str::<Vec<String>>(raw.trim()).unwrap_or_default()
}

/// The key-binding mode in force (`j/submap`: "default" in the normal one), if Hyprland says.
async fn current_submap() -> Option<String> {
    let raw = request("j/submap").await.ok()?;
    serde_json::from_str::<String>(raw.trim()).ok()
}

/// Hyprland's state read now through its request socket. What only the event socket knows
/// (a recorder, the screen being shared, the last capture, the keyboard layout) is not in it:
/// a holder of a fuller state keeps those (`State::with_events_of`).
pub async fn snapshot() -> Option<State> {
    read_state().await.ok()
}

impl State {
    /// This state (read through the request socket: `snapshot`) with what only the event
    /// socket knows taken from `known`, the last full state: applied as it was, a snapshot
    /// said no recorder, and the shell announced a recording still running as saved (a
    /// recording 2026-11-26: the overview opened during one).
    #[must_use]
    pub fn with_events_of(mut self, known: &State) -> State {
        self.screencast = known.screencast;
        self.recording.clone_from(&known.recording);
        self.recording_pid = known.recording_pid;
        self.recording_since = known.recording_since;
        self.captured_at = known.captured_at;
        self.layout.clone_from(&known.layout);
        self.submap.clone_from(&known.submap);
        self.submap_exit.clone_from(&known.submap_exit);
        self.config_errors.clone_from(&known.config_errors);
        self
    }
}

async fn read_state() -> anyhow::Result<State> {
    // Asked at once (each its own connection), not one after another.
    let (ws_raw, clients_raw, mons_raw, win_raw, layers_raw) = tokio::join!(
        request("j/workspaces"),
        request("j/clients"),
        // Every monitor, so one showing a copy of another (a mirror) is seen; the off and
        // mirroring ones are left out below, as `j/monitors` leaves them.
        request("j/monitors all"),
        request("j/activewindow"),
        request("j/layers"),
    );
    // Every part read or the read fails, saying which: a part that failed to parse made every
    // window (or the layers, or the focused window) vanish for that read (QA 2026-12-05).
    let layers = layer_names(&layers_raw?);
    let ws: Vec<JWorkspace> = serde_json::from_str(&ws_raw?)?;
    let clients: Vec<JClient> =
        serde_json::from_str(&clients_raw?).map_err(|e| anyhow::anyhow!("j/clients: {e}"))?;
    // Per workspace: the class of the window focused most recently (lowest history id).
    let app_on = |id: i32| {
        clients
            .iter()
            .filter(|c| c.workspace.id == id && !c.class.is_empty())
            .min_by_key(|c| c.focus)
            .map(|c| c.class.clone())
            .unwrap_or_default()
    };
    let mons_raw = mons_raw?;
    let all: Vec<JMonitorId> = serde_json::from_str(&mons_raw)?;
    let mirrored = all.iter().any(|m| !m.disabled && m.mirrors());
    let connected = all.len();
    // The monitors with a picture of their own (the same entries, in the same order).
    let own = |m: &JMonitorId| !m.disabled && !m.mirrors();
    let mons: Vec<JMonitor> = serde_json::from_str::<Vec<JMonitor>>(&mons_raw)?
        .into_iter()
        .zip(&all)
        .filter(|(_, m)| own(m))
        .map(|(j, _)| j)
        .collect();
    let mon_ids: Vec<JMonitorId> = all.into_iter().filter(own).collect();
    let win: JWindow =
        serde_json::from_str(&win_raw?).map_err(|e| anyhow::anyhow!("j/activewindow: {e}"))?;
    let mut workspaces: Vec<Workspace> = ws
        .into_iter()
        .filter(|w| w.id > 0)
        .map(|w| Workspace {
            id: w.id,
            monitor: w.monitor,
            windows: w.windows,
            app: app_on(w.id),
        })
        .collect();
    workspaces.sort_by_key(|w| w.id);
    // Fullscreen only (2, or 3: fullscreen while also maximized): a maximized window (1)
    // leaves the bar showing, and counted as fullscreen it hid the island's live timer and
    // stopped its seconds (a report 2026-11-26: the timer froze, then jumped).
    let fullscreen = if win.fullscreen >= 2 {
        mon_ids
            .iter()
            .filter(|m| m.id == win.monitor)
            .map(|m| m.name.clone())
            .collect()
    } else {
        Vec::new()
    };
    let mut windows: Vec<Window> = clients
        .iter()
        // Special workspaces' windows too (the scratchpad: an address, no number).
        .filter(|c| c.workspace.lists_windows())
        .map(|c| {
            // Its monitor's corner in the layout.
            let (mx, my) = mon_ids
                .iter()
                .find(|m| m.id == c.monitor)
                .map_or((0.0, 0.0), |m| (m.x, m.y));
            Window {
                address: c.address.clone(),
                class: c.class.clone(),
                title: c.title.clone(),
                workspace: c.workspace.id.max(0),
                special: if c.workspace.special() {
                    c.workspace.address.clone()
                } else {
                    String::new()
                },
                focus: c.focus,
                x: c.at.0 - mx,
                y: c.at.1 - my,
                w: c.size.0,
                h: c.size.1,
                floating: c.floating,
                pinned: c.pinned,
                fullscreen: c.fullscreen,
                pid: u32::try_from(c.pid).unwrap_or(0),
                inhibiting_idle: c.inhibiting_idle,
            }
        })
        .collect();
    windows.sort_by_key(|w| (w.workspace, w.focus));
    Ok(State {
        // From the events (`Extra::decorate`).
        urgent: Vec::new(),
        workspaces,
        windows,
        active: mons.iter().map(|m| (m.name.clone(), m.active.id)).collect(),
        focused_monitor: mons
            .iter()
            .find(|m| m.focused)
            .map(|m| m.name.clone())
            .unwrap_or_default(),
        window_title: win.title,
        window_class: win.class,
        window_address: win.address,
        recent: Vec::new(),
        fullscreen,
        screencast: false,
        mirrored,
        connected,
        recording: None,
        recording_since: None,
        recording_pid: None,
        captured_at: None,
        layout: String::new(),
        submap: String::new(),
        submap_exit: Vec::new(),
        config_errors: Vec::new(),
        layers,
        origins: mon_ids
            .iter()
            .map(|m| (m.name.clone(), (m.x, m.y)))
            .collect(),
        scales: mon_ids
            .iter()
            .map(|m| (m.name.clone(), if m.scale > 0.0 { m.scale } else { 1.0 }))
            .collect(),
        special: mons
            .iter()
            .filter(|m| m.special.special())
            .map(|m| (m.name.clone(), m.special.address.clone()))
            .collect(),
        screens_off: mons
            .iter()
            .filter(|m| !m.dpms)
            .map(|m| m.name.clone())
            .collect(),
    })
}

/// This session's running wf-recorder: its process id and the file it writes (`-f`).
fn recorder_running() -> Option<(u32, String, Option<std::time::SystemTime>)> {
    // This session's recorder only (another session's is not this screen being recorded).
    let (pid, dir) = crate::session::processes("wf-recorder")
        .into_iter()
        .next()?;
    let cmd = std::fs::read(dir.join("cmdline")).unwrap_or_default();
    let args: Vec<String> = cmd
        .split(|b| *b == 0)
        .map(|a| String::from_utf8_lossy(a).into_owned())
        .collect();
    let file = args
        .iter()
        .position(|a| a == "-f" || a == "--file")
        .and_then(|i| args.get(i + 1).cloned())
        .or_else(|| {
            args.iter()
                .find_map(|a| a.strip_prefix("--file=").map(String::from))
        })
        .unwrap_or_default();
    // The process directory appears when the process starts.
    let since = std::fs::metadata(&dir).and_then(|m| m.modified()).ok();
    Some((pid, file, since))
}

/// `recorder_running` on the blocking pool: it reads every process's `comm` in /proc
/// (hundreds of files), which held one of the runtime's two workers while it ran.
async fn find_recorder() -> Option<Recorder> {
    tokio::task::spawn_blocking(recorder_running)
        .await
        .ok()
        .flatten()
}

/// How long a capture lasts before the bar says the screen is being recorded.
const CAST_AFTER: std::time::Duration = std::time::Duration::from_millis(600);
/// How long a capture must stay off before the bar stops saying so.
const CAST_OFF: std::time::Duration = std::time::Duration::from_millis(1500);

/// Events that change what the bar shows.
fn relevant(event: &str) -> bool {
    matches!(
        event,
        "workspacev2"
            | "createworkspacev2"
            | "destroyworkspacev2"
            | "moveworkspacev2"
            | "focusedmonv2"
            | "activewindowv2"
            | "openwindow"
            | "closewindow"
            | "movewindowv2"
            // A window floated, tiled or pinned: what its actions offer (Float or Tile, Pin or
            // Unpin) follows it.
            | "changefloatingmode"
            | "pin"
            | "fullscreen"
            | "monitoraddedv2"
            | "monitorremovedv2"
            // A monitor rule applied (a mirror set or ended from the config).
            | "configreloaded"
            | "renameworkspace"
            // A workspace's number changed (Hyprland 0.57's `changeworkspaceid>>OLD,NEW`, PR
            // #15571): unheard, the bar kept the old number until some other event came
            // (docs/research/ADVANCED-SHELLS-TECH-2026-12-14.md §4.1).
            | "changeworkspaceid"
            // The layer list (`State::layers`): what waits for a kestrel panel to be really
            // gone (`App::after_close`: a capture, a window focused from a panel) was read once
            // right after the close and, if that was too early, never again until some other
            // event came.
            | "openlayer"
            | "closelayer"
    )
}

/// What the event socket knows and Hyprland's state requests do not: a recorder, a capture,
/// the keyboard layout. Every state sent carries all of it. Before, each send set its own
/// subset: the quick workspace update re-sent a state kept from before any of it was set, so
/// every workspace switch blanked the layout and dropped the recording indicator for a frame,
/// and the recorder's end and the capture timer forgot the last screenshot's time.
#[derive(Default)]
pub(crate) struct Extra {
    pub(crate) casting: bool,
    pub(crate) recorder: Option<Recorder>,
    pub(crate) captured: Option<std::time::SystemTime>,
    pub(crate) layout: String,
    /// `State::urgent`, as the events said.
    pub(crate) urgent: Vec<String>,
    /// `State::submap` and `State::submap_exit`.
    pub(crate) submap: String,
    pub(crate) submap_exit: Vec<String>,
    /// `State::config_errors`.
    pub(crate) config_errors: Vec<String>,
}

impl Extra {
    fn decorate(&self, mut s: State) -> State {
        // Only windows still there (a closed one says nothing more).
        s.urgent = self
            .urgent
            .iter()
            .filter(|a| s.windows.iter().any(|w| &w.address == *a))
            .cloned()
            .collect();
        s.screencast = self.casting;
        s.recording = self.recorder.as_ref().map(|r| r.1.clone());
        s.recording_pid = self.recorder.as_ref().map(|r| r.0);
        s.recording_since = self.recorder.as_ref().and_then(|r| r.2);
        s.captured_at = self.captured;
        s.layout.clone_from(&self.layout);
        s.submap.clone_from(&self.submap);
        s.submap_exit.clone_from(&self.submap_exit);
        s.config_errors.clone_from(&self.config_errors);
        s
    }
}

/// A running recorder: its process, the file it writes, and when it started.
pub(crate) type Recorder = (u32, String, Option<std::time::SystemTime>);

/// What the tracker wants done (the driver does it; the simulation does it in its world).
#[derive(Debug, PartialEq)]
pub(crate) enum Do {
    /// Send this state now.
    Send(Box<State>),
    /// Read the state, then hand it to `Tracker::read`.
    Read,
    /// Look for a running recorder, then hand it to `Tracker::recorder_found`.
    FindRecorder,
    /// Read the binds of the mode named, then hand the keys that leave it to
    /// `Tracker::submap_exit_found`.
    FindSubmapExit(String),
    /// Read what Hyprland found wrong in its configuration, then hand it to
    /// `Tracker::config_errors_found`.
    FindConfigErrors,
    /// Set kestrel's layer rules again (`keep_layer_rules`): a reload dropped them.
    KeepLayerRules,
    /// Read the main keyboard's layout, then hand it to `Tracker::layout_found`.
    FindLayout,
}

/// The event socket's logic, with no IO and no clock of its own (sans-IO, ROADMAP-v3 phase 2):
/// event lines, state reads and time come in; states to send and things to read go out. The
/// driver (`stream`) does the reading; the simulation (`sim::hyprland`) drives it in a world.
///
/// - A burst of events (a window moved: several at once) is read once, a moment after its
///   first event (`BURST`).
/// - A workspace switch is said at once from the event itself, on the last state sent (the
///   read takes tens of milliseconds): the bar's highlight moves as the switch begins.
/// - A recorder (wf-recorder) shows the moment it starts and goes the moment its process ends.
///   Anything else that captures (a screen share) shows once it has lasted `CAST_AFTER` (a
///   screenshot never does) and goes once it has been off for `CAST_OFF` (captures flip on
///   and off as the screen changes).
/// - The keyboard layout is the main keyboard's; virtual keyboards (wtype typing an emoji)
///   come and go with a nameless keymap and are not news.
#[derive(Default)]
pub(crate) struct Tracker {
    pub(crate) extra: Extra,
    /// The last state sent (the quick workspace update starts from it).
    pub(crate) last: Option<State>,
    cast_since: Option<std::time::Instant>,
    cast_off: Option<std::time::Instant>,
    /// When the burst being gathered is read.
    dirty: Option<std::time::Instant>,
    /// A capture began while the recorder was being looked for: when, by both clocks.
    pending: Option<(std::time::Instant, std::time::SystemTime)>,
    /// That capture began while kestrel took its own window pictures.
    pending_own: bool,
}

/// How long a burst of events is gathered before one read.
pub(crate) const BURST: std::time::Duration = std::time::Duration::from_millis(8);

impl Tracker {
    pub(crate) fn new(recorder: Option<Recorder>, layout: String) -> Tracker {
        Tracker {
            extra: Extra {
                casting: recorder.is_some(),
                recorder,
                captured: None,
                layout,
                urgent: Vec::new(),
                submap: String::new(),
                submap_exit: Vec::new(),
                config_errors: Vec::new(),
            },
            ..Tracker::default()
        }
    }

    /// The recorder being watched for its end, if any.
    pub(crate) fn recorder(&self) -> Option<u32> {
        self.extra.recorder.as_ref().map(|r| r.0)
    }

    /// When the capture indicator changes by itself, if nothing else happens.
    fn cast_due(&self) -> Option<std::time::Instant> {
        if self.extra.recorder.is_some() {
            None
        } else if self.extra.casting {
            self.cast_off.map(|t| t + CAST_OFF)
        } else {
            self.cast_since.map(|t| t + CAST_AFTER)
        }
    }

    /// When `tick` has something to do (none: nothing until the next event).
    pub(crate) fn deadline(&self) -> Option<std::time::Instant> {
        match (self.dirty, self.cast_due()) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        }
    }

    /// Time has reached `now`: what is due is done.
    pub(crate) fn tick(&mut self, now: std::time::Instant) -> Vec<Do> {
        let mut read = false;
        if self.dirty.is_some_and(|d| d <= now) {
            self.dirty = None;
            read = true;
        }
        if self.cast_due().is_some_and(|d| d <= now) {
            self.extra.casting = !self.extra.casting;
            self.cast_off = None;
            if !self.extra.casting {
                self.cast_since = None;
            }
            read = true;
        }
        if read { vec![Do::Read] } else { Vec::new() }
    }

    /// A state read: sent with what only the events know.
    pub(crate) fn read(&mut self, s: State) -> Vec<Do> {
        let s = self.extra.decorate(s);
        self.last = Some(s.clone());
        vec![Do::Send(Box::new(s))]
    }

    /// The main keyboard's layout as read (None: the read failed, nothing is known anew).
    pub(crate) fn layout_found(&mut self, layout: Option<String>) -> Vec<Do> {
        match layout.filter(|l| !l.is_empty() && *l != self.extra.layout) {
            Some(l) => {
                log::debug!("keyboard layout: {l:?} (was {:?})", self.extra.layout);
                self.extra.layout = l;
                vec![Do::Read]
            }
            None => Vec::new(),
        }
    }

    /// The recorder's process ended.
    pub(crate) fn recorder_ended(&mut self) -> Vec<Do> {
        self.extra.recorder = None;
        self.extra.casting = false;
        self.cast_since = None;
        self.cast_off = None;
        vec![Do::Read]
    }

    /// One line from the event socket ("NAME>>DATA"), at `now` (`wall`: the same moment by the
    /// wall clock). `own` is true while kestrel itself captures the screen (the overview's
    /// window pictures: not a share).
    pub(crate) fn line(
        &mut self,
        line: &str,
        now: std::time::Instant,
        wall: std::time::SystemTime,
        own: bool,
    ) -> Vec<Do> {
        // A line without ">>" is a name with no data.
        let (name, data) = line.split_once(">>").unwrap_or((line, ""));
        match name {
            // "activelayout>>KEYBOARD,LAYOUT": every keyboard says it, each its own (a keyboard
            // plugged in, or the AirPods' media keys connecting, says the first layout while
            // the one typed with is on another). A new name is a reason to read the main
            // keyboard's, which is the layout (as the lock keys are read, `locks`).
            "activelayout" => {
                let (kb, layout) = data.split_once(',').unwrap_or_default();
                let layout = layout.trim();
                if kb.starts_with("hl-virtual-keyboard")
                    || layout == "error"
                    || layout.is_empty()
                    || layout == self.extra.layout
                {
                    return Vec::new();
                }
                vec![Do::FindLayout]
            }
            "screencast" => {
                let on = data.starts_with('1');
                if on && self.extra.recorder.is_none() {
                    // Maybe a recorder starting: looked for before anything else, even while
                    // kestrel's own window pictures are being taken (that only decides whether
                    // a capture with no recorder counts as a share, in `recorder_found`). A
                    // recorder started then was never seen, so its pill never showed and a
                    // second press started a second recording (a recording 2026-11-28).
                    self.pending = Some((now, wall));
                    self.pending_own = own;
                    return vec![Do::FindRecorder];
                }
                if own {
                    return Vec::new();
                }
                if self.extra.recorder.is_some() || on {
                    return Vec::new();
                }
                if self.extra.casting {
                    self.cast_off.get_or_insert(now);
                } else {
                    self.cast_since = None;
                }
                Vec::new()
            }
            // "fullscreen>>1|0": the focused screen's active window went fullscreen or came
            // back. Said at once from the event (the read after it took tens of milliseconds:
            // the pop-up stayed in its fullscreen card over the bar that had come back, a
            // recording 2026-12-05), then read whole as any change.
            "fullscreen" => {
                self.dirty.get_or_insert(now + BURST);
                let Some(st) = self.last.as_mut() else {
                    return Vec::new();
                };
                // Only an end is said early: "1" is said for a maximize too, which is not a
                // fullscreen (`State::fullscreen`); the read tells those apart.
                let mon = st.focused_monitor.clone();
                if data.trim() != "0" || !st.fullscreen.contains(&mon) {
                    return Vec::new();
                }
                st.fullscreen.retain(|m| *m != mon);
                vec![Do::Send(Box::new(st.clone()))]
            }
            // "submap>>NAME": the key-binding mode entered ("" or "default": back to the
            // normal one). Said at once; the keys that leave it are read after.
            "submap" => {
                let name = match data.trim() {
                    "default" => "",
                    n => n,
                };
                if name == self.extra.submap {
                    return Vec::new();
                }
                self.extra.submap = name.to_string();
                self.extra.submap_exit.clear();
                let mut out = match self.last.as_mut() {
                    Some(st) => {
                        st.submap = name.to_string();
                        st.submap_exit.clear();
                        vec![Do::Send(Box::new(st.clone()))]
                    }
                    None => vec![Do::Read],
                };
                if !name.is_empty() {
                    out.push(Do::FindSubmapExit(name.to_string()));
                }
                out
            }
            // "urgent>>ADDRESS" (no "0x"): marked until the window is focused or closed.
            "urgent" => {
                let address = format!("0x{}", data.trim());
                if self.extra.urgent.contains(&address) {
                    return Vec::new();
                }
                self.extra.urgent.push(address.clone());
                match self.last.as_mut() {
                    Some(st) if st.windows.iter().any(|w| w.address == address) => {
                        st.urgent.push(address);
                        vec![Do::Send(Box::new(st.clone()))]
                    }
                    _ => {
                        self.dirty.get_or_insert(now + BURST);
                        Vec::new()
                    }
                }
            }
            _ => {
                let mut out = Vec::new();
                // Focused: it has the attention it asked for.
                if name == "activewindowv2" {
                    let address = format!("0x{}", data.trim());
                    self.extra.urgent.retain(|a| *a != address);
                    if let Some(st) = self.last.as_mut() {
                        st.urgent.retain(|a| *a != address);
                    }
                }
                // The focus and the workspace are put in the last state as they come (`quick`);
                // a switch is said at once, carrying the focus that came with it. Hyprland says
                // the window focused just before the workspace (0.1 ms apart, 7 ms for a window
                // focused on another workspace): said only from the read, the focus reached the
                // bar a frame after the workspace (the island's Back went, then the middle
                // moved, at every switch).
                if let Some(st) = self.last.as_mut()
                    && quick(st, name, data)
                    && name == "workspacev2"
                {
                    out.push(Do::Send(Box::new(st.clone())));
                }
                // A new title says all there is to it ("ADDRESS,TITLE"): put in the last state,
                // not read whole (terminals and browsers retitle at every command and tab:
                // five requests and their JSON each time). A window not known yet is read.
                if name == "windowtitlev2" {
                    if let Some(st) = self.last.as_mut()
                        && retitled(st, data)
                    {
                        out.push(Do::Send(Box::new(st.clone())));
                    } else {
                        self.dirty.get_or_insert(now + BURST);
                    }
                }
                if relevant(name) {
                    self.dirty.get_or_insert(now + BURST);
                }
                // The configuration loaded again: what it found wrong is read again, and the
                // rules it dropped set again.
                if name == "configreloaded" {
                    out.push(Do::FindConfigErrors);
                    out.push(Do::KeepLayerRules);
                }
                out
            }
        }
    }

    /// What Hyprland found wrong in its configuration (after `Do::FindConfigErrors`; its
    /// empty lines dropped): sent with the state when it changed.
    pub(crate) fn config_errors_found(&mut self, errors: Vec<String>) -> Vec<Do> {
        let errors: Vec<String> = errors
            .into_iter()
            .map(|e| e.trim().to_string())
            .filter(|e| !e.is_empty())
            .collect();
        if errors == self.extra.config_errors {
            return Vec::new();
        }
        self.extra.config_errors.clone_from(&errors);
        match self.last.as_mut() {
            Some(st) => {
                st.config_errors = errors;
                vec![Do::Send(Box::new(st.clone()))]
            }
            None => Vec::new(),
        }
    }

    /// The keys that leave mode `name` (after `Do::FindSubmapExit`), if it is still the one in
    /// force: sent with the state.
    pub(crate) fn submap_exit_found(&mut self, name: &str, keys: Vec<String>) -> Vec<Do> {
        if self.extra.submap != name || keys.is_empty() {
            return Vec::new();
        }
        self.extra.submap_exit.clone_from(&keys);
        match self.last.as_mut() {
            Some(st) => {
                st.submap_exit = keys;
                vec![Do::Send(Box::new(st.clone()))]
            }
            None => Vec::new(),
        }
    }

    /// What looking for a recorder found (after `Do::FindRecorder`): a recorder shows at once;
    /// otherwise the capture is timed as a share.
    pub(crate) fn recorder_found(&mut self, r: Option<Recorder>) -> Vec<Do> {
        let Some((now, wall)) = self.pending.take() else {
            return Vec::new();
        };
        if let Some(r) = r {
            self.pending_own = false;
            self.extra.recorder = Some(r);
            self.extra.casting = true;
            self.cast_since = None;
            self.cast_off = None;
            return vec![Do::Read];
        }
        // No recorder, and the capture was kestrel's own pictures: not a share.
        if std::mem::take(&mut self.pending_own) {
            return Vec::new();
        }
        self.cast_since.get_or_insert(now);
        self.cast_off = None;
        if self.extra.casting {
            Vec::new()
        } else {
            self.extra.captured = Some(wall);
            vec![Do::Read]
        }
    }
}

/// `windowtitlev2`'s "ADDRESS,TITLE" (the address without its "0x") put in `last`; false when
/// the window is not in it.
fn retitled(last: &mut State, data: &str) -> bool {
    let Some((addr, title)) = data.split_once(',') else {
        return false;
    };
    let addr = format!("0x{addr}");
    let Some(w) = last.windows.iter_mut().find(|w| w.address == addr) else {
        return false;
    };
    w.title = title.to_string();
    if last.window_address == addr {
        last.window_title = title.to_string();
    }
    true
}

/// An event that says all there is to it put in `last`: a workspace switch (`switched`) or the
/// focus (`focused`). False when it is neither, or `last` cannot take it.
fn quick(last: &mut State, name: &str, data: &str) -> bool {
    match name {
        "workspacev2" => switched(last, data),
        "activewindowv2" => focused(last, data),
        _ => false,
    }
}

/// `activewindowv2>>ADDRESS` (without its "0x"; empty: no window has the focus) put in `last`
/// as a read would say it: the focused window, its class and title, the focus history (the
/// window first, as Hyprland's `focusHistoryID`) and its workspace's app. False when the window
/// is not in it (one just opened: the read says).
fn focused(last: &mut State, data: &str) -> bool {
    let data = data.trim();
    if data.is_empty() {
        last.window_address.clear();
        last.window_class.clear();
        last.window_title.clear();
        return true;
    }
    let address = format!("0x{data}");
    let Some(w) = last.windows.iter().find(|w| w.address == address) else {
        return false;
    };
    let (class, title, ws, was) = (w.class.clone(), w.title.clone(), w.workspace, w.focus);
    for w in &mut last.windows {
        if w.address == address {
            w.focus = 0;
        } else if w.focus < was {
            w.focus += 1;
        }
    }
    last.windows.sort_by_key(|w| (w.workspace, w.focus));
    if !class.is_empty()
        && let Some(on) = last.workspaces.iter_mut().find(|o| o.id == ws)
    {
        on.app.clone_from(&class);
    }
    last.window_address = address;
    last.window_class = class;
    last.window_title = title;
    true
}

/// A workspace switch ("workspacev2>>ID,NAME") applied to the last state sent: the monitor
/// that holds workspace ID shows it and has the focus (a workspace not known yet is new, made
/// on the focused monitor, as Hyprland makes it). It was always put on the focused monitor, so
/// switching to a workspace on the other screen showed it on both bars until the read (found by
/// the simulation, `sim::hyprland`). False when the event says no workspace.
///
/// Hyprland 0.57 writes the workspace's address there, not a number (`addressableName`,
/// src/output/Monitor.cpp and src/state/workspace/PlacementController.cpp at v0.57.2): a
/// numbered one's is its number, a named one's its name, a special one's "special:NAME". Only
/// a number above 0 is a numbered workspace; a named one called "-5" is not (the read that
/// follows says where it is).
fn switched(last: &mut State, data: &str) -> bool {
    let Some(id) = data
        .split(',')
        .next()
        .and_then(|i| i.parse::<i32>().ok())
        .filter(|id| *id > 0)
    else {
        return false;
    };
    let mon = last
        .workspaces
        .iter()
        .find(|w| w.id == id)
        .map_or_else(|| last.focused_monitor.clone(), |w| w.monitor.clone());
    if let Some(a) = last.active.iter_mut().find(|(m, _)| *m == mon) {
        a.1 = id;
    }
    last.focused_monitor = mon;
    true
}

/// A state read under way (`read_state`), awaited beside the event socket.
type Reading = std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<State>> + Send>>;

/// A read of the state in flight, and what came meanwhile: the event socket keeps being read
/// while the state is (five requests and every window's JSON, tens of milliseconds), so a held
/// workspace key's switches each reach the bar as they happen instead of in clumps after each
/// read (a fast switch stuttered, audit 2026-12-03).
#[derive(Default)]
struct Reads {
    now: Option<Reading>,
    /// Asked for again while one was under way: read once more after it.
    again: bool,
    /// The switches and focus changes (`quick` events, as name and data) since the read under
    /// way began: put back on its state, which may predate them.
    quick: Vec<(String, String)>,
    /// Reads failed in a row: the next is tried after 1 s, doubling to 30 s.
    failures: u32,
}

impl Reads {
    fn start(&mut self) {
        if self.now.is_some() {
            self.again = true;
        } else {
            self.now = Some(Box::pin(read_state()));
            self.quick.clear();
        }
    }
}

/// Does what the tracker asks, until there is nothing left to do now: starts a read of the
/// state (finished beside the event socket: `Reads`), looks for a recorder (/proc), sends
/// states.
async fn perform(
    t: &mut Tracker,
    mut todo: Vec<Do>,
    out: &mut futures::channel::mpsc::Sender<State>,
    reads: &mut Reads,
) {
    while !todo.is_empty() {
        let mut next = Vec::new();
        for d in todo {
            match d {
                Do::Send(s) => {
                    let _ = out.send(*s).await;
                }
                Do::Read => reads.start(),
                Do::FindRecorder => next.extend(t.recorder_found(find_recorder().await)),
                Do::FindSubmapExit(name) => {
                    let keys = binds::submap_exit(&name).await;
                    next.extend(t.submap_exit_found(&name, keys));
                }
                Do::FindConfigErrors => {
                    let errors = config_errors().await;
                    next.extend(t.config_errors_found(errors));
                }
                Do::KeepLayerRules => keep_layer_rules().await,
                Do::FindLayout => next.extend(t.layout_found(main_layout().await)),
            }
        }
        todo = next;
    }
}

/// One line from the event socket handed to the tracker; a switch or a focus change kept to be
/// put back on the read under way (`Reads::quick`).
/// Hyprland's events as they come, for the other parts that follow them (`events`): the one
/// reader of its event socket is this service's; the screens' follower opened a second and
/// parsed the lines again (STRUCTURE-AUDIT 2026-12-17 B3).
static EVENTS: std::sync::LazyLock<tokio::sync::broadcast::Sender<std::sync::Arc<str>>> =
    std::sync::LazyLock::new(|| tokio::sync::broadcast::channel(256).0);

/// Hyprland's event lines from now on ("monitoraddedv2>>1,DP-1,…"), as this service reads them.
/// A receiver too slow for a burst misses its oldest lines (`RecvError::Lagged`), never the
/// service's.
pub fn events() -> tokio::sync::broadcast::Receiver<std::sync::Arc<str>> {
    EVENTS.subscribe()
}

fn heard(t: &mut Tracker, reads: &mut Reads, l: &str) -> Vec<Do> {
    if EVENTS.receiver_count() > 0 {
        let _ = EVENTS.send(l.into());
    }
    if reads.now.is_some()
        && let Some((name, data)) = l.split_once(">>")
        && matches!(name, "workspacev2" | "activewindowv2")
    {
        reads.quick.push((name.to_string(), data.to_string()));
    }
    t.line(
        l,
        std::time::Instant::now(),
        std::time::SystemTime::now(),
        crate::previews::own_capture(),
    )
}

/// What a burst of lines asks, with only its last state to send: each is the whole state, the
/// last the newest.
fn newest_send(todo: Vec<Do>) -> Vec<Do> {
    let last = todo.iter().rposition(|d| matches!(d, Do::Send(_)));
    todo.into_iter()
        .enumerate()
        .filter(|(i, d)| !matches!(d, Do::Send(_)) || Some(*i) == last)
        .map(|(_, d)| d)
        .collect()
}

/// A finished read handed to the tracker, with the switches that came while it was read put
/// back on it; another read started if one was asked for meanwhile.
fn read_done(t: &mut Tracker, reads: &mut Reads, r: anyhow::Result<State>) -> Vec<Do> {
    reads.now = None;
    let mut todo = match r {
        Ok(mut s) => {
            for (name, data) in reads.quick.drain(..) {
                quick(&mut s, &name, &data);
            }
            t.read(s)
        }
        Err(e) => {
            // Tried again, later each time: dropped, the bar kept a wrong state until some
            // other event came, minutes on an idle desktop (QA 2026-12-05).
            reads.failures += 1;
            let wait = std::time::Duration::from_secs(1 << reads.failures.min(5).saturating_sub(1))
                .min(std::time::Duration::from_secs(30));
            log::error!("hyprland state: {e}; read again in {} s", wait.as_secs());
            reads.now = Some(Box::pin(async move {
                tokio::time::sleep(wait).await;
                read_state().await
            }));
            return Vec::new();
        }
    };
    reads.failures = 0;
    if std::mem::take(&mut reads.again) {
        todo.push(Do::Read);
    }
    todo
}

/// The service's state stream: a snapshot on start and after every change (`Tracker` decides;
/// this reads the socket, the state and the time).
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(16, async |mut out| {
        // Between tries to reach the event socket: 1 s, doubling to 30 s while it cannot be
        // reached (before, every second, with a warning each time), back to 1 s once it was.
        let mut wait = std::time::Duration::from_secs(1);
        loop {
            let Some(dir) = socket_dir() else {
                log::warn!("HYPRLAND_INSTANCE_SIGNATURE not set; workspaces disabled");
                std::future::pending::<()>().await;
                return;
            };
            match UnixStream::connect(dir.join(".socket2.sock")).await {
                Ok(stream) => {
                    wait = std::time::Duration::from_secs(1);
                    // The main keyboard's layout now, then each `activelayout`.
                    let layout = main_layout().await.unwrap_or_default();
                    let mut t = Tracker::new(find_recorder().await, layout);
                    let mut reads = Reads::default();
                    perform(&mut t, vec![Do::Read], &mut out, &mut reads).await;
                    // What the configuration has wrong now, and kestrel's layer rules; both
                    // again after every reload.
                    perform(
                        &mut t,
                        vec![Do::FindConfigErrors, Do::KeepLayerRules],
                        &mut out,
                        &mut reads,
                    )
                    .await;
                    // A mode already in force (the shell restarted inside one): said from the
                    // start, as its event would have.
                    if let Some(m) = current_submap().await {
                        let now = (std::time::Instant::now(), std::time::SystemTime::now());
                        let todo = t.line(&format!("submap>>{m}"), now.0, now.1, false);
                        perform(&mut t, todo, &mut out, &mut reads).await;
                    }
                    let mut lines = BufReader::new(stream).lines();
                    // The recorder's end, as the kernel reports it (its pidfd turns readable).
                    let mut exit_watch: Option<(u32, Exit)> = None;
                    loop {
                        match t.recorder() {
                            Some(pid) if exit_watch.as_ref().map(|w| w.0) != Some(pid) => {
                                exit_watch =
                                    Some((pid, Box::pin(process_exit_logged(pid, "the recorder"))));
                            }
                            None => exit_watch = None,
                            _ => {}
                        }
                        let deadline = t.deadline();
                        let todo = tokio::select! {
                            l = lines.next_line() => match l {
                                Ok(Some(l)) => {
                                    // Every line already here is heard before anything is
                                    // sent, and one state goes for them all: sent apart, the
                                    // events of one switch each became a frame of their own.
                                    let mut todo = heard(&mut t, &mut reads, &l);
                                    let mut ended = false;
                                    loop {
                                        match lines.next_line().now_or_never() {
                                            Some(Ok(Some(l))) => {
                                                todo.extend(heard(&mut t, &mut reads, &l));
                                            }
                                            Some(_) => {
                                                ended = true;
                                                break;
                                            }
                                            None => break,
                                        }
                                    }
                                    if ended {
                                        break;
                                    }
                                    newest_send(todo)
                                }
                                _ => break,
                            },
                            r = async {
                                match reads.now.as_mut() {
                                    Some(f) => f.await,
                                    None => std::future::pending().await,
                                }
                            } => read_done(&mut t, &mut reads, r),
                            () = async {
                                match deadline {
                                    Some(d) => tokio::time::sleep_until(d.into()).await,
                                    None => std::future::pending().await,
                                }
                            } => t.tick(std::time::Instant::now()),
                            // The recorder ended.
                            () = async {
                                match exit_watch.as_mut() {
                                    Some((_, f)) => f.await,
                                    None => std::future::pending().await,
                                }
                            } => {
                                exit_watch = None;
                                t.recorder_ended()
                            }
                        };
                        perform(&mut t, todo, &mut out, &mut reads).await;
                    }
                }
                Err(e) => {
                    if wait == std::time::Duration::from_secs(1) {
                        log::warn!("hyprland events: {e}; trying again");
                    }
                    tokio::time::sleep(wait).await;
                    wait = (wait * 2).min(std::time::Duration::from_secs(30));
                    continue;
                }
            }
            tokio::time::sleep(wait).await;
        }
    })
}

#[cfg(test)]
mod quick_tests {
    use super::*;

    #[test]
    fn a_new_title_is_put_in_without_a_read() {
        let mut st = State {
            windows: vec![Window {
                address: "0xabc".into(),
                title: "old".into(),
                ..Window::default()
            }],
            window_address: "0xabc".into(),
            window_title: "old".into(),
            ..State::default()
        };
        assert!(retitled(&mut st, "abc,new, with a comma"));
        assert_eq!(st.windows[0].title, "new, with a comma");
        assert_eq!(st.window_title, "new, with a comma");
        assert!(
            !retitled(&mut st, "def,other"),
            "an unknown window is read instead"
        );
    }

    #[test]
    fn a_key_binding_mode_is_said_at_once_and_its_way_out_after() {
        let now = std::time::Instant::now();
        let wall = std::time::SystemTime::now();
        let mut t = Tracker::new(None, String::new());
        t.last = Some(State::default());
        let out = t.line("submap>>virtual-machine", now, wall, false);
        assert!(matches!(&out[..], [Do::Send(s), Do::FindSubmapExit(n)]
            if s.submap == "virtual-machine" && n == "virtual-machine"));
        let keys = vec!["Super".to_string(), "Alt".into(), "F1".into()];
        let out = t.submap_exit_found("virtual-machine", keys.clone());
        assert!(matches!(&out[..], [Do::Send(s)] if s.submap_exit == keys));
        // Late: the mode was left before its keys were read.
        let out = t.line("submap>>", now, wall, false);
        assert!(
            matches!(&out[..], [Do::Send(s)] if s.submap.is_empty() && s.submap_exit.is_empty())
        );
        assert!(t.submap_exit_found("virtual-machine", keys).is_empty());
        assert!(
            t.line("submap>>default", now, wall, false).is_empty(),
            "already normal"
        );
    }

    #[test]
    fn config_errors_are_read_after_a_reload_and_blank_lines_dropped() {
        let now = std::time::Instant::now();
        let wall = std::time::SystemTime::now();
        let mut t = Tracker::new(None, String::new());
        t.last = Some(State::default());
        let reloaded = t.line("configreloaded>>", now, wall, false);
        assert!(reloaded.contains(&Do::FindConfigErrors));
        assert!(
            reloaded.contains(&Do::KeepLayerRules),
            "the reload dropped kestrel's layer rules"
        );
        assert!(
            t.config_errors_found(vec![String::new()]).is_empty(),
            "[\"\"] is none"
        );
        let e = "Config error in file /h/.config/hypr/hyprland.lua at line 3: oops".to_string();
        let out = t.config_errors_found(vec![e.clone()]);
        assert!(matches!(&out[..], [Do::Send(s)] if s.config_errors == [e.clone()]));
        assert!(
            t.config_errors_found(vec![e]).is_empty(),
            "unchanged: nothing sent"
        );
    }

    #[test]
    fn a_quick_workspace_switch_keeps_what_only_the_events_know() {
        let ex = Extra {
            casting: true,
            recorder: Some((42, "/tmp/r.mp4".into(), None)),
            captured: Some(std::time::UNIX_EPOCH),
            layout: "English (US)".into(),
            urgent: Vec::new(),
            ..Extra::default()
        };
        let read = State {
            active: vec![("eDP-1".into(), 1)],
            focused_monitor: "eDP-1".into(),
            ..State::default()
        };
        let mut last = ex.decorate(read);
        assert!(switched(&mut last, "3,3"));
        assert_eq!(last.active_on("eDP-1"), Some(3));
        // Before, this state was the bare read: no layout, no recording, no capture.
        assert_eq!(last.layout, "English (US)");
        assert!(last.screencast);
        assert_eq!(last.recording.as_deref(), Some("/tmp/r.mp4"));
        assert_eq!(last.recording_pid, Some(42));
        assert_eq!(last.captured_at, Some(std::time::UNIX_EPOCH));
        assert!(!switched(&mut last, "special:x"));
        // Hyprland 0.57: a named workspace's address, even one that reads as a number.
        assert!(!switched(&mut last, "-5,-5"));
        assert!(!switched(&mut last, "music,music"));
    }

    #[test]
    fn a_window_asking_for_attention_marks_its_workspace_until_focused() {
        let mut t = Tracker::default();
        let win = |address: &str, workspace| Window {
            address: address.into(),
            workspace,
            ..Window::default()
        };
        t.last = Some(State {
            windows: vec![win("0xa1", 2), win("0xb2", 3)],
            ..State::default()
        });
        let now = std::time::Instant::now();
        let wall = std::time::SystemTime::now();
        let out = t.line("urgent>>a1", now, wall, false);
        assert!(matches!(out.as_slice(), [Do::Send(s)] if s.urgent_on(2) && !s.urgent_on(3)));
        // Focused: no longer marked, nor after the next read.
        t.line("activewindowv2>>a1", now, wall, false);
        let last = t.last.clone().unwrap();
        assert!(!last.urgent_on(2));
        assert!(!t.extra.decorate(last).urgent_on(2));
        // A window gone says nothing more.
        t.line("urgent>>b2", now, wall, false);
        let read = State {
            windows: vec![win("0xa1", 2)],
            ..State::default()
        };
        assert!(t.extra.decorate(read).urgent.is_empty());
    }
}

#[cfg(test)]
mod tolerant_tests {
    #[test]
    fn a_monitor_without_its_workspace_does_not_spoil_the_state() {
        let m: Vec<super::JMonitor> =
            serde_json::from_str(r#"[{"name":"eDP-1","focused":false,"activeWorkspace":{}}]"#)
                .unwrap();
        assert_eq!(m[0].active.id, 0);
        assert!(!m[0].special.special());
    }

    /// Hyprland 0.57's workspaces as its clients list writes them: a numbered one, a named one
    /// (no id), the scratchpad (no id, type "special") and a normal one named like it.
    #[test]
    fn hyprland_057_workspaces_are_read_by_kind_not_by_name() {
        let w: Vec<super::JRef> = serde_json::from_str(
            r#"[{"address":"4","id":4,"type":"normal","name":"4"},
                {"address":"music","type":"normal","name":"music"},
                {"address":"special:special","type":"special","name":"special:special"},
                {"address":"specials","type":"normal","name":"specials"}]"#,
        )
        .unwrap();
        let listed: Vec<bool> = w.iter().map(super::JRef::lists_windows).collect();
        assert_eq!(listed, [true, false, true, false]);
        assert_eq!((w[0].id, w[1].id, w[2].id), (4, 0, 0));
        assert_eq!(w[2].address, "special:special");
    }
}

/// The pointing devices people use (mice, touchpads), by Hyprland's device names: a
/// keyboard's media keys, virtual pointers (keyd) and the PS/2 stand-in are left out.
pub async fn pointer_devices() -> Vec<String> {
    let Ok(text) = request("j/devices").await else {
        return Vec::new();
    };
    let v: serde_json::Value = serde_json::from_str(&text).unwrap_or_default();
    let names: Vec<String> = v["mice"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| m["name"].as_str().map(str::to_string))
        .collect();
    pointers_of(&names)
}

/// The devices worth a speed of their own among Hyprland's pointer names.
pub fn pointers_of(names: &[String]) -> Vec<String> {
    names
        .iter()
        .filter(|n| {
            !n.contains("consumer-control")
                && !n.contains("system-control")
                && !n.contains("virtual")
                && !n.contains("keyboard")
                && !n.contains("unknown")
                && !n.starts_with("ps/2")
                // A touchpad's own "-mouse" twin is the same hardware.
                && !n.strip_suffix("-mouse").is_some_and(|base| {
                    names.iter().any(|o| o == &format!("{base}-touchpad"))
                })
        })
        .cloned()
        .collect()
}

#[cfg(test)]
mod pointer_tests {
    #[test]
    fn real_devices_only() {
        let names: Vec<String> = [
            "usb-keyboard-consumer-control-1",
            "usb-optical-mouse",
            "elan0000:00-04f3:0000-mouse",
            "elan0000:00-04f3:0000-touchpad",
            "ps/2-generic-mouse",
            "remapper-virtual-pointer",
        ]
        .map(String::from)
        .to_vec();
        assert_eq!(
            super::pointers_of(&names),
            ["usb-optical-mouse", "elan0000:00-04f3:0000-touchpad"]
        );
    }
}

/// The main keyboard's layout now ("English (US)").
async fn main_layout() -> Option<String> {
    let text = request("j/devices").await.ok()?;
    let v: serde_json::Value = serde_json::from_str(&text).ok()?;
    let kbs = v["keyboards"].as_array()?;
    kbs.iter()
        .find(|k| k["main"].as_bool() == Some(true))
        .or(kbs.first())
        .and_then(|k| k["active_keymap"].as_str())
        .map(str::to_string)
}

/// A recorder's end, awaited.
type Exit = std::pin::Pin<Box<dyn std::future::Future<Output = ()> + Send>>;

/// Resolves when process `pid` ends: its pidfd turns readable then, no polling. Already gone:
/// at once. An error when its pidfd can't be had or watched (pidfd is in every kernel since
/// 5.3): before, a once-a-second look at /proc took over without a word.
pub(crate) async fn process_exit(pid: u32) -> std::io::Result<()> {
    use std::os::fd::FromRawFd;
    // Safety: pidfd_open takes a pid and flags and returns a new fd or -1.
    let fd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid as libc::pid_t, 0) };
    if fd < 0 {
        let e = std::io::Error::last_os_error();
        return if e.raw_os_error() == Some(libc::ESRCH) {
            Ok(())
        } else {
            Err(e)
        };
    }
    // Safety: a fresh fd that nothing else owns.
    let fd = unsafe { std::os::fd::OwnedFd::from_raw_fd(fd as i32) };
    // Safety: the fd is owned here and stays open as long as the AsyncFd holds it.
    let a = unsafe {
        tokio::io::unix::AsyncFd::register_with_interest(fd, tokio::io::Interest::READABLE)
    }?;
    a.readable().await.map(drop)
}

/// `process_exit`, for a watcher with nothing else to do on an error: said in the log, and
/// the end is then not seen (never made up).
pub(crate) async fn process_exit_logged(pid: u32, what: &str) {
    if let Err(e) = process_exit(pid).await {
        log::error!("{what} {pid}: its end can't be watched: {e}");
        std::future::pending::<()>().await;
    }
}

#[cfg(test)]
mod exit_tests {
    #[tokio::test]
    async fn process_exit_resolves_when_it_ends() {
        let mut c = std::process::Command::new("sleep")
            .arg("0.3")
            .spawn()
            .unwrap();
        let t = std::time::Instant::now();
        let pid = c.id();
        let waiter = tokio::spawn(super::process_exit(pid));
        // Reap it once it ends (the pidfd turns readable at exit, before the reap).
        let _ = tokio::task::spawn_blocking(move || c.wait()).await;
        waiter.await.unwrap().unwrap();
        let d = t.elapsed();
        assert!(
            d >= std::time::Duration::from_millis(250) && d < std::time::Duration::from_secs(2)
        );
        // Already gone: at once.
        let t = std::time::Instant::now();
        super::process_exit(pid).await.unwrap();
        assert!(t.elapsed() < std::time::Duration::from_millis(1100));
    }
}

#[cfg(test)]
mod events {
    #[test]
    fn hyprland_057_renumbering_is_heard() {
        assert!(super::relevant("changeworkspaceid"));
        assert!(super::relevant("renameworkspace"));
        assert!(!super::relevant("activelayout"));
    }
}
