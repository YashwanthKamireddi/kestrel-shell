//! A command line, read once into what it asks (`parse`).

use super::Effect;
pub use super::names::Route;
use super::names::{PanelKind, Scope, SettingsPage, Sound};
use crate::clocks;

/// One line, read.
#[derive(Clone, Debug, PartialEq)]
pub enum Request {
    /// Done by the shell: the socket answers `ok` once the shell has it.
    Do(Command),
    /// Answered by the shell when it has the answer (the socket numbers it: `ipc::answer`).
    Ask(Question),
    /// `health`: answered on the socket, from the services' own registry.
    Health,
    /// `agent event <json>`: handed to the agents service on the socket.
    AgentEvent(String),
    /// `agent answer`: the approval card in the prompt process given the keyboard, or no
    /// longer. Passed on to the prompt's own socket, never to the app: an approval never waits
    /// on the shell.
    AgentAnswer,
    /// `agent status <json>`: a session's statusline (context, plan limits), handed to the
    /// agents service on the socket.
    AgentStatus(String),
    /// `subscribe <topic…> [--json] [--agent]`: the connection stays open; each topic's rows
    /// first, then a line for every change (`api::event`). `--agent` (`kestrel mcp`'s): every
    /// topic pauses while agents are refused, not only the private ones.
    Subscribe {
        topics: Vec<super::Query>,
        json: bool,
        agent: bool,
    },
}

/// What the shell does for a command.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// `toggle <panel>`: where the name leads (`panels::registry::named`), opened, or closed
    /// when it shows there already.
    Toggle(Route),
    /// `toggle settings`: Settings opened, or closed when it is the window in front.
    ToggleSettings,
    /// `settings [page]`, `open settings`: Settings opened (on a page).
    Settings(Option<SettingsPage>),
    /// `close settings`.
    CloseSettings,
    /// `close`: the open panel.
    Close,
    /// `open command[/<scope>] [--selection]`: the Command surface opened (in a scope; with the
    /// text selected in the app in front as its query, and what fits it first).
    Find {
        selection: bool,
        scope: Option<Scope>,
    },
    /// `keyboard bar` (`focus bar` before): the bar's buttons from the keyboard. (`focus 50m`
    /// and `focus stop`, a focus session, are `Clock`.)
    FocusBar,
    /// `open desk[/<page>]`: a panel opened (on its page), never closed.
    Open(Route),
    /// `keys`: the shortcuts pressed shown on screen, or no longer.
    Keys,
    /// `game-mode`.
    GameMode,
    /// `wifi|bluetooth|airplane|dnd|night-light|caffeine|warp|tailscale on|off|toggle` (`dnd`
    /// and `caffeine` also for a length: `dnd 1h`): what the Desk's tiles and Command's switches
    /// change, now also from a key, a script, Lua or an agent (STRUCTURE-AUDIT 2026-12-17 #4:
    /// they had no verb, so nothing outside the shell's own buttons could reach them).
    Turn(SystemSwitch, Turn),
    /// `power-mode power-saver|balanced|performance`.
    PowerMode(PowerMode),
    /// `session sleep|log-out|restart|shut-down` (`lock` is its own verb): as the power menu
    /// does them.
    Session(SessionAct),
    /// `screenshot <area> [copy]`.
    Screenshot { area: Area, copy: bool },
    /// `record <area> [sound|mic|both]`; again to stop.
    Record { area: Area, sound: Sound },
    /// `pick colour|text|qr`.
    Pick(Pick),
    /// `osd caps|num`.
    Osd(LockKey),
    /// `volume …`.
    Volume(Volume),
    /// `mic mute`.
    MicMute,
    /// `dictation start|stop|cancel`: voxtype's recording, through kestrel so a key pressed
    /// while voxtype is not running says so.
    Dictation(Dictation),
    /// `brightness <step>`: percent up (positive) or down.
    Brightness(f32),
    /// `media <action>`: on the player the island shows.
    Media(Media),
    /// `open-default <kind> [path]`: the default app for a kind of thing, opening `path`.
    OpenDefault { kind: String, path: String },
    /// `timer …`, `stopwatch …`, `alarm …`.
    Clock(clocks::Ask),
    /// `agent next`: the coding agent that has waited longest for the user, shown; again,
    /// while still there, back to the window before.
    AgentNext,
    /// `back`: to the window the last jump kestrel made left (`app::back`).
    Back,
    /// `attention`: what the island's level-3 slot holds, acted on as a press on it acts
    /// (`App::attend`): what needs you (`App::attention`; an agent starts a triage run, and
    /// in one the next agent comes up), else the way back after a jump.
    Attention,
    /// `app <desktop-id>`: the app's most recently used window, or the app started.
    App(String),
    /// `notification act|dismiss|restore`: on the newest banner, or the newest notification
    /// when no banner shows.
    Notification(Notify),
    /// `paste …`: a history entry pasted transformed, or the paste stack.
    Paste(Paste),
    /// `switch next|previous|done`: the window switcher held from a key (Alt+Tab).
    Switch(WindowSwitch),
    /// `preview <what> [arg]`: a made-up pop-up or prompt, for the rig.
    #[cfg(feature = "devtools")]
    Preview(String, Option<String>),
    /// `memdump`: the allocation trace, to the log.
    #[cfg(feature = "memtrace")]
    Memdump,
}

/// A system switch a verb names (`Command::Turn`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SystemSwitch {
    Wifi,
    Bluetooth,
    Airplane,
    Dnd,
    NightLight,
    Caffeine,
    Warp,
    Tailscale,
    /// Present: the screens show one picture, Do not disturb on, night light off.
    Present,
}

impl SystemSwitch {
    pub const ALL: [SystemSwitch; 9] = [
        SystemSwitch::Wifi,
        SystemSwitch::Bluetooth,
        SystemSwitch::Airplane,
        SystemSwitch::Dnd,
        SystemSwitch::NightLight,
        SystemSwitch::Caffeine,
        SystemSwitch::Warp,
        SystemSwitch::Tailscale,
        SystemSwitch::Present,
    ];

    /// Its verb.
    pub const fn word(self) -> &'static str {
        match self {
            SystemSwitch::Wifi => "wifi",
            SystemSwitch::Bluetooth => "bluetooth",
            SystemSwitch::Airplane => "airplane",
            SystemSwitch::Dnd => "dnd",
            SystemSwitch::NightLight => "night-light",
            SystemSwitch::Caffeine => "caffeine",
            SystemSwitch::Warp => "warp",
            SystemSwitch::Tailscale => "tailscale",
            SystemSwitch::Present => "present",
        }
    }

    /// Whether it takes a length (`dnd 1h`, `caffeine 30m`).
    pub const fn lasts(self) -> bool {
        matches!(self, SystemSwitch::Dnd | SystemSwitch::Caffeine)
    }
}

/// How a switch is turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turn {
    On,
    Off,
    /// The other way from how it is.
    Flip,
    /// On for this many milliseconds (`SystemSwitch::lasts`).
    For(u64),
}

/// A power mode (power-profiles-daemon's three).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PowerMode {
    Saver,
    Balanced,
    Performance,
}

/// What `session` does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SessionAct {
    Sleep,
    LogOut,
    Restart,
    ShutDown,
}

/// A question the shell answers later, on the asker's own connection.
#[derive(Clone, Debug, PartialEq)]
pub enum Question {
    /// `share-pick <json>`: the screen-share portal's picker.
    SharePick(String),
    /// `dmenu <json>`: a script's lines in the launcher.
    Dmenu(String),
    /// `wallpaper …`.
    Wallpaper(Wallpaper),
    /// `q <what> [n] [--json] [--head]`: a read for scripts and agents (`app::query`).
    Query(super::query::Ask),
    /// `mcp <tool> <json>`: an agent's tool call from `kestrel mcp`.
    Mcp(String),
}

/// `wallpaper …`: the live wallpaper.
#[derive(Clone, Debug, PartialEq)]
pub enum Wallpaper {
    Live(Live),
    /// `status` (also the bare `wallpaper`).
    Status,
    /// `position`: where the clip is (the lock screen's question).
    Position,
    /// `frame`: each screen's picture of this moment (the lock screen's question).
    Frame,
    /// `from <position>`: the clip handed back by the lock screen.
    From(String),
}

/// The live wallpaper played or held: `kestrel wallpaper play|pause|toggle`, Lua's
/// `kestrel.wallpaper`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Live {
    Play,
    Pause,
    Toggle,
}

impl Live {
    pub fn word(self) -> &'static str {
        match self {
            Live::Play => "play",
            Live::Pause => "pause",
            Live::Toggle => "toggle",
        }
    }
}

/// What a screenshot or recording takes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Area {
    Screen,
    /// Chosen over the live screen.
    Region,
    /// Chosen over the live screen.
    Window,
}

impl Area {
    pub fn word(self) -> &'static str {
        match self {
            Area::Screen => "screen",
            Area::Region => "region",
            Area::Window => "window",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Colour,
    Text,
    Qr,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LockKey {
    Caps,
    Num,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Volume {
    /// Settings › Sound's step up or down.
    Up,
    Down,
    /// The output muted or heard again.
    Mute,
    /// This many percent up (positive) or down.
    By(f32),
    /// The focused window's app muted (`Some(true)`), heard again (`Some(false)`) or toggled.
    App(Option<bool>),
}

/// What `paste` does (docs/research/PRODUCTIVITY-2026-12-14.md gap 8). An entry is the
/// clipboard history's number for it (`kestrel q clipboard`); none is the newest, the copy on
/// the clipboard now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paste {
    /// The next entry of the paste stack pasted (the island says "2 of 5").
    Next,
    /// An entry pasted transformed into the window in front.
    As(super::paste::Transform, Option<u64>),
    /// An entry put on the paste stack, or taken off it when it is on it.
    Queue(Option<u64>),
    /// The paste stack emptied.
    Clear,
}

/// The words `paste` takes first: the transforms (`paste::Transform`), then the stack's.
const PASTE: [&str; 7] = [
    "plain", "markdown", "json", "path", "queue", "next", "clear",
];

/// What `switch` does: the window switcher, held from a key (Alt+Tab bound to `next`, its
/// Shift form to `previous`, letting go of Alt to `done`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WindowSwitch {
    /// Started on the window used before this one, or one further.
    Next,
    /// Started on the window used longest ago, or one back.
    Previous,
    /// The key let go: to the window chosen (nothing when no switch is held).
    Done,
}

/// What `notification` does (mako's `makoctl invoke|dismiss|restore`, dunst's `dunstctl`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Notify {
    /// What a press on it does: its app's default action, else its app brought forward.
    Act,
    /// A banner taken off the screen (it stays in the list, as its ✕ does); with none showing,
    /// the newest notification dismissed from the list.
    Dismiss,
    /// The newest notification off the screen shown as a banner again.
    Restore,
}

/// What `dictation` does (voxtype's own `record start|stop|cancel`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Dictation {
    Start,
    Stop,
    Cancel,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Media {
    PlayPause,
    Play,
    Pause,
    Stop,
    Next,
    Previous,
}

/// A verb of the registry: its arguments, the level it came in, what it does, and what it is
/// for (`kestrel --help`, `kestrel --api-info`). The parser below reads them; a test holds the
/// two together (every listed word is read, every verb read is listed).
#[derive(Clone, Copy, Debug)]
pub struct Verb {
    pub name: &'static str,
    pub args: &'static [Arg],
    pub since: u32,
    pub effect: Effect,
    pub doc: &'static str,
    /// Typed at the command line through a front of its own (`kestrel dmenu [prompt]`,
    /// `kestrel mcp`, …) that sends this line: `--help` lists the front instead.
    pub fronted: bool,
}

/// One argument, by position.
#[derive(Clone, Copy, Debug)]
pub struct Arg {
    pub name: &'static str,
    pub ty: ArgTy,
    pub optional: bool,
}

/// What an argument takes.
#[derive(Clone, Copy, Debug)]
pub enum ArgTy {
    /// One of these words.
    Word(&'static [&'static str]),
    /// One of these words, or a step in percent (`+5`, `-5`, `5%`).
    WordOrStep(&'static [&'static str]),
    /// One of these words, or a MIME type (`image/png`).
    WordOrMime(&'static [&'static str]),
    /// One of these words, or a length of time (`50m`, `1h30`, `90s`).
    WordOrDuration(&'static [&'static str]),
    /// A step in percent.
    Step,
    /// A panel (`names::panels`).
    Panel,
    /// One of the words a list gives (read when asked, from what it lists: `open_targets`).
    Words(fn() -> Vec<String>),
    /// A Settings page's name.
    Page,
    /// A read (`api::Query`).
    Query,
    /// Reads, one or more.
    Queries,
    /// A whole number.
    Int,
    /// This option.
    Flag(&'static str),
    /// The rest of the line, as words this describes.
    Rest(&'static str),
    /// The rest of the line: a JSON object.
    Json,
}

impl ArgTy {
    /// Its name in `--api-info` (and in a saved level).
    pub fn name(self) -> &'static str {
        match self {
            ArgTy::Word(_) | ArgTy::Words(_) => "word",
            ArgTy::WordOrStep(_) => "word|step",
            ArgTy::WordOrMime(_) => "word|mime",
            ArgTy::WordOrDuration(_) => "word|duration",
            ArgTy::Step => "step",
            ArgTy::Panel => "panel",
            ArgTy::Page => "page",
            ArgTy::Query => "query",
            ArgTy::Queries => "queries",
            ArgTy::Int => "integer",
            ArgTy::Flag(_) => "flag",
            ArgTy::Rest(_) => "text",
            ArgTy::Json => "json",
        }
    }

    /// The words it takes, where it names them.
    pub fn values(self) -> Vec<String> {
        let own = |w: &[&str]| w.iter().map(|w| (*w).to_string()).collect();
        match self {
            ArgTy::Word(w)
            | ArgTy::WordOrStep(w)
            | ArgTy::WordOrMime(w)
            | ArgTy::WordOrDuration(w) => own(w),
            ArgTy::Panel => own(&super::names::panels()),
            ArgTy::Words(f) => f(),
            ArgTy::Page => SettingsPage::names(),
            ArgTy::Query | ArgTy::Queries => super::query::QUERIES
                .iter()
                .map(|q| q.name().to_string())
                .collect(),
            ArgTy::Flag(f) => vec![f.to_string()],
            ArgTy::Step | ArgTy::Int | ArgTy::Rest(_) | ArgTy::Json => Vec::new(),
        }
    }

    /// As `--help` shows it (`optional`: in brackets).
    fn usage(self, name: &str, optional: bool) -> String {
        let placeholder = |n: &str| {
            if optional {
                format!("[{n}]")
            } else {
                format!("<{n}>")
            }
        };
        let u = match self {
            ArgTy::Word(w) => w.join(" | "),
            ArgTy::Words(f) => f().join(" | "),
            ArgTy::WordOrStep(w) => format!("{} | +N | -N", w.join(" | ")),
            ArgTy::WordOrMime(w) => format!("{} | <mime type>", w.join(" | ")),
            ArgTy::WordOrDuration(w) => format!("{} | 50m | 1h30 | 90s", w.join(" | ")),
            ArgTy::Step => "+N | -N".into(),
            ArgTy::Flag(f) => f.to_string(),
            ArgTy::Rest(words) => words.to_string(),
            ArgTy::Queries => return placeholder(&format!("{name}…")),
            ArgTy::Query | ArgTy::Panel | ArgTy::Page | ArgTy::Int | ArgTy::Json => {
                return placeholder(name);
            }
        };
        if optional { format!("[{u}]") } else { u }
    }
}

impl Verb {
    /// Its arguments as `--help` shows them.
    pub fn usage(&self) -> String {
        self.args
            .iter()
            .map(|a| a.ty.usage(a.name, a.optional))
            .collect::<Vec<_>>()
            .join(" ")
    }
}

const fn arg(name: &'static str, ty: ArgTy) -> Arg {
    Arg {
        name,
        ty,
        optional: false,
    }
}

const fn opt(name: &'static str, ty: ArgTy) -> Arg {
    Arg {
        name,
        ty,
        optional: true,
    }
}

const fn verb(name: &'static str, args: &'static [Arg], effect: Effect, doc: &'static str) -> Verb {
    Verb {
        name,
        args,
        since: 1,
        effect,
        doc,
        fronted: false,
    }
}

/// A verb that came in API level `level`.
const fn since(level: u32, v: Verb) -> Verb {
    Verb { since: level, ..v }
}

/// A verb typed through a front of its own (`Verb::fronted`).
const fn fronted(v: Verb) -> Verb {
    Verb { fronted: true, ..v }
}

const AREA: ArgTy = ArgTy::Word(&["screen", "region", "window"]);
const TURN: ArgTy = ArgTy::Word(&["on", "off", "toggle"]);
const TURN_FOR: ArgTy = ArgTy::WordOrDuration(&["on", "off", "toggle"]);
const MEDIA: &[&str] = &["play-pause", "play", "pause", "stop", "next", "previous"];

use Effect::{Consequential, Private, Read, Reversible};

/// Every verb, in the order `--help` lists them.
pub const VERBS: &[Verb] = &[
    verb(
        "toggle",
        &[arg("panel", ArgTy::Panel)],
        Reversible,
        "a panel opened, or closed when it is open (a Desk page by its name: wifi, sound, \
         night-light…; a Command scope: clipboard, emoji, running, shortcuts)",
    ),
    verb(
        "open",
        &[
            arg("what", ArgTy::Words(open_targets)),
            opt("selection", ArgTy::Flag("--selection")),
        ],
        Reversible,
        "Settings opened, or the Command surface (command/clipboard and the like: in that scope; \
         with --selection: the text selected in the app in front as its query, what fits it \
         first; never kept, refused while the session is locked or the screen shared)",
    ),
    verb(
        "close",
        &[opt("what", ArgTy::Word(&["settings"]))],
        Reversible,
        "the open panel closed (or Settings)",
    ),
    verb(
        "settings",
        &[opt("page", ArgTy::Page)],
        Reversible,
        "Settings, on a page",
    ),
    verb(
        "focus",
        &[arg(
            "what",
            ArgTy::WordOrDuration(&["bar", "stop", "pause", "resume"]),
        )],
        Reversible,
        "bar: the bar's buttons from the keyboard; a length (50m): a focus session, its \
         countdown in the island, the notifications held as in Do not disturb (what kestrel \
         lets through aside) and the bar's badges hidden until it ends with the break card; \
         stop: the session ended; pause and resume: a break in it, nothing held meanwhile",
    ),
    since(
        2,
        verb(
            "keyboard",
            &[arg("what", ArgTy::Word(&["bar"]))],
            Reversible,
            "bar: the bar's buttons from the keyboard (focus bar, its old name, is still read)",
        ),
    ),
    verb(
        "keys",
        &[],
        Private,
        "the shortcuts pressed shown on screen, or no longer",
    ),
    verb("game-mode", &[], Reversible, "game mode on or off"),
    since(
        3,
        verb(
            "wifi",
            &[arg("how", TURN)],
            Reversible,
            "Wi-Fi on, off or the other way",
        ),
    ),
    since(
        3,
        verb(
            "bluetooth",
            &[arg("how", TURN)],
            Reversible,
            "Bluetooth on, off or the other way",
        ),
    ),
    since(
        3,
        verb(
            "airplane",
            &[arg("how", TURN)],
            Reversible,
            "every radio off, or back as they were",
        ),
    ),
    since(
        3,
        verb(
            "dnd",
            &[arg("how", TURN_FOR)],
            Reversible,
            "Do not disturb on, off, the other way, or on for a length (1h)",
        ),
    ),
    since(
        3,
        verb(
            "night-light",
            &[arg("how", TURN)],
            Reversible,
            "night light on, off or the other way",
        ),
    ),
    since(
        3,
        verb(
            "caffeine",
            &[arg("how", TURN_FOR)],
            Reversible,
            "the screen kept awake, or no longer; or for a length (2h)",
        ),
    ),
    since(
        3,
        verb(
            "warp",
            &[arg("how", TURN)],
            Reversible,
            "Cloudflare WARP connected, disconnected or the other way",
        ),
    ),
    since(
        3,
        verb(
            "tailscale",
            &[arg("how", TURN)],
            Reversible,
            "Tailscale up, down or the other way",
        ),
    ),
    since(
        3,
        verb(
            "present",
            &[arg("how", TURN)],
            Reversible,
            "Present: every screen shows the built-in one's picture, Do not disturb on and \
             night light off; or back",
        ),
    ),
    since(
        3,
        verb(
            "power-mode",
            &[arg(
                "mode",
                ArgTy::Word(&["power-saver", "balanced", "performance"]),
            )],
            Reversible,
            "the power mode",
        ),
    ),
    since(
        3,
        verb(
            "session",
            &[arg(
                "what",
                ArgTy::Word(&["sleep", "log-out", "restart", "shut-down"]),
            )],
            Consequential,
            "the computer put to sleep, the session ended, restarted or shut down, as the power \
             menu does (lock is its own verb)",
        ),
    ),
    verb(
        "screenshot",
        &[arg("area", AREA), opt("copy", ArgTy::Word(&["copy"]))],
        Private,
        "a screenshot, saved (copy: only copied)",
    ),
    verb(
        "record",
        &[
            arg("area", AREA),
            opt("sound", ArgTy::Word(&["sound", "mic", "both"])),
        ],
        Private,
        "a recording; again to stop",
    ),
    verb(
        "pick",
        &[arg("what", ArgTy::Word(&["colour", "color", "text", "qr"]))],
        Private,
        "a colour, the text or a QR code off the screen, copied",
    ),
    verb(
        "osd",
        &[arg("key", ArgTy::Word(&["caps", "num"]))],
        Read,
        "Caps Lock or Num Lock shown",
    ),
    verb(
        "volume",
        &[arg(
            "change",
            ArgTy::WordOrStep(&[
                "up",
                "down",
                "mute",
                "mute-app",
                "unmute-app",
                "toggle-mute-app",
            ]),
        )],
        Reversible,
        "the output's volume, or the focused window's app muted",
    ),
    verb(
        "mic",
        &[arg("what", ArgTy::Word(&["mute"]))],
        Reversible,
        "the microphone off or on",
    ),
    since(
        5,
        verb(
            "dictation",
            &[arg("what", ArgTy::Word(&["start", "stop", "cancel"]))],
            Reversible,
            "voxtype's dictation: start listening, stop and type what was heard, or cancel \
             (nothing typed); said in the island when voxtype is not running",
        ),
    ),
    verb(
        "brightness",
        &[arg("step", ArgTy::Step)],
        Reversible,
        "the screen's brightness",
    ),
    verb(
        "media",
        &[arg("action", ArgTy::Word(MEDIA))],
        Reversible,
        "the media keys, on the player the island shows",
    ),
    verb(
        "open-default",
        &[
            arg(
                "kind",
                ArgTy::WordOrMime(&["files", "browser", "mail", "text"]),
            ),
            opt("path", ArgTy::Rest("<path>")),
        ],
        Consequential,
        "the default app for a kind of thing, opening a path",
    ),
    verb(
        "timer",
        &[arg(
            "what",
            ArgTy::Rest("25m | 1h30 | 90s | pause | resume | cancel"),
        )],
        Reversible,
        "a timer in the island",
    ),
    verb(
        "stopwatch",
        &[opt(
            "what",
            ArgTy::Word(&["pause", "resume", "lap", "cancel"]),
        )],
        Reversible,
        "a stopwatch in the island",
    ),
    verb(
        "alarm",
        &[arg("what", ArgTy::Rest("7:30 | 6:45pm | cancel"))],
        Reversible,
        "an alarm",
    ),
    since(
        2,
        verb(
            "paste",
            &[arg("what", ArgTy::Word(&PASTE)), opt("entry", ArgTy::Int)],
            Private,
            "a clipboard history entry by its number (none: the copy on the clipboard now, a \
             password manager's refused) pasted into the window in front as plain text, its HTML \
             as Markdown, pretty JSON, or a picture as a file path; queue puts an entry on the \
             paste stack (again takes it off), next pastes the stack's next one (the island says \
             2 of 5), clear empties it",
        ),
    ),
    since(
        2,
        verb(
            "notification",
            &[arg("what", ArgTy::Word(&["act", "dismiss", "restore"]))],
            Consequential,
            "the newest banner (with none showing, the newest notification): act does what a press \
             on it does, dismiss takes the banner off the screen (with none, the notification out \
             of the list), restore shows the newest one off the screen as a banner again",
        ),
    ),
    since(
        3,
        verb(
            "switch",
            &[arg("step", ArgTy::Word(&["next", "previous", "done"]))],
            Reversible,
            "the window switcher, held from a key: next starts it on the window used before this              one (again, one further), previous from the other end (again, one back), done goes              to the window chosen; bind next to Alt+Tab, previous to Alt+Shift+Tab and done to              letting go of Alt (a release bind)",
        ),
    ),
    verb(
        "wallpaper",
        &[opt(
            "what",
            ArgTy::Word(&["play", "pause", "toggle", "status"]),
        )],
        Reversible,
        "the live wallpaper played or held, or its state (docs/LIVE-WALLPAPER.md)",
    ),
    fronted(verb(
        "dmenu",
        &[arg("ask", ArgTy::Json)],
        Reversible,
        "a script's lines in the launcher, answered with the one chosen (kestrel dmenu \
         [prompt] sends the lines on standard input)",
    )),
    fronted(verb(
        "share-pick",
        &[arg("ask", ArgTy::Json)],
        Private,
        "the screen-share portal's picker, answered with the choice",
    )),
    verb(
        "q",
        &[
            arg("what", ArgTy::Query),
            opt("n", ArgTy::Int),
            opt("json", ArgTy::Flag("--json")),
            opt("head", ArgTy::Flag("--head")),
        ],
        Read,
        "desktop state for scripts and agents (kestrel q lists the reads and their fields)",
    ),
    fronted(verb(
        "mcp",
        &[arg("call", ArgTy::Rest("<tool> <json>"))],
        Consequential,
        "an agent's tool call, as kestrel mcp (an MCP server on stdio) sends it",
    )),
    verb(
        "health",
        &[],
        Read,
        "what each service is doing (running, restarting, failed)",
    ),
    fronted(verb(
        "agent",
        &[
            arg("what", ArgTy::Word(&["event"])),
            arg("event", ArgTy::Json),
        ],
        Reversible,
        "a coding agent's state, from its hooks (kestrel agent event <json | kind>)",
    )),
    verb(
        "agent next",
        &[],
        Reversible,
        "the coding agent that has waited longest for you, shown (its herdr pane or its \
         terminal); again, while still there, back to the window before",
    ),
    since(
        2,
        verb(
            "back",
            &[],
            Reversible,
            "to the window the last jump kestrel made left (a Command result, agent next, a \
             notification acted on, the overview); again, back the other way; with none, the \
             window focused before this one",
        ),
    ),
    since(
        2,
        verb(
            "attention",
            &[],
            Consequential,
            "what the island shows as needing you, acted on as a press on it acts: the agent \
             waiting longest shown, Desk › Now opened on a timer about to end, the Desk on a \
             battery nearly empty, a mistake in Hyprland's config opened in its editor; with \
             none, just after a jump, back to the window it left (Super+Enter on a fresh install)",
        ),
    ),
    since(
        2,
        verb(
            "app",
            &[arg("id", ArgTy::Rest("<desktop id>"))],
            Consequential,
            "an app's most recently used window, or the app started when it has none (its \
             desktop file's name, as kestrel q apps lists it: firefox.desktop)",
        ),
    ),
    verb(
        "agent answer",
        &[],
        Reversible,
        "the approval card takes the keyboard: A allows once, D denies, Esc leaves (the keys \
         work 300 ms after); again to give the keyboard back",
    ),
    fronted(verb(
        "agent status",
        &[arg("usage", ArgTy::Json)],
        Reversible,
        "a Claude Code session's context and plan limits, from its statusline (kestrel agent \
         status as statusLine.command: Claude Code's JSON on standard input, its line printed)",
    )),
    verb(
        "subscribe",
        &[
            arg("topics", ArgTy::Queries),
            opt("json", ArgTy::Flag("--json")),
            opt("agent", ArgTy::Flag("--agent")),
        ],
        Read,
        "each topic's rows, then a line for every change, until closed (--agent: every topic \
         paused while the session is locked or the screen shared, as kestrel mcp's are)",
    ),
];

/// The verbs' names, as an unknown one is answered.
fn verbs() -> String {
    VERBS.iter().map(|v| v.name).collect::<Vec<_>>().join(", ")
}

/// What `open` opens (DESIGN-v2 §4, `open <place>[/<section>]`): Settings, the Command surface
/// (in a scope), or the Desk (on a page), read from the scopes' and the names' own words
/// (`names::names`), so every one that opens is listed and none listed fails.
pub fn open_targets() -> Vec<String> {
    let scopes = Scope::every()
        .map(Scope::word)
        .chain(["processes", "ports", "containers"])
        .map(|w| format!("command/{w}"));
    let desk = super::names::desk_names()
        .into_iter()
        .filter(|n| *n != "desk")
        .map(|n| format!("desk/{n}"));
    ["command", "settings", "desk"]
        .into_iter()
        .map(String::from)
        .chain(scopes)
        .chain(desk)
        .collect()
}

/// The Command surface's scope `open <what>` names: Some(None) for plain `command`.
fn open_scope(what: &str) -> Option<Option<Scope>> {
    match what.strip_prefix("command") {
        Some("") => Some(None),
        Some(rest) => rest.strip_prefix('/').and_then(Scope::named).map(Some),
        None => None,
    }
}

const AREAS: &str = "screen, region, window";
const STEP: &str = "a step in percent, such as +5 or -5";
const CLOCKS: &str = "timer 25m|1h30|90s|pause|resume|cancel, stopwatch [pause|resume|lap|cancel], \
                      alarm 7:30|6:45pm|cancel";

/// Whether `c` (a module's `kestrel:` mouse action) is a command a button can run: the check
/// config.toml's actions are read with (`config::set_action_check`).
pub fn check_action(c: &str) -> Result<(), String> {
    match parse(c) {
        Ok(Request::Do(_)) => Ok(()),
        Ok(_) => Err("a button can run a command, not a question".into()),
        Err(why) => Err(why),
    }
}

/// `line` read as a request, or why it is none (plain words, naming what it could be). A
/// sender's `t=<ns>` before it is not part of it (`api::stamp`).
pub fn parse(line: &str) -> Result<Request, String> {
    let line = super::stamp(line).1.trim();
    let (verb, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(v, r)| (v, r.trim()));
    let words: Vec<&str> = rest.split_whitespace().collect();
    let only = |what: &[&str], of: &str| -> Result<(), String> {
        match words.as_slice() {
            w if w == what => Ok(()),
            _ => Err(format!("{verb} takes {of}, not \"{rest}\"")),
        }
    };
    let one_of = |what: &str, word: &str, of: &str| -> String {
        if word.is_empty() {
            format!("{verb}: which {what} (one of {of})")
        } else {
            format!("unknown {what} \"{word}\" (one of {of})")
        }
    };
    let first = words.first().copied().unwrap_or("");
    let do_ = |c: Command| Ok(Request::Do(c));
    let ask = |q: Question| Ok(Request::Ask(q));
    match verb {
        "" => Err(format!("no command (one of {})", verbs())),
        "toggle" => {
            let [name] = words.as_slice() else {
                return Err(one_of("panel", rest, &super::names::panels().join(", ")));
            };
            if *name == "settings" {
                return do_(Command::ToggleSettings);
            }
            match super::names::named(name) {
                Some(r) => do_(Command::Toggle(r)),
                None => Err(one_of("panel", name, &super::names::panels().join(", "))),
            }
        }
        "open" => match words.as_slice() {
            ["settings"] => do_(Command::Settings(None)),
            [what] | [what, "--selection"] if open_scope(what).is_some() => do_(Command::Find {
                selection: words.len() == 2,
                scope: open_scope(what).flatten(),
            }),
            // The Desk, on a page: opened (never closed, as `toggle` would).
            [what] if what.split('/').next() == Some("desk") => {
                let page = what.strip_prefix("desk/").unwrap_or("desk");
                match super::names::named(page).filter(|r| r.kind() == Some(PanelKind::Desk)) {
                    Some(r) => do_(Command::Open(r)),
                    None => Err(one_of(
                        "Desk page",
                        page,
                        &super::names::desk_names().join(", "),
                    )),
                }
            }
            _ => Err(format!(
                "open takes settings, or command[/scope] [--selection] (one of {}; toggle opens \
                 and closes panels), not \"{rest}\"",
                open_targets().join(", ")
            )),
        },
        "close" => match words.as_slice() {
            [] => do_(Command::Close),
            ["settings"] => do_(Command::CloseSettings),
            _ => Err(format!(
                "close takes nothing, or \"settings\", not \"{rest}\""
            )),
        },
        "settings" => match words.as_slice() {
            [] => do_(Command::Settings(None)),
            [page] => match SettingsPage::from_slug(page) {
                Some(p) => do_(Command::Settings(Some(p))),
                None => {
                    let pages: Vec<String> = SettingsPage::names();
                    Err(one_of("Settings page", page, &pages.join(", ")))
                }
            },
            _ => Err(format!("settings takes one page, not \"{rest}\"")),
        },
        "keyboard" => match words.as_slice() {
            ["bar"] => do_(Command::FocusBar),
            _ => Err(format!("keyboard takes bar, not \"{rest}\"")),
        },
        "focus" => match words.as_slice() {
            // The old name of `keyboard bar`, still read.
            ["bar"] => do_(Command::FocusBar),
            _ => match clocks::parse(line) {
                Some(
                    a @ (clocks::Ask::Focus(_)
                    | clocks::Ask::Cancel(clocks::Which::Focus)
                    | clocks::Ask::Pause(clocks::Which::Focus)
                    | clocks::Ask::Resume(clocks::Which::Focus)),
                ) => do_(Command::Clock(a)),
                _ => Err(format!(
                    "focus takes bar, stop, pause, resume or a length such as 50m or 1h30, \
                     not \"{rest}\""
                )),
            },
        },
        "keys" => {
            only(&[], "nothing")?;
            do_(Command::Keys)
        }
        "game-mode" => {
            only(&[], "nothing")?;
            do_(Command::GameMode)
        }
        "power-mode" => match words.as_slice() {
            ["power-saver"] => do_(Command::PowerMode(PowerMode::Saver)),
            ["balanced"] => do_(Command::PowerMode(PowerMode::Balanced)),
            ["performance"] => do_(Command::PowerMode(PowerMode::Performance)),
            _ => Err(one_of(
                "power mode",
                rest,
                "power-saver, balanced, performance",
            )),
        },
        "session" => match words.as_slice() {
            ["sleep"] => do_(Command::Session(SessionAct::Sleep)),
            ["log-out"] => do_(Command::Session(SessionAct::LogOut)),
            ["restart"] => do_(Command::Session(SessionAct::Restart)),
            ["shut-down"] => do_(Command::Session(SessionAct::ShutDown)),
            _ => Err(one_of(
                "session action",
                rest,
                "sleep, log-out, restart, shut-down",
            )),
        },
        v if let Some(sw) = SystemSwitch::ALL.into_iter().find(|s| s.word() == v) => {
            let turn = match words.as_slice() {
                ["on"] => Turn::On,
                ["off"] => Turn::Off,
                ["toggle"] => Turn::Flip,
                [len] if sw.lasts() => match clocks::duration(len) {
                    Some(ms) => Turn::For(ms),
                    None => {
                        return Err(format!(
                            "{verb} takes on, off, toggle or a length such as 1h, not \"{rest}\""
                        ));
                    }
                },
                _ => {
                    return Err(one_of(
                        "way",
                        rest,
                        if sw.lasts() {
                            "on, off, toggle, or a length such as 1h"
                        } else {
                            "on, off, toggle"
                        },
                    ));
                }
            };
            do_(Command::Turn(sw, turn))
        }
        "screenshot" | "record" => {
            let area = match first {
                "screen" => Area::Screen,
                "region" => Area::Region,
                "window" => Area::Window,
                w => return Err(one_of("area", w, AREAS)),
            };
            let extra = words.get(2).map(|w| format!(" \"{w}\""));
            if verb == "screenshot" {
                let copy = match words.get(1).copied() {
                    None => false,
                    Some("copy") if extra.is_none() => true,
                    Some(_) => {
                        return Err(format!(
                            "screenshot {} takes only \"copy\" after it, not \"{}\"",
                            area.word(),
                            words[1..].join(" ")
                        ));
                    }
                };
                return do_(Command::Screenshot { area, copy });
            }
            let sound = match (words.get(1).copied(), extra) {
                (None, _) => Sound::None,
                (Some("sound"), None) => Sound::Computer,
                (Some("mic"), None) => Sound::Microphone,
                (Some("both"), None) => Sound::Both,
                (Some(_), _) => {
                    return Err(format!(
                        "record {} takes one of sound, mic, both after it, not \"{}\"",
                        area.word(),
                        words[1..].join(" ")
                    ));
                }
            };
            do_(Command::Record { area, sound })
        }
        "pick" => {
            let what = match words.as_slice() {
                ["colour" | "color"] => Pick::Colour,
                ["text"] => Pick::Text,
                ["qr"] => Pick::Qr,
                _ => return Err(one_of("pick", rest, "colour, text, qr")),
            };
            do_(Command::Pick(what))
        }
        "osd" => {
            let key = match words.as_slice() {
                ["caps"] => LockKey::Caps,
                ["num"] => LockKey::Num,
                _ => return Err(one_of("osd", rest, "caps, num")),
            };
            do_(Command::Osd(key))
        }
        "volume" => {
            let v = match words.as_slice() {
                ["up"] => Volume::Up,
                ["down"] => Volume::Down,
                ["mute"] => Volume::Mute,
                ["mute-app"] => Volume::App(Some(true)),
                ["unmute-app"] => Volume::App(Some(false)),
                ["toggle-mute-app"] => Volume::App(None),
                [n] => match step(n) {
                    Some(s) => Volume::By(s),
                    None => {
                        return Err(one_of(
                            "volume",
                            n,
                            &format!(
                                "up, down, mute, mute-app, unmute-app, toggle-mute-app, {STEP}"
                            ),
                        ));
                    }
                },
                _ => {
                    return Err(format!(
                        "volume: up, down, mute, mute-app, unmute-app, toggle-mute-app or {STEP}"
                    ));
                }
            };
            do_(Command::Volume(v))
        }
        "mic" => {
            only(&["mute"], "only \"mute\"")?;
            do_(Command::MicMute)
        }
        "dictation" => match (words.len(), first) {
            (1, "start") => do_(Command::Dictation(Dictation::Start)),
            (1, "stop") => do_(Command::Dictation(Dictation::Stop)),
            (1, "cancel") => do_(Command::Dictation(Dictation::Cancel)),
            _ => Err(format!(
                "dictation takes one of start, stop, cancel, not \"{rest}\""
            )),
        },
        "brightness" => match (words.len(), step(first)) {
            (1, Some(s)) => do_(Command::Brightness(s)),
            _ => Err(format!("brightness takes {STEP}, not \"{rest}\"")),
        },
        "media" => {
            let m = match words.as_slice() {
                ["play-pause"] => Media::PlayPause,
                ["play"] => Media::Play,
                ["pause"] => Media::Pause,
                ["stop"] => Media::Stop,
                ["next"] => Media::Next,
                ["previous"] => Media::Previous,
                _ => {
                    return Err(one_of(
                        "media action",
                        rest,
                        "play-pause, play, pause, stop, next, previous",
                    ));
                }
            };
            do_(Command::Media(m))
        }
        "open-default" => {
            let known = ["files", "browser", "mail", "text"];
            if !(known.contains(&first) || first.contains('/')) {
                return Err(one_of(
                    "kind",
                    first,
                    "files, browser, mail, text, or a MIME type such as image/png",
                ));
            }
            // Everything after the kind is the path (it may hold spaces).
            let path = rest[first.len()..].trim().to_string();
            do_(Command::OpenDefault {
                kind: first.to_string(),
                path,
            })
        }
        "timer" | "stopwatch" | "alarm" => match clocks::parse(line) {
            Some(a) => do_(Command::Clock(a)),
            None => Err(format!("not understood: \"{line}\" ({CLOCKS})")),
        },
        "paste" => {
            let (word, entry) = match words.as_slice() {
                [w] => (*w, None),
                [w, n] => match n.parse::<u64>() {
                    Ok(n) => (*w, Some(n)),
                    Err(_) => {
                        return Err(format!(
                            "paste {w}: \"{n}\" is not a clipboard entry's number"
                        ));
                    }
                },
                _ => return Err(one_of("paste action", rest, &PASTE.join(", "))),
            };
            let p = match (word, entry) {
                ("next", None) => Paste::Next,
                ("clear", None) => Paste::Clear,
                ("next" | "clear", Some(_)) => {
                    return Err(format!(
                        "paste {word} takes nothing after it, not \"{rest}\""
                    ));
                }
                ("queue", e) => Paste::Queue(e),
                (w, e) => match super::paste::Transform::named(w) {
                    Some(t) => Paste::As(t, e),
                    None => return Err(one_of("paste action", w, &PASTE.join(", "))),
                },
            };
            do_(Command::Paste(p))
        }
        "notification" => {
            let n = match words.as_slice() {
                ["act"] => Notify::Act,
                ["dismiss"] => Notify::Dismiss,
                ["restore"] => Notify::Restore,
                _ => return Err(one_of("notification action", rest, "act, dismiss, restore")),
            };
            do_(Command::Notification(n))
        }
        "switch" => {
            let step = match words.as_slice() {
                ["next"] => WindowSwitch::Next,
                ["previous"] => WindowSwitch::Previous,
                ["done"] => WindowSwitch::Done,
                _ => return Err(one_of("switch step", rest, "next, previous, done")),
            };
            do_(Command::Switch(step))
        }
        "wallpaper" => {
            let w = match words.as_slice() {
                [] | ["status"] => Wallpaper::Status,
                ["play"] => Wallpaper::Live(Live::Play),
                ["pause"] => Wallpaper::Live(Live::Pause),
                ["toggle"] => Wallpaper::Live(Live::Toggle),
                ["position"] => Wallpaper::Position,
                ["frame"] => Wallpaper::Frame,
                ["from", ..] => Wallpaper::From(rest["from".len()..].trim().to_string()),
                _ => {
                    return Err(one_of(
                        "wallpaper command",
                        rest,
                        "play, pause, toggle, status",
                    ));
                }
            };
            ask(Question::Wallpaper(w))
        }
        "dmenu" | "share-pick" | "mcp" if rest.is_empty() => {
            Err(format!("{verb}: its question is missing"))
        }
        "dmenu" => ask(Question::Dmenu(rest.to_string())),
        "share-pick" => ask(Question::SharePick(rest.to_string())),
        "mcp" => ask(Question::Mcp(rest.to_string())),
        "q" => ask(Question::Query(super::query::parse(rest)?)),
        "health" => {
            only(&[], "nothing")?;
            Ok(Request::Health)
        }
        "subscribe" => {
            let mut topics = Vec::new();
            let mut json = false;
            let mut agent = false;
            for w in &words {
                match *w {
                    "--json" => json = true,
                    "--agent" => agent = true,
                    w => match super::Query::named(w) {
                        Some(q) if !topics.contains(&q) => topics.push(q),
                        Some(_) => {}
                        None => {
                            return Err(one_of("topic", w, &super::query::names()));
                        }
                    },
                }
            }
            if topics.is_empty() {
                return Err(one_of("topic", "", &super::query::names()));
            }
            Ok(Request::Subscribe {
                topics,
                json,
                agent,
            })
        }
        "back" => {
            only(&[], "nothing")?;
            do_(Command::Back)
        }
        "attention" => {
            only(&[], "nothing")?;
            do_(Command::Attention)
        }
        "app" => match words.as_slice() {
            [id] => do_(Command::App((*id).to_string())),
            _ => Err(format!(
                "app takes one desktop id (firefox.desktop), not \"{rest}\""
            )),
        },
        "agent" => match words.as_slice() {
            ["next"] => do_(Command::AgentNext),
            ["answer"] => Ok(Request::AgentAnswer),
            ["event" | "status", _, ..] => {
                let json = rest[first.len()..].trim().to_string();
                Ok(if first == "event" {
                    Request::AgentEvent(json)
                } else {
                    Request::AgentStatus(json)
                })
            }
            _ => Err(format!(
                "agent takes event <json>, status <json>, next or answer (agent approve is \
                 answered by the prompt), not \"{rest}\""
            )),
        },
        #[cfg(feature = "devtools")]
        "preview" if !first.is_empty() => do_(Command::Preview(
            first.to_string(),
            words.get(1).map(|w| (*w).to_string()),
        )),
        #[cfg(feature = "memtrace")]
        "memdump" => do_(Command::Memdump),
        other => Err(format!("unknown command \"{other}\" (one of {})", verbs())),
    }
}

/// A step in percent: "+5", "-5", "5%" (a finite number).
fn step(w: &str) -> Option<f32> {
    w.strip_suffix('%')
        .unwrap_or(w)
        .parse::<f32>()
        .ok()
        .filter(|v| v.is_finite())
}

impl Command {
    /// `toggle <panel>`: a panel opened on its own first page, or closed (the shell's own
    /// buttons).
    pub fn toggle(kind: PanelKind) -> Command {
        Command::Toggle(Route::Surface(kind))
    }

    /// Its verb, for the trace (never its arguments: a path stays out of the log).
    pub fn name(&self) -> &'static str {
        match self {
            Command::Toggle(_) | Command::ToggleSettings => "toggle",
            Command::Settings(_) => "settings",
            Command::CloseSettings | Command::Close => "close",
            Command::Find { .. } => "open command",
            Command::FocusBar => "keyboard bar",
            Command::Open(_) => "open",
            Command::Keys => "keys",
            Command::GameMode => "game-mode",
            Command::Turn(sw, _) => sw.word(),
            Command::PowerMode(_) => "power-mode",
            Command::Session(_) => "session",
            Command::Screenshot { .. } => "screenshot",
            Command::Record { .. } => "record",
            Command::Pick(_) => "pick",
            Command::Osd(_) => "osd",
            Command::Volume(_) => "volume",
            Command::MicMute => "mic mute",
            Command::Dictation(_) => "dictation",
            Command::Brightness(_) => "brightness",
            Command::Media(_) => "media",
            Command::OpenDefault { .. } => "open-default",
            Command::Clock(_) => "clock",
            Command::AgentNext => "agent next",
            Command::Back => "back",
            Command::Attention => "attention",
            Command::App(_) => "app",
            Command::Notification(_) => "notification",
            Command::Paste(_) => "paste",
            Command::Switch(_) => "switch",
            #[cfg(feature = "devtools")]
            Command::Preview(..) => "preview",
            #[cfg(feature = "memtrace")]
            Command::Memdump => "memdump",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// config.toml's `kestrel:` mouse actions are read with this check (`check_action`): a
    /// command runs, a misspelt one or a question is said, each with its line.
    #[test]
    fn a_kestrel_mouse_action_must_be_a_command() {
        crate::config::set_action_check(check_action);
        let good =
            "[modules.clock]\nright = \"kestrel:toggle calendar\"\nmiddle = \"kitty -e btop\"\n";
        let (m, _) = crate::config::check("config.toml", good);
        assert!(m.is_empty(), "{m:?}");
        let (m, _) = crate::config::check(
            "config.toml",
            "[modules.clock]\n\nright = \"kestrel:toggle calender\"\n",
        );
        assert!(
            m.iter().any(|e| e.starts_with("config.toml, line 3:")),
            "{m:?}"
        );
        assert!(
            m.iter().any(|e| e.contains("unknown panel \"calender\"")),
            "{m:?}"
        );
        let (m, _) = crate::config::check(
            "config.toml",
            "[modules.volume]\nscroll_up = \"kestrel:q windows\"\n",
        );
        assert!(m.iter().any(|e| e.contains("not a question")), "{m:?}");
    }

    /// A suggested shortcut sends a line the shell reads (a typo would be a dead key).
    #[test]
    fn suggested_shortcuts_send_commands() {
        for (_, _, command) in crate::hypr_settings::SUGGESTED {
            let line = command.strip_prefix("kestrel-msg ").expect(command);
            assert!(matches!(parse(line), Ok(Request::Do(_))), "{line}");
        }
    }
    use super::super::names::DeskPage as ControlPage;

    fn cmd(line: &str) -> Command {
        match parse(line) {
            Ok(Request::Do(c)) => c,
            other => panic!("{line}: {other:?}"),
        }
    }

    fn err(line: &str) -> String {
        match parse(line) {
            Err(e) => e,
            Ok(r) => panic!("{line}: read as {r:?}"),
        }
    }

    #[test]
    fn commands_are_read_into_what_they_ask() {
        assert_eq!(
            cmd("toggle launcher"),
            Command::Toggle(Route::Surface(PanelKind::Command))
        );
        assert_eq!(
            cmd("  toggle   wifi "),
            Command::Toggle(Route::Desk(ControlPage::Wifi))
        );
        assert_eq!(cmd("toggle settings"), Command::ToggleSettings);
        assert_eq!(cmd("open settings"), Command::Settings(None));
        assert_eq!(
            cmd("open command --selection"),
            Command::Find {
                selection: true,
                scope: None
            }
        );
        assert_eq!(
            cmd("open command/clipboard"),
            Command::Find {
                selection: false,
                scope: Some(Scope::Clipboard)
            }
        );
        assert_eq!(
            cmd("toggle clipboard"),
            Command::Toggle(Route::Command(Scope::Clipboard))
        );
        assert_eq!(
            cmd("toggle emoji"),
            Command::Toggle(Route::Command(Scope::Emoji))
        );
        assert_eq!(
            cmd("settings sound"),
            Command::Settings(Some(SettingsPage::Sound))
        );
        assert_eq!(cmd("close"), Command::Close);
        assert_eq!(cmd("close settings"), Command::CloseSettings);
        assert_eq!(
            cmd("screenshot region copy"),
            Command::Screenshot {
                area: Area::Region,
                copy: true
            }
        );
        assert_eq!(
            cmd("record screen mic"),
            Command::Record {
                area: Area::Screen,
                sound: Sound::Microphone
            }
        );
        assert_eq!(cmd("pick color"), Command::Pick(Pick::Colour));
        assert_eq!(cmd("volume +5%"), Command::Volume(Volume::By(5.0)));
        assert_eq!(
            cmd("volume toggle-mute-app"),
            Command::Volume(Volume::App(None))
        );
        assert_eq!(cmd("brightness -5"), Command::Brightness(-5.0));
        assert_eq!(cmd("media play-pause"), Command::Media(Media::PlayPause));
        assert_eq!(
            cmd("open-default files ~/My Music"),
            Command::OpenDefault {
                kind: "files".into(),
                path: "~/My Music".into()
            }
        );
        assert_eq!(
            cmd("timer 25m"),
            Command::Clock(clocks::Ask::Timer(25 * 60_000))
        );
        assert_eq!(
            parse("wallpaper"),
            Ok(Request::Ask(Question::Wallpaper(Wallpaper::Status)))
        );
        assert_eq!(
            parse("wallpaper from 1.5 /a b.mp4"),
            Ok(Request::Ask(Question::Wallpaper(Wallpaper::From(
                "1.5 /a b.mp4".into()
            ))))
        );
        assert_eq!(
            parse("q windows --json"),
            Ok(Request::Ask(Question::Query(super::super::query::Ask {
                query: super::super::Query::Windows,
                n: None,
                json: true,
                head: false
            })))
        );
        assert_eq!(
            cmd("notification restore"),
            Command::Notification(Notify::Restore)
        );
        assert_eq!(
            cmd("focus 50m"),
            Command::Clock(clocks::Ask::Focus(50 * 60_000))
        );
        assert_eq!(
            cmd("focus stop"),
            Command::Clock(clocks::Ask::Cancel(clocks::Which::Focus))
        );
        assert_eq!(cmd("focus bar"), Command::FocusBar);
        assert_eq!(cmd("keyboard bar"), Command::FocusBar);
        assert_eq!(
            cmd("open desk/sound"),
            Command::Open(Route::Desk(ControlPage::Sound))
        );
        assert_eq!(
            cmd("paste markdown"),
            Command::Paste(Paste::As(super::super::paste::Transform::Markdown, None))
        );
        assert_eq!(
            cmd("paste queue 42"),
            Command::Paste(Paste::Queue(Some(42)))
        );
        assert_eq!(cmd("paste next"), Command::Paste(Paste::Next));
        assert_eq!(parse("health"), Ok(Request::Health));
        assert_eq!(
            parse("subscribe windows --json media windows"),
            Ok(Request::Subscribe {
                topics: vec![super::super::Query::Windows, super::super::Query::Media],
                json: true,
                agent: false
            })
        );
        assert_eq!(
            parse("agent event {\"a\": 1}"),
            Ok(Request::AgentEvent("{\"a\": 1}".into()))
        );
        assert_eq!(cmd("agent next"), Command::AgentNext);
        assert_eq!(cmd("switch next"), Command::Switch(WindowSwitch::Next));
        assert_eq!(cmd("switch done"), Command::Switch(WindowSwitch::Done));
        assert_eq!(cmd("back"), Command::Back);
        assert_eq!(cmd("attention"), Command::Attention);
        assert_eq!(
            cmd("app firefox.desktop"),
            Command::App("firefox.desktop".into())
        );
        assert_eq!(parse("agent answer"), Ok(Request::AgentAnswer));
        assert_eq!(
            parse("agent status {\"session\": \"s\"}"),
            Ok(Request::AgentStatus("{\"session\": \"s\"}".into()))
        );
    }

    #[test]
    fn a_wrong_line_says_why_and_what_it_could_be() {
        let e = err("toggle launchr");
        assert!(
            e.starts_with("unknown panel \"launchr\" (one of command, desk, wifi, "),
            "{e}"
        );
        let e = err("frobnicate");
        assert!(
            e.starts_with("unknown command \"frobnicate\" (one of toggle, "),
            "{e}"
        );
        let e = err("settings nosuch");
        assert!(
            e.starts_with("unknown Settings page \"nosuch\" (one of bar, "),
            "{e}"
        );
        assert!(err("toggle").starts_with("toggle: which panel (one of command, desk, wifi, "));
        assert!(err("toggle launcher now").starts_with("unknown panel \"launcher now\""));
        assert!(err("media skip").contains("play-pause"));
        assert!(err("volume loud").contains("unknown volume \"loud\""));
        assert!(err("brightness up").contains("+5"));
        assert!(err("screenshot screen copy now").contains("only \"copy\""));
        assert!(err("record region loud").contains("sound, mic, both"));
        assert_eq!(cmd("dictation start"), Command::Dictation(Dictation::Start));
        assert_eq!(cmd("dictation stop"), Command::Dictation(Dictation::Stop));
        assert_eq!(
            cmd("dictation cancel"),
            Command::Dictation(Dictation::Cancel)
        );
        assert!(err("dictation now").contains("start, stop, cancel"));
        assert!(err("open launcher").contains("open takes settings, or command"));
        assert!(err("keys now").contains("keys takes nothing"));
        assert!(err("focus soon").contains("focus takes bar, stop, pause, resume or a length"));
        assert!(err("paste shout").contains("unknown paste action \"shout\""));
        assert!(err("paste next 3").contains("takes nothing after it"));
        assert!(err("paste json x").contains("not a clipboard entry's number"));
        assert!(err("timer soon").contains("not understood"));
        assert!(err("wallpaper spin").contains("play, pause, toggle, status"));
        assert!(err("open-default nothing").contains("MIME type"));
        assert!(err("notification open").contains("act, dismiss, restore"));
        assert!(err("dmenu").contains("missing"));
        assert!(err("agent approve 5 {}").contains("agent takes event"));
        assert!(err("").starts_with("no command"));
        assert!(err("subscribe").starts_with("subscribe: which topic (one of windows, "));
        assert!(err("subscribe windows keys").starts_with("unknown topic \"keys\""));
    }

    /// The registry's verbs are the parser's: every word it lists is read, with every argument
    /// before it, and every listed verb is known.
    #[test]
    fn the_registrys_verbs_and_words_are_read() {
        let sample = |a: &Arg| -> Vec<String> {
            match a.ty {
                ArgTy::Step => vec!["+5".into()],
                ArgTy::Int => vec!["3".into()],
                ArgTy::Json => vec!["{}".into()],
                ArgTy::Rest(_) => vec![match a.name {
                    "path" => "/tmp".into(),
                    "call" => "query {}".into(),
                    _ => "cancel".into(),
                }],
                ArgTy::WordOrDuration(_) => {
                    let mut v = a.ty.values();
                    v.push("50m".into());
                    v
                }
                ArgTy::WordOrMime(_) => {
                    let mut v = a.ty.values();
                    v.push("image/png".into());
                    v
                }
                ArgTy::Query => vec!["notifications".into()],
                _ => a.ty.values(),
            }
        };
        for v in VERBS {
            assert!(v.since >= 1 && v.since <= super::super::LEVEL, "{}", v.name);
            // Each argument's every value, the ones before it at their first, the required ones
            // after it too.
            for (i, a) in v.args.iter().enumerate() {
                let before: Vec<String> =
                    v.args[..i].iter().map(|b| sample(b)[0].clone()).collect();
                let after: Vec<String> = v.args[i + 1..]
                    .iter()
                    .filter(|b| !b.optional)
                    .map(|b| sample(b)[0].clone())
                    .collect();
                for value in sample(a) {
                    let line = format!(
                        "{} {} {value} {}",
                        v.name,
                        before.join(" "),
                        after.join(" ")
                    );
                    assert!(parse(&line).is_ok(), "{line}: {:?}", parse(&line));
                }
            }
            // Its required arguments alone.
            let required: Vec<String> = v
                .args
                .iter()
                .filter(|a| !a.optional)
                .map(|a| sample(a)[0].clone())
                .collect();
            let line = format!("{} {}", v.name, required.join(" "));
            assert!(parse(&line).is_ok(), "{line}: {:?}", parse(&line));
        }
        let e = err("nosuchverb");
        for v in VERBS {
            assert!(e.contains(v.name), "{}", v.name);
        }
    }

    /// The system's switches, power mode and session from a line: what the Desk and the power
    /// menu do, reachable from a key, a script, Lua and agents.
    #[test]
    fn switches_power_modes_and_the_session_are_verbs() {
        let ok = |l: &str| parse(l).unwrap();
        assert_eq!(
            ok("wifi off"),
            Request::Do(Command::Turn(SystemSwitch::Wifi, Turn::Off))
        );
        assert_eq!(
            ok("night-light toggle"),
            Request::Do(Command::Turn(SystemSwitch::NightLight, Turn::Flip))
        );
        assert_eq!(
            ok("dnd 1h"),
            Request::Do(Command::Turn(SystemSwitch::Dnd, Turn::For(3_600_000)))
        );
        assert!(parse("wifi 1h").is_err(), "Wi-Fi takes no length");
        assert_eq!(
            ok("power-mode balanced"),
            Request::Do(Command::PowerMode(PowerMode::Balanced))
        );
        assert_eq!(
            ok("session log-out"),
            Request::Do(Command::Session(SessionAct::LogOut))
        );
        assert!(parse("session reboot").is_err());
    }

    /// One registry (`names::names`): no word names two places, every Desk page with a word is
    /// reached by it from `toggle` and `open desk/<word>`, and every `open` target listed opens.
    #[test]
    fn every_name_is_one_place_and_every_listed_target_opens() {
        use super::super::names::{DeskPage, named, names};
        let mut seen = std::collections::HashSet::new();
        for (n, _) in names() {
            assert!(seen.insert(n), "{n} names two places");
        }
        for p in DeskPage::ALL {
            let Some(w) = p.word() else { continue };
            assert_eq!(named(w), Some(p.route()), "{w}");
            if p != DeskPage::Main {
                assert!(
                    matches!(
                        parse(&format!("open desk/{w}")),
                        Ok(Request::Do(Command::Open(Route::Desk(q)))) if q == p
                    ),
                    "open desk/{w}"
                );
            }
        }
        for t in open_targets() {
            assert!(parse(&format!("open {t}")).is_ok(), "open {t}");
        }
    }

    #[test]
    fn every_panel_named_in_the_answers_opens() {
        // Also every one an agent may toggle (`toggle_panel`).
        for name in super::super::names::panels()
            .iter()
            .chain(&super::super::names::AGENT_PANELS)
        {
            assert!(
                matches!(
                    parse(&format!("toggle {name}")),
                    Ok(Request::Do(Command::Toggle(_) | Command::ToggleSettings))
                ),
                "{name}"
            );
        }
    }

    /// The shell's own buttons hold typed `Command`s; a command line still written out in the
    /// source (a literal line in a panel's `Act::Command`) must be a command, so a typo fails
    /// here, not silently on a click. The lock screen's lines are its own (`lock::act`).
    #[test]
    fn the_shells_own_command_lines_are_commands() {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).unwrap().flatten() {
                let p = e.path();
                if p.is_dir() {
                    if !p.ends_with("lock") {
                        walk(&p, out);
                    }
                } else if p.extension().is_some_and(|x| x == "rs") {
                    out.push(p);
                }
            }
        }
        // The whole shell: its own crate and the crates it is split into.
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let mut files = Vec::new();
        walk(&root.join("src"), &mut files);
        walk(&root.join("crates"), &mut files);
        assert!(files.len() > 100, "the shell's sources are found");
        for f in files {
            let text = std::fs::read_to_string(&f).unwrap();
            for open in ["Ipc(\"", "Command(\""] {
                for (i, _) in text.match_indices(open) {
                    let rest = &text[i + open.len()..];
                    let Some(end) = rest.find('"') else { continue };
                    let line = &rest[..end];
                    assert!(
                        matches!(parse(line), Ok(Request::Do(_))),
                        "{}: \"{line}\": {:?}",
                        f.display(),
                        parse(line)
                    );
                }
            }
        }
    }
}
