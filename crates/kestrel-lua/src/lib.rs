//! The Lua user layer: `~/.config/kestrel/init.lua` and plugins in
//! `~/.config/kestrel/plugins/<id>/` (`manifest`).
//!
//! The scripts run on their own thread, each script (init.lua, each plugin) in a Lua state of
//! its own, so a slow or broken script can never stall or crash the shell, nor take another
//! script down with it (EXTENSIBILITY gap 11, Noctalia's budgets):
//! - every call has a budget of the thread's **processor time** (50 ms, 250 ms to load), read
//!   in an instruction hook only once the cheap clock says that much time could have passed, so
//!   a script the machine is busy around is not cut off and a spin is;
//! - each script's state may hold 64 MiB, so a hog is the one named;
//! - a script over its budget (time or memory) three times in a row or five times a minute is
//!   turned off with why until it is saved again: said in a notification and in `kestrel
//!   health`, its widgets shown as unavailable, its handlers, timers and watched commands gone;
//! - a mistake in a script is said once per distinct error, and the script goes on (it may
//!   work next time); a panic on the thread only ends the layer, which is started again.
//!
//! Saving a script (or its plugin's settings) reloads every script with a fresh state; only
//! `kestrel.state` is kept. What the scripts can do is `defs::API` (`kestrel --api-info --lua`
//! writes it as `kestrel.d.lua`):
//!
//! ```lua
//! kestrel.bar { style = "bubbles", right = { "disk", "tray", "network", "volume", "battery", "power" } }
//!
//! kestrel.widget("disk", {
//!   interval = 60,                       -- seconds between updates (default 10)
//!   update = function()                  -- returns { text, icon } / a string / nil to hide
//!     return { icon = "hard-drive", text = kestrel.read("df --output=pcent / | tail -1") }
//!   end,
//!   click = "kitty -e btop",             -- a command, or a function
//! })
//!
//! kestrel.widget("vpn", {})              -- pushed, not polled: no process, no wakeup
//! kestrel.on("window", function(e) kestrel.widget.set("vpn", e.class) end)
//! kestrel.watch("pactl subscribe", function(line) … end)
//! kestrel.every(60, function() kestrel.state.n = (kestrel.state.n or 0) + 1 end)
//! kestrel.call("toggle", { panel = "launcher" })
//! ```
//!
//! A widget's `icon` is a name from kestrel's icon set (crates/kestrel-kit/src/ui/icon.rs), else an icon theme
//! name ("drive-harddisk") or a file path.

use kestrel_api as api;
use kestrel_config::config;
use kestrel_services as services;

/// Whether a name is a built-in bar item's (`modules::known`), handed over by the shell as it
/// starts: a widget may not take one (Lua sits below the bar's modules).
static BUILTIN: std::sync::OnceLock<fn(&str) -> bool> = std::sync::OnceLock::new();

/// Sets the check of a built-in bar item's name (`BUILTIN`), once.
pub fn set_builtin(known: fn(&str) -> bool) {
    let _ = BUILTIN.set(known);
}

/// A built-in bar item has `name` (none known before the shell says).
fn builtin(name: &str) -> bool {
    BUILTIN.get().is_some_and(|known| known(name))
}

mod defs;
mod manifest;
mod session;

pub use defs::{info, text as definitions};
pub use manifest::{Kind as SettingKind, Setting, colour, figure};

use crate::config::BarStyle;
use futures::{SinkExt, Stream};
use mlua::{Function, HookTriggers, Lua, Table, UserData, Value, VmState};
#[cfg(test)]
use session::Session;
use session::run;
use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant, SystemTime};

/// Processor time one call into a script may use.
const CALL_BUDGET: Duration = Duration::from_millis(50);
/// Processor time a script may use to load.
const LOAD_BUDGET: Duration = Duration::from_millis(250);
/// What each script's state may hold.
const MEMORY: usize = 64 << 20;
/// What a script's `kestrel.state` may hold, written out.
const STATE_MAX: usize = 1 << 20;
/// A duration a script gives (`interval`, `after`, `every`) is at least this and at most
/// `LONGEST`.
const SOONEST: Duration = Duration::from_millis(10);
const LONGEST: Duration = Duration::from_secs(24 * 60 * 60);
/// A stopped watched command's wait between SIGTERM and SIGKILL.
const STOP_GRACE: Duration = Duration::from_secs(2);
/// The icon a turned-off script's widgets show (unavailable).
const UNAVAILABLE: &str = "ban";
/// How long `kestrel.read` waits for its command, and the most of its output it keeps.
const READ_LIMIT: Duration = Duration::from_secs(2);
const READ_MAX: usize = 1 << 20;
/// How long `kestrel.query` waits for the shell.
const QUERY_LIMIT: Duration = Duration::from_millis(500);
/// The shortest interval of a widget or `kestrel.every`.
const SHORTEST: Duration = Duration::from_millis(500);
/// `kestrel.state` is written this long after it last changed (one write for a burst).
const STATE_SETTLE: Duration = Duration::from_secs(1);
/// A watched command's lines waiting for its function: the newest this many (the oldest go).
const WATCH_QUEUE: usize = 256;
/// A watched command's line is cut into pieces this long.
const LINE_MAX: u64 = 64 << 10;
/// A watched command that ended is started again after 1 s, doubling to 30 s while it keeps
/// ending; after a minute's run, 1 s again (`services::stream::forever`'s policy).
const WATCH_FIRST: Duration = Duration::from_secs(1);
const WATCH_LAST: Duration = Duration::from_secs(30);
const WATCH_SETTLED: Duration = Duration::from_secs(60);
/// The crash budget (Noctalia's): turned off after this many calls over budget in a row, or
/// this many in a minute.
const IN_A_ROW: u32 = 3;
const PER_MINUTE: usize = 5;
const MINUTE: Duration = Duration::from_secs(60);
/// What an error over the budget says (and how it is known).
const OVER: &str = "of processor time";

/// What a widget shows in the bar.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chip {
    pub text: String,
    /// An icon name from kestrel's set.
    pub icon: Option<String>,
}

/// `kestrel.bar{}`: sections the script sets replace the config file's.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bar {
    pub style: Option<BarStyle>,
    pub left: Option<Vec<String>>,
    pub center: Option<Vec<String>>,
    pub right: Option<Vec<String>>,
}

impl Bar {
    pub fn apply(&self, bar: &mut crate::config::BarConfig) {
        if let Some(s) = self.style {
            bar.style = s;
        }
        for (mine, theirs) in [
            (&self.left, &mut bar.left),
            (&self.center, &mut bar.center),
            (&self.right, &mut bar.right),
        ] {
            if let Some(v) = mine {
                theirs.clone_from(v);
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum Event {
    /// The script (re)loaded: its bar layout and the widget names it defines.
    Loaded {
        bar: Bar,
        widgets: Vec<String>,
    },
    /// A widget's new content (None hides it).
    Widget(String, Option<Chip>),
    Error(String),
    Notify(String, String),
    /// `kestrel.exec`: a command for Hyprland to start.
    Exec(String),
    /// `kestrel.island{}`: a moment in the island (icon name, title, detail).
    Island(Option<String>, String, String),
    /// `kestrel.wallpaper.play() / pause() / toggle()`, as `kestrel wallpaper …`.
    Wallpaper(crate::api::Live),
    /// `kestrel.query(what, n)`: a read's rows, answered by the shell on the sender (the
    /// script waits at most `QUERY_LIMIT`).
    Query(
        crate::api::Query,
        Option<usize>,
        mpsc::SyncSender<Vec<crate::api::Row>>,
    ),
    /// `kestrel.call`: a command of the registry, read on the script's thread, done by the
    /// shell as the socket's are.
    Call(crate::api::Command),
    /// A script was turned off, or the scripts loaded again: Settings › Plugins reads which
    /// run (`installed`).
    Scripts,
}

/// The wallpaper's state as the shell last said it (`App::tell_wallpaper_state`): what
/// `kestrel.wallpaper.status()` returns without asking the UI thread.
static WALLPAPER: Mutex<(&'static str, String, String)> =
    Mutex::new(("still", String::new(), String::new()));

/// The wallpaper's state, reason and path, for `kestrel.wallpaper.status()`.
pub fn set_wallpaper_status(state: &'static str, reason: &str, path: &str) {
    if let Ok(mut w) = WALLPAPER.lock() {
        *w = (state, reason.to_string(), path.to_string());
    }
}

enum Command {
    Reload,
    Click(String),
    Event(&'static str, crate::api::Row),
    /// A watched command's run printed lines (waiting in its queue).
    Lines(u64),
    /// A watched command's run ended, and how.
    Ended(u64, String),
    /// End the session (state written, children stopped), then answer.
    Stop(mpsc::SyncSender<()>),
}

static COMMANDS: OnceLock<Mutex<mpsc::Sender<Command>>> = OnceLock::new();

fn send(c: Command) {
    if let Some(tx) = COMMANDS.get()
        && let Ok(tx) = tx.lock()
    {
        let _ = tx.send(c);
    }
}

/// Re-read init.lua.
pub fn reload() {
    send(Command::Reload);
}

/// The shell is stopping: the scripts' kept state is written and their watched commands
/// stopped, waited for at most 3 s.
pub fn stop() {
    let (tx, rx) = mpsc::sync_channel(1);
    send(Command::Stop(tx));
    let _ = rx.recv_timeout(Duration::from_secs(3));
}

/// Scripts turned off, and why (Settings › Plugins says it on the script's row).
static OFF: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());

/// Why the script `id` ("init.lua", or a plugin's) is turned off, if it is.
pub fn off(id: &str) -> Option<String> {
    OFF.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .iter()
        .find(|(i, _)| i == id)
        .map(|(_, why)| why.clone())
}

/// The plugin notices said at the last load (plugin.toml's mistakes, settings it can't take):
/// each is said once, not again on every reload.
static NOTICES: Mutex<Vec<String>> = Mutex::new(Vec::new());

static HEALTH: Mutex<Vec<session::Row>> = Mutex::new(Vec::new());

/// The Lua layer's part of `kestrel health`: a row for init.lua, each plugin and each watched
/// command (its state, restarts and last error); empty with no scripts. Ends with a blank line.
pub fn health() -> String {
    let rows = HEALTH
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .clone();
    if rows.is_empty() {
        return String::new();
    }
    let width = rows.iter().map(|r| r.name.len()).max().unwrap_or(0).max(7);
    let mut s = format!(
        "{:width$}  {:10}  {:>8}  last error\n",
        "lua", "state", "restarts"
    );
    for r in &rows {
        let error = r.error.as_ref().map_or_else(String::new, |(why, at)| {
            let at: chrono::DateTime<chrono::Local> = (*at).into();
            format!("{} {why}", at.format("%H:%M:%S"))
        });
        let line = format!(
            "{:width$}  {:10}  {:>8}  {error}",
            r.name, r.state, r.restarts
        );
        s.push_str(line.trim_end());
        s.push('\n');
    }
    s.push('\n');
    s
}

/// Something happened that scripts listen to (`kestrel.on(name, fn)`); `fields` become the
/// table the handler receives. Sent only by `api::emit`, and only for what a handler is
/// defined for (`api::event::Hub::lua_listens`).
pub fn event(name: &'static str, fields: crate::api::Row) {
    send(Command::Event(name, fields));
}

/// A widget was clicked.
pub fn click(name: &str) {
    send(Command::Click(name.to_string()));
}

pub fn path() -> PathBuf {
    crate::config::path().with_file_name("init.lua")
}

/// A file Settings just made (`Message::OpenFile`): a new init.lua gets a `.luarc.json`
/// beside it, so an editor with lua-language-server knows kestrel's API (`defs`). One that is
/// there is never touched.
pub fn made(file: &Path) {
    if file != path() {
        return;
    }
    let luarc = file.with_file_name(".luarc.json");
    let written = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&luarc)
        .and_then(|mut f| std::io::Write::write_all(&mut f, defs::LUARC.as_bytes()));
    if let Err(e) = written
        && e.kind() != std::io::ErrorKind::AlreadyExists
    {
        log::warn!("lua: {}: {e}", luarc.display());
    }
}

/// The Lua layer's events. Starts the script thread; there is one per process.
pub fn stream() -> impl Stream<Item = Event> {
    crate::services::stream::channel(32, async |mut out| {
        let (tx, rx) = mpsc::channel();
        let (etx, mut erx) = futures::channel::mpsc::unbounded();
        if COMMANDS.set(Mutex::new(tx.clone())).is_err() {
            // A second subscription: hand the thread over to the new sender.
            if let Some(m) = COMMANDS.get()
                && let Ok(mut g) = m.lock()
            {
                *g = tx;
            }
        }
        let spawned = std::thread::Builder::new()
            .name("kestrel-lua".into())
            .spawn(move || {
                let emit = move |e: Event| {
                    let _ = etx.unbounded_send(e);
                };
                let fail = emit.clone();
                if std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| run(&rx, &emit)))
                    .is_err()
                {
                    fail(Event::Error(
                        "the Lua layer stopped after an internal error".into(),
                    ));
                }
            });
        if let Err(e) = spawned {
            log::warn!("lua: starting the script thread: {e}");
            return;
        }
        use futures::StreamExt;
        while let Some(e) = erx.next().await {
            if out.send(e).await.is_err() {
                break;
            }
        }
    })
}

/// `s`, at most `n` characters (an ellipsis for the rest).
fn cut(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        s.chars().take(n - 1).chain(['…']).collect()
    }
}

/// `kestrel.call`'s arguments as one command line: the line itself, its words one by one, or
/// the verb and a table of its arguments by their registry names (a flag's `true` its word).
fn command_line(first: &str, rest: &[Value]) -> Result<String, String> {
    let mut line = first.trim().to_string();
    let word = |v: &Value| -> Result<String, String> {
        match v {
            Value::String(s) => Ok(s.to_string_lossy()),
            Value::Integer(i) => Ok(i.to_string()),
            Value::Number(n) => Ok(manifest::figure(*n)),
            Value::Boolean(b) => Ok(b.to_string()),
            other => Err(format!(
                "kestrel.call: a {} is not a word of a command",
                other.type_name()
            )),
        }
    };
    if let [Value::Table(t)] = rest {
        let verb = line.split_whitespace().next().unwrap_or_default();
        let Some(v) = crate::api::VERBS.iter().find(|v| v.name == verb) else {
            return Ok(line);
        };
        for a in v.args {
            let x: Value = t.get(a.name).map_err(|e| short(&e))?;
            match x {
                Value::Nil | Value::Boolean(false) => {}
                Value::Boolean(true) if a.ty.name() == "flag" => {
                    line.push(' ');
                    line.push_str(&a.ty.values().concat());
                }
                x => {
                    line.push(' ');
                    line.push_str(&word(&x)?);
                }
            }
        }
        return Ok(line);
    }
    for v in rest {
        line.push(' ');
        line.push_str(&word(v)?);
    }
    Ok(line)
}

/// `sh -c cmd` in a process group of its own, its standard output piped.
fn spawn(cmd: &str) -> std::io::Result<(std::process::Child, std::process::ChildStdout)> {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};
    let mut child = Command::new("sh")
        .args(["-c", cmd])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .spawn()?;
    match child.stdout.take() {
        Some(out) => Ok((child, out)),
        None => {
            let _ = child.kill();
            let _ = child.wait();
            Err(std::io::Error::other("no output pipe"))
        }
    }
}

/// A watched run's reader: each line (cut at `LINE_MAX`) queued for the script's thread (woken
/// when the queue was empty, the oldest dropped past `WATCH_QUEUE`); at the end of its output,
/// its end waited for (without reaping, so its group stays its own), then reaped and told.
fn watch_reader(
    out: std::process::ChildStdout,
    q: &Mutex<VecDeque<String>>,
    run: u64,
    child: &Mutex<Option<std::process::Child>>,
    pid: i32,
) {
    use std::io::{BufRead, Read};
    let mut r = std::io::BufReader::new(out);
    let mut buf = Vec::new();
    loop {
        buf.clear();
        match (&mut r).take(LINE_MAX).read_until(b'\n', &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while buf.last().is_some_and(|b| *b == b'\n' || *b == b'\r') {
                    buf.pop();
                }
                let line = String::from_utf8_lossy(&buf).into_owned();
                let wake = {
                    let mut q = q.lock().unwrap_or_else(PoisonError::into_inner);
                    let was_empty = q.is_empty();
                    if q.len() >= WATCH_QUEUE {
                        q.pop_front();
                    }
                    q.push_back(line);
                    was_empty
                };
                if wake {
                    send(Command::Lines(run));
                }
            }
        }
    }
    drop(r);
    // Its end (it may go on after closing its output), not yet reaped.
    loop {
        // SAFETY: a zeroed siginfo to write into, for this child's pid.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let r = unsafe {
            libc::waitid(
                libc::P_PID,
                pid as libc::id_t,
                &raw mut info,
                libc::WEXITED | libc::WNOWAIT,
            )
        };
        if r == 0 || std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            break;
        }
    }
    let status = child
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .take()
        .map(|mut c| c.wait());
    let how = match status {
        Some(Ok(s)) => match (s.code(), std::os::unix::process::ExitStatusExt::signal(&s)) {
            (Some(0), _) => "ended".to_string(),
            (Some(c), _) => format!("ended with exit status {c}"),
            (None, Some(sig)) => format!("was stopped by signal {sig}"),
            (None, None) => "ended".to_string(),
        },
        Some(Err(e)) => format!("ended ({e})"),
        None => "ended".to_string(),
    };
    send(Command::Ended(run, how));
}

/// An update's return value as a chip: a table, a plain string, or nil.
fn chip(v: Value) -> mlua::Result<Option<Chip>> {
    Ok(match v {
        Value::Nil => None,
        Value::String(s) => Some(Chip {
            text: s.to_string_lossy(),
            icon: None,
        }),
        Value::Table(t) => Some(Chip {
            text: t.get::<Option<String>>("text")?.unwrap_or_default(),
            icon: t.get("icon")?,
        }),
        other => {
            return Err(mlua::Error::runtime(format!(
                "update returned a {}; return a table, a string or nil",
                other.type_name()
            )));
        }
    })
}

/// A plugin ready to load: its script and its settings resolved (`manifest::resolve`).
#[derive(Debug)]
struct Plugin {
    id: String,
    dir: PathBuf,
    main: String,
    settings: toml::Table,
    /// Its settings' values that are none of theirs (said as it loads).
    mistakes: Vec<String>,
}

/// An installed plugin as Settings shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Installed {
    pub id: String,
    pub name: String,
    pub description: String,
    /// Not switched off in config.toml.
    pub on: bool,
    /// What it declares, to show as rows.
    pub settings: Vec<Setting>,
    /// Why it does not run: its plugin.toml's mistake, the API level it needs, or why it was
    /// turned off.
    pub why: Option<String>,
    /// A plugin (false: init.lua itself).
    pub plugin: bool,
}

/// init.lua (when there is one), then every plugin folder in name order: what Settings ›
/// Plugins lists, each with why it does not run.
pub fn installed() -> Vec<Installed> {
    let overrides = crate::config::load().plugins;
    let mut out: Vec<Installed> = folders()
        .into_iter()
        // A folder without a plugin.toml is not a plugin.
        .filter(|(_, dir)| dir.join("plugin.toml").exists())
        .map(|(id, dir)| {
            let on = overrides.get(&id).is_none_or(|u| u.enabled);
            match manifest::read(&dir, &id) {
                Ok(m) => Installed {
                    why: too_new(&m).or_else(|| off(&id).map(|w| format!("Turned off: {w}"))),
                    name: m.name,
                    description: m.description,
                    settings: m.settings,
                    on,
                    id,
                    plugin: true,
                },
                Err(why) => Installed {
                    name: id.clone(),
                    description: String::new(),
                    settings: Vec::new(),
                    on,
                    why: Some(why),
                    id,
                    plugin: true,
                },
            }
        })
        .collect();
    out.sort_by_key(|p| p.name.to_lowercase());
    if path().exists() {
        let id = "init.lua".to_string();
        out.insert(
            0,
            Installed {
                why: off(&id).map(|w| format!("Turned off: {w}")),
                name: id.clone(),
                description: String::new(),
                on: true,
                settings: Vec::new(),
                id,
                plugin: false,
            },
        );
    }
    out
}

/// The headless shots of Settings › Plugins: init.lua turned off, a plugin with a setting of
/// every kind, one whose plugin.toml can't be used.
#[cfg(any(test, feature = "testing"))]
pub fn sample_installed() -> Vec<Installed> {
    let m = manifest::parse(
        r##"name = "Disk"
description = "Free space on a drive"
[settings.path]
type = "path"
label = "Drive"
default = "/"
[settings.every]
type = "number"
label = "Update every"
description = "Seconds between readings"
default = 30
min = 5
max = 600
step = 5
[settings.show]
type = "choice"
label = "Show"
options = [{ value = "used", label = "Used" }, { value = "free", label = "Free" }]
[settings.warn]
type = "switch"
label = "Warn when nearly full"
default = true
[settings.tint]
type = "colour"
label = "Warning colour"
default = "#e0a040"
"##,
        Path::new("/plugins/disk"),
        "disk",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    vec![
        Installed {
            id: "init.lua".into(),
            name: "init.lua".into(),
            description: String::new(),
            on: true,
            settings: Vec::new(),
            why: Some(
                "Turned off: it went over its budget 3 times in a row (last: used more than \
                 50 ms of processor time)"
                    .into(),
            ),
            plugin: false,
        },
        Installed {
            id: m.id,
            name: m.name,
            description: m.description,
            on: true,
            settings: m.settings,
            why: None,
            plugin: true,
        },
        Installed {
            id: "weather".into(),
            name: "weather".into(),
            description: String::new(),
            on: true,
            settings: Vec::new(),
            why: Some(
                "plugin.toml: setting “units”: type “slider” is none of switch, choice, number, \
                 string, path, colour"
                    .into(),
            ),
            plugin: true,
        },
    ]
}

pub fn plugins_dir() -> PathBuf {
    crate::config::path().with_file_name("plugins")
}

/// Every folder in the plugins folder (id, path), by id.
fn folders() -> Vec<(String, PathBuf)> {
    let mut v: Vec<(String, PathBuf)> = std::fs::read_dir(plugins_dir())
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().into_owned(), e.path()))
        .collect();
    v.sort();
    v
}

/// Why plugin `m` can't run on this kestrel: it needs a newer API level.
fn too_new(m: &manifest::Manifest) -> Option<String> {
    (m.api > crate::api::LEVEL).then(|| {
        format!(
            "It needs kestrel’s API level {}; this kestrel has {}",
            m.api,
            crate::api::LEVEL
        )
    })
}

/// The installed plugins that are on, in id order, with their settings resolved; and why
/// each that can't load (its plugin.toml, the level it needs) is left out.
fn plugins() -> (Vec<Plugin>, Vec<String>) {
    let overrides = crate::config::load().plugins;
    let mut out = Vec::new();
    let mut refused = Vec::new();
    for (id, dir) in folders() {
        let user = overrides.get(&id);
        if user.is_some_and(|u| !u.enabled) {
            continue;
        }
        let m = match manifest::read(&dir, &id) {
            Ok(m) => m,
            // A folder without a plugin.toml is not a plugin (nothing to say).
            Err(_) if !dir.join("plugin.toml").exists() => continue,
            Err(why) => {
                refused.push(format!("plugin {id}: {why}"));
                continue;
            }
        };
        if let Some(why) = too_new(&m) {
            refused.push(format!("plugin {id}: {why}"));
            continue;
        }
        let (settings, mistakes) = manifest::resolve(&m, user);
        out.push(Plugin {
            id,
            dir,
            main: m.main,
            settings,
            mistakes,
        });
    }
    (out, refused)
}

/// A kept state's file: its table (none there: empty), or why it can't be read.
fn read_state(file: &Path) -> Result<toml::Table, String> {
    match std::fs::read_to_string(file) {
        Ok(text) => text.parse().map_err(|e: toml::de::Error| {
            format!(
                "{} does not read ({})",
                file.display(),
                e.to_string().lines().next().unwrap_or_default()
            )
        }),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(toml::Table::new()),
        Err(e) => Err(format!("{}: {e}", file.display())),
    }
}

/// A kept state as its file's text (empty: nothing kept).
fn state_text(t: &toml::Table) -> String {
    if t.is_empty() {
        String::new()
    } else {
        toml::to_string(t).unwrap_or_default()
    }
}

/// A Lua table as TOML: a sequence (1…n) an array, string keys a table; words, numbers and
/// true/false as themselves. Anything else (a function, a mixed table) is why it can't be.
fn lua_table_to_toml(t: &Table, depth: usize) -> Result<toml::Table, String> {
    match lua_to_toml(&Value::Table(t.clone()), depth)? {
        toml::Value::Table(t) => Ok(t),
        toml::Value::Array(a) if a.is_empty() => Ok(toml::Table::new()),
        _ => Err("it is a list; a table of names is kept".into()),
    }
}

fn lua_to_toml(v: &Value, depth: usize) -> Result<toml::Value, String> {
    if depth > 32 {
        return Err("its tables nest more than 32 deep".into());
    }
    Ok(match v {
        Value::Boolean(b) => toml::Value::Boolean(*b),
        Value::Integer(i) => toml::Value::Integer(*i),
        Value::Number(n) => toml::Value::Float(*n),
        Value::String(s) => toml::Value::String(s.to_string_lossy()),
        Value::Table(t) => {
            let n = t.raw_len();
            let pairs: Vec<(Value, Value)> = t
                .pairs::<Value, Value>()
                .collect::<mlua::Result<_>>()
                .map_err(|e| short(&e))?;
            let sequence = n > 0
                && pairs.len() == n
                && pairs
                    .iter()
                    .all(|(k, _)| matches!(k, Value::Integer(i) if *i >= 1 && *i as usize <= n));
            if sequence {
                let mut a = Vec::with_capacity(n);
                for i in 1..=n {
                    a.push(lua_to_toml(
                        &t.raw_get::<Value>(i).map_err(|e| short(&e))?,
                        depth + 1,
                    )?);
                }
                toml::Value::Array(a)
            } else {
                let mut out = toml::Table::new();
                for (k, v) in pairs {
                    let Value::String(k) = k else {
                        return Err(format!("a table mixes a {} key with names", k.type_name()));
                    };
                    out.insert(k.to_string_lossy(), lua_to_toml(&v, depth + 1)?);
                }
                toml::Value::Table(out)
            }
        }
        other => return Err(format!("a {} can't be kept", other.type_name())),
    })
}

fn toml_to_lua(lua: &Lua, v: &toml::Value) -> mlua::Result<Value> {
    Ok(match v {
        toml::Value::String(s) => Value::String(lua.create_string(s)?),
        toml::Value::Integer(i) => Value::Integer(*i),
        toml::Value::Float(f) => Value::Number(*f),
        toml::Value::Boolean(b) => Value::Boolean(*b),
        toml::Value::Datetime(d) => Value::String(lua.create_string(d.to_string())?),
        toml::Value::Array(a) => {
            let t = lua.create_table()?;
            for (i, x) in a.iter().enumerate() {
                t.set(i + 1, toml_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
        toml::Value::Table(m) => {
            let t = lua.create_table()?;
            for (k, x) in m {
                t.set(k.as_str(), toml_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
    })
}

/// A row (an event's payload, a read's item) as a table by field name.
fn row_table(lua: &Lua, row: &crate::api::Row) -> mlua::Result<Table> {
    let t = lua.create_table()?;
    for (k, v) in row {
        t.set(*k, json_to_lua(lua, v)?)?;
    }
    Ok(t)
}

fn json_to_lua(lua: &Lua, v: &serde_json::Value) -> mlua::Result<Value> {
    use serde_json::Value as J;
    Ok(match v {
        J::Null => Value::Nil,
        J::Bool(b) => Value::Boolean(*b),
        J::Number(n) => match n.as_i64() {
            Some(i) => Value::Integer(i),
            None => Value::Number(n.as_f64().unwrap_or_default()),
        },
        J::String(s) => Value::String(lua.create_string(s)?),
        J::Array(a) => {
            let t = lua.create_table()?;
            for (i, x) in a.iter().enumerate() {
                t.set(i + 1, json_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
        J::Object(o) => {
            let t = lua.create_table()?;
            for (k, x) in o {
                t.set(k.as_str(), json_to_lua(lua, x)?)?;
            }
            Value::Table(t)
        }
    })
}

/// The first line of an error, which is the useful part of a Lua traceback, in plain words.
fn short(e: &mlua::Error) -> String {
    let s = e.to_string();
    if s.contains("not enough memory") {
        return format!("used more than {} MiB of memory", MEMORY >> 20);
    }
    s.lines()
        .next()
        .unwrap_or_default()
        .trim_start_matches("runtime error: ")
        .to_string()
}

/// Run `cmd` with `sh -c` and return its trimmed output (at most `READ_MAX`); empty on failure
/// or after `READ_LIMIT`. Its output is read as it comes and its end waited for on a pidfd
/// (no polling); past the limit its whole process group is killed.
fn read(cmd: &str) -> String {
    use std::io::Read;
    use std::os::fd::AsRawFd;
    let Ok((mut child, mut out)) = spawn(cmd) else {
        return String::new();
    };
    let pid = child.id() as i32;
    let kill = |child: &mut std::process::Child| {
        // SAFETY: a signal to its own process group; the child is not reaped yet.
        unsafe { libc::kill(-pid, libc::SIGKILL) };
        let _ = child.wait();
        String::new()
    };
    let deadline = Instant::now() + READ_LIMIT;
    // Waits until `fd` is readable, or the deadline: whether it is.
    let ready = |fd: i32| -> bool {
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return false;
            }
            let mut p = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: one valid pollfd.
            let r = unsafe { libc::poll(&raw mut p, 1, left.as_millis().max(1) as i32) };
            match r {
                1.. => return true,
                0 => return false,
                _ if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted => {}
                _ => return false,
            }
        }
    };
    let mut buf = Vec::new();
    let mut chunk = [0u8; 8192];
    loop {
        if !ready(out.as_raw_fd()) {
            return kill(&mut child);
        }
        match out.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                // Past the most kept, the rest is read and let go.
                let room = READ_MAX.saturating_sub(buf.len());
                buf.extend_from_slice(&chunk[..n.min(room)]);
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(_) => return kill(&mut child),
        }
    }
    drop(out);
    // Its end, on a pidfd (it may outlive its output).
    // SAFETY: pidfd_open on our own unreaped child.
    let pidfd = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) } as i32;
    if pidfd < 0 || !ready(pidfd) {
        if pidfd >= 0 {
            // SAFETY: closing the descriptor opened above.
            unsafe { libc::close(pidfd) };
        }
        return kill(&mut child);
    }
    // SAFETY: closing the descriptor opened above.
    unsafe { libc::close(pidfd) };
    let _ = child.wait();
    String::from_utf8_lossy(&buf).trim().to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The shell's tests never see the user's folders: the config crate's paths are its temporary
    /// ones here too (its `test-paths` feature, the shell's dev-dependency), and the plugins'.
    #[test]
    fn tests_never_see_his_folders() {
        let tmp = std::env::temp_dir();
        assert!(crate::config::path().starts_with(&tmp));
        assert!(crate::config::state_dir().starts_with(&tmp));
        assert!(path().starts_with(&tmp));
        assert!(plugins_dir().starts_with(&tmp));
    }
    use serde_json::json;

    #[test]
    fn chip_accepts_tables_strings_and_nil() {
        let lua = Lua::new();
        let t: Value = lua.load("{ text = '42%', icon = 'cpu' }").eval().unwrap();
        assert_eq!(
            chip(t).unwrap(),
            Some(Chip {
                text: "42%".into(),
                icon: Some("cpu".into())
            })
        );
        let s: Value = lua.load("'hi'").eval().unwrap();
        assert_eq!(chip(s).unwrap().unwrap().text, "hi");
        assert_eq!(chip(Value::Nil).unwrap(), None);
        assert!(chip(Value::Integer(3)).is_err());
    }

    #[test]
    fn runaway_scripts_are_stopped() {
        let lua = Lua::new();
        let deadline = Instant::now() + Duration::from_millis(50);
        lua.set_hook(
            HookTriggers::new().every_nth_instruction(10_000),
            move |_, _| {
                if Instant::now() > deadline {
                    Err(mlua::Error::runtime("took longer than a second"))
                } else {
                    Ok(VmState::Continue)
                }
            },
        )
        .unwrap();
        assert!(lua.load("while true do end").exec().is_err());
    }

    #[test]
    fn read_returns_output_and_times_out() {
        assert_eq!(read("echo ' hello '"), "hello");
        let t = Instant::now();
        assert_eq!(read("sleep 5; echo late"), "");
        assert!(t.elapsed() < Duration::from_secs(4));
    }

    type Seen = Rc<RefCell<Vec<Event>>>;

    /// A session running `init`, and what it said.
    fn session(init: &str) -> (Session, Seen) {
        session_with(init, Vec::new())
    }

    fn session_with(init: &str, plugins: Vec<Plugin>) -> (Session, Seen) {
        let seen: Seen = Rc::default();
        let s = seen.clone();
        let emit = move |e: Event| s.borrow_mut().push(e);
        let session = Session::start(&emit, Some(init.to_string()), plugins);
        (session, seen)
    }

    fn emitter(seen: &Seen) -> impl Fn(Event) + Clone + 'static {
        let s = seen.clone();
        move |e: Event| s.borrow_mut().push(e)
    }

    fn errors(seen: &Seen) -> Vec<String> {
        seen.borrow()
            .iter()
            .filter_map(|e| match e {
                Event::Error(m) => Some(m.clone()),
                _ => None,
            })
            .collect()
    }

    fn loaded(seen: &Seen) -> (Bar, Vec<String>) {
        seen.borrow()
            .iter()
            .find_map(|e| match e {
                Event::Loaded { bar, widgets } => Some((bar.clone(), widgets.clone())),
                _ => None,
            })
            .expect("a Loaded event")
    }

    fn chips(seen: &Seen) -> Vec<(String, Option<Chip>)> {
        seen.borrow()
            .iter()
            .filter_map(|e| match e {
                Event::Widget(n, c) => Some((n.clone(), c.clone())),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn the_script_sets_the_bar() {
        let (_, seen) = session(r#"kestrel.bar { style = "pills", right = { "clock", "power" } }"#);
        let (bar, widgets) = loaded(&seen);
        assert_eq!(
            bar,
            Bar {
                style: Some(BarStyle::Bubbles),
                left: None,
                center: None,
                right: Some(vec!["clock".into(), "power".into()]),
            }
        );
        assert!(widgets.is_empty());
        assert!(errors(&seen).is_empty());
    }

    #[test]
    fn a_failing_script_leaves_the_bar_as_configured() {
        let (_, seen) = session(r#"kestrel.bar { left = { "clock" } } error("oops")"#);
        assert_eq!(loaded(&seen).0, Bar::default());
        let e = errors(&seen);
        assert_eq!(e.len(), 1);
        assert!(e[0].contains("oops"), "{e:?}");
    }

    #[test]
    fn an_unknown_bar_style_is_explained() {
        let (_, seen) = session(r#"kestrel.bar { style = "floating" }"#);
        let e = errors(&seen);
        assert!(
            e[0].contains("\"floating\"") && e[0].contains("bubbles"),
            "{e:?}"
        );
        assert_eq!(loaded(&seen).0, Bar::default());
    }

    #[test]
    fn a_script_that_never_ends_is_stopped_and_the_shell_goes_on() {
        let t = Instant::now();
        let (_, seen) = session("while true do end");
        assert!(t.elapsed() < LOAD_BUDGET * 8);
        let e = errors(&seen);
        assert!(e[0].contains("of processor time"), "{e:?}");
        // It still reports in, with nothing from the script.
        assert_eq!(loaded(&seen), (Bar::default(), Vec::new()));
    }

    #[test]
    fn built_in_names_are_not_for_widgets() {
        // The shell hands over the bar's own names (`modules::known`); "clock" is one.
        crate::set_builtin(|name| name == "clock");
        let (_, seen) = session(r#"kestrel.widget("clock", { update = function() end })"#);
        assert!(errors(&seen)[0].contains("built-in module"));
        assert!(loaded(&seen).1.is_empty());
    }

    #[test]
    fn widgets_update_no_faster_than_twice_a_second() {
        let (s, _) = session(
            r#"kestrel.widget("fast", { interval = 0.01, update = function() return "x" end })
               kestrel.widget("slow", { update = function() return "y" end })"#,
        );
        assert_eq!(
            s.reg.borrow().widgets[0].interval,
            Duration::from_millis(500)
        );
        assert_eq!(
            s.reg.borrow().widgets[1].interval,
            Duration::from_secs(10),
            "the default"
        );
    }

    #[test]
    fn scripts_hold_play_and_hear_the_wallpaper() {
        set_wallpaper_status("paused", "game mode", "/w/rain.mp4");
        let (mut s, seen) = session(
            r#"kestrel.wallpaper.pause()
               kestrel.wallpaper.pause(false)
               kestrel.wallpaper.toggle()
               kestrel.wallpaper.play()
               local st = kestrel.wallpaper.status()
               kestrel.notify(st.state, st.reason .. " " .. st.path)
               kestrel.on("wallpaper", function(e) kestrel.notify("heard", e.state .. ":" .. e.reason) end)"#,
        );
        let said: Vec<String> = seen
            .borrow()
            .iter()
            .filter_map(|e| match e {
                Event::Wallpaper(w) => Some(w.word().to_string()),
                Event::Notify(t, b) => Some(format!("{t} {b}")),
                _ => None,
            })
            .collect();
        assert_eq!(
            said,
            [
                "pause",
                "play",
                "toggle",
                "play",
                "paused game mode /w/rain.mp4"
            ]
        );
        assert!(errors(&seen).is_empty(), "{:?}", errors(&seen));
        s.dispatch(
            "wallpaper",
            &vec![
                ("state", json!("failed")),
                ("reason", json!("no VA-API")),
                ("path", json!("/w/rain.mp4")),
            ],
            &emitter(&seen),
        );
        assert!(
            seen.borrow().iter().any(
                |e| matches!(e, Event::Notify(t, b) if t == "heard" && b == "failed:no VA-API")
            )
        );
    }

    #[test]
    fn a_widget_defined_again_replaces_the_first() {
        let (mut s, seen) = session(
            r#"kestrel.widget("w", { update = function() return "one" end })
               kestrel.widget("w", { update = function() return "two" end })"#,
        );
        assert_eq!(loaded(&seen).1, ["w"]);
        s.update_due(&emitter(&seen));
        assert_eq!(
            chips(&seen),
            [(
                "w".to_string(),
                Some(Chip {
                    text: "two".into(),
                    icon: None
                })
            )]
        );
    }

    #[test]
    fn what_an_update_returns_becomes_its_chip() {
        let (mut s, seen) = session(
            r#"kestrel.widget("t", { update = function() return { text = "42%", icon = "cpu" } end })
               kestrel.widget("n", { update = function() return nil end })
               kestrel.widget("none", {})"#,
        );
        s.update_due(&emitter(&seen));
        let c = chips(&seen);
        assert_eq!(c.len(), 2, "a widget without update says nothing: {c:?}");
        assert_eq!(c[0].1.as_ref().map(|c| c.text.as_str()), Some("42%"));
        assert_eq!(c[1], ("n".to_string(), None));
        // Not due again until its interval has passed.
        s.update_due(&emitter(&seen));
        assert_eq!(chips(&seen).len(), 2);
    }

    #[test]
    fn a_failing_widget_is_reported_once_until_it_works_again() {
        let (mut s, seen) = session(
            r#"broken = true
               kestrel.widget("w", { update = function()
                 if broken then error("no data") end
                 return "ok"
               end })"#,
        );
        let emit = emitter(&seen);
        s.update(0, &emit);
        s.update(0, &emit);
        assert_eq!(errors(&seen).len(), 1);
        assert!(errors(&seen)[0].starts_with("widget \"w\":"));
        s.globals().set("broken", false).unwrap();
        s.update(0, &emit);
        assert_eq!(chips(&seen).last().unwrap().1.as_ref().unwrap().text, "ok");
        s.globals().set("broken", true).unwrap();
        s.update(0, &emit);
        assert_eq!(errors(&seen).len(), 2, "failing again is news again");
    }

    #[test]
    fn a_widget_returning_a_number_is_told_what_to_return() {
        let (mut s, seen) = session(r#"kestrel.widget("w", { update = function() return 5 end })"#);
        s.update(0, &emitter(&seen));
        assert!(errors(&seen)[0].contains("return a table, a string or nil"));
    }

    #[test]
    fn a_runaway_update_is_stopped_and_the_next_call_gets_its_own_time() {
        let (mut s, seen) = session(
            r#"spin = true
               kestrel.widget("w", { update = function()
                 while spin do end
                 return "done"
               end })"#,
        );
        let emit = emitter(&seen);
        s.update(0, &emit);
        assert!(errors(&seen)[0].contains("of processor time"));
        s.globals().set("spin", false).unwrap();
        s.update(0, &emit);
        assert_eq!(
            chips(&seen).last().unwrap().1.as_ref().unwrap().text,
            "done"
        );
    }

    #[test]
    fn handlers_get_the_events_fields() {
        let (mut s, seen) = session(
            r#"got = nil
               kestrel.on("notification", function(t) got = t.app .. ":" .. t.summary end)
               kestrel.on("battery", function(t) pct = t.percent end)"#,
        );
        let emit = emitter(&seen);
        s.dispatch(
            "notification",
            &vec![("app", json!("Mail")), ("summary", json!("Hi"))],
            &emit,
        );
        s.dispatch("battery", &vec![("percent", json!(41))], &emit);
        let g = s.globals();
        assert_eq!(g.get::<String>("got").unwrap(), "Mail:Hi");
        assert_eq!(g.get::<f64>("pct").unwrap(), 41.0);
        assert!(errors(&seen).is_empty());
    }

    #[test]
    fn only_known_events_can_be_listened_to() {
        let (_, seen) = session(r#"kestrel.on("keypress", function() end)"#);
        let e = errors(&seen);
        assert!(e[0].contains("no event \"keypress\""), "{e:?}");
        assert!(e[0].contains("workspace"), "the events are listed: {e:?}");
    }

    #[test]
    fn every_event_in_the_registry_can_be_listened_to() {
        for k in crate::api::Kind::all() {
            let (_, seen) = session(&format!("kestrel.on({:?}, function() end)", k.name()));
            assert!(
                errors(&seen).is_empty(),
                "{}: {:?}",
                k.name(),
                errors(&seen)
            );
        }
    }

    #[test]
    fn scripts_read_the_registrys_reads() {
        // The shell's side: the read's rows, answered on the script's sender.
        let seen: Seen = Rc::default();
        let s = seen.clone();
        let emit = move |e: Event| match e {
            Event::Query(q, _, reply) => {
                let _ = reply.send(vec![vec![
                    ("address", json!("0xa")),
                    ("class", json!(q.name())),
                    ("pid", json!(7)),
                ]]);
            }
            e => s.borrow_mut().push(e),
        };
        let session = Session::start(
            &emit,
            Some(
                r#"local w = kestrel.query("windows")
                   got = #w .. " " .. w[1].class .. " " .. w[1].pid
                   ok, why = pcall(kestrel.query, "passwords")
                   why = tostring(why)"#
                    .into(),
            ),
            Vec::new(),
        );
        let g = session.globals();
        assert_eq!(g.get::<String>("got").unwrap(), "1 windows 7");
        assert!(!g.get::<bool>("ok").unwrap());
        assert!(
            g.get::<String>("why")
                .unwrap()
                .contains("no read \"passwords\"")
        );
        assert!(errors(&seen).is_empty());
    }

    #[test]
    fn a_failing_handler_is_reported_once_and_the_others_still_run() {
        let (mut s, seen) = session(
            r#"n = 0
               kestrel.on("media", function() error("bad") end)
               kestrel.on("media", function() n = n + 1 end)"#,
        );
        let emit = emitter(&seen);
        for _ in 0..3 {
            s.dispatch("media", &vec![("playing", json!(true))], &emit);
        }
        assert_eq!(errors(&seen).len(), 1);
        assert!(errors(&seen)[0].starts_with("kestrel.on(\"media\")"));
        assert_eq!(s.globals().get::<i64>("n").unwrap(), 3);
    }

    #[test]
    fn a_click_runs_its_command_or_function_and_updates_the_widget() {
        let (mut s, seen) = session(
            r#"clicks = 0
               kestrel.widget("cmd", { click = "kitty -e btop", update = function() return "c" end })
               kestrel.widget("fn", {
                 click = function() clicks = clicks + 1 end,
                 update = function() return tostring(clicks) end,
               })"#,
        );
        let emit = emitter(&seen);
        s.click("cmd", &emit);
        assert!(
            seen.borrow()
                .iter()
                .any(|e| matches!(e, Event::Exec(c) if c == "kitty -e btop"))
        );
        s.click("fn", &emit);
        assert_eq!(s.globals().get::<i64>("clicks").unwrap(), 1);
        assert_eq!(chips(&seen).last().unwrap().1.as_ref().unwrap().text, "1");
        // A widget that is not there: nothing.
        let before = seen.borrow().len();
        s.click("gone", &emit);
        assert_eq!(seen.borrow().len(), before);
    }

    #[test]
    fn the_scripts_messages_reach_the_shell() {
        let (_, seen) = session(
            r#"kestrel.notify("Title")
               kestrel.notify("T2", "body")
               kestrel.island { icon = "cpu", title = "Hot" }
               kestrel.exec("kitty")"#,
        );
        let seen = seen.borrow();
        assert!(matches!(&seen[0], Event::Notify(t, b) if t == "Title" && b.is_empty()));
        assert!(matches!(&seen[1], Event::Notify(t, b) if t == "T2" && b == "body"));
        assert!(
            matches!(&seen[2], Event::Island(Some(i), t, d) if i == "cpu" && t == "Hot" && d.is_empty())
        );
        assert!(matches!(&seen[3], Event::Exec(c) if c == "kitty"));
    }

    /// A plugin in a folder of its own under the temporary directory (removed by the caller).
    fn plugin(id: &str, source: &str, settings: &str) -> Plugin {
        let dir =
            std::env::temp_dir().join(format!("kestrel-lua-test-{}-{id}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("main.lua"), source).unwrap();
        Plugin {
            id: id.into(),
            dir,
            main: "main.lua".into(),
            settings: settings.parse().unwrap(),
            mistakes: Vec::new(),
        }
    }

    #[test]
    fn plugins_keep_their_globals_to_themselves() {
        let a = plugin(
            "a",
            r#"mine = config.path .. #config.list
               kestrel.widget("a-w", { update = function() return mine end })"#,
            "path = \"/\"\nlist = [1, 2, 3]\n[nested]\nx = true",
        );
        let b = plugin(
            "b",
            r#"if mine ~= nil then error("saw a's global") end"#,
            "",
        );
        let dirs = [a.dir.clone(), b.dir.clone()];
        let (mut s, seen) = session_with("", vec![a, b]);
        for d in dirs {
            let _ = std::fs::remove_dir_all(d);
        }
        assert!(errors(&seen).is_empty(), "{:?}", errors(&seen));
        assert!(s.globals().get::<Value>("mine").unwrap().is_nil());
        s.update_due(&emitter(&seen));
        assert_eq!(chips(&seen)[0].1.as_ref().unwrap().text, "/3");
    }

    #[test]
    fn a_broken_plugin_is_named_and_the_rest_still_load() {
        let bad = plugin("bad", "this is not lua", "");
        let good = plugin("good", r#"kestrel.widget("g", {})"#, "");
        let missing = Plugin {
            main: "absent.lua".into(),
            ..plugin("missing", "", "")
        };
        let dirs = [bad.dir.clone(), good.dir.clone(), missing.dir.clone()];
        let (_, seen) = session_with("", vec![bad, missing, good]);
        for d in dirs {
            let _ = std::fs::remove_dir_all(d);
        }
        let e = errors(&seen);
        assert_eq!(e.len(), 2, "{e:?}");
        assert!(e[0].starts_with("plugin bad:"));
        assert!(e[1].starts_with("plugin missing: absent.lua"));
        assert_eq!(loaded(&seen).1, ["g"]);
    }

    #[test]
    fn a_bar_replaces_only_the_sections_it_names() {
        let mut b = crate::config::BarConfig::default();
        let before = b.clone();
        Bar {
            center: Some(vec!["clock".into()]),
            ..Bar::default()
        }
        .apply(&mut b);
        assert_eq!(b.center, ["clock"]);
        assert_eq!(
            (b.left, b.right, b.style),
            (before.left, before.right, before.style)
        );
    }

    #[test]
    fn errors_are_cut_to_their_first_line() {
        let e = mlua::Error::runtime("bad thing\nstack traceback:\n  [C]: in ?");
        assert_eq!(short(&e), "bad thing");
    }

    /// The user's init.lua's shape (every example its comments give, as code) loads with no error:
    /// the API it uses stays as it was.
    #[test]
    fn his_init_lua_keeps_working() {
        let (mut s, seen) = session(
            r#"-- kestrel's Lua layer.
               kestrel.bar { style = "full", right = { "disk", "tray", "network", "volume", "battery", "power" } }
               kestrel.bar { style = "pills" }
               kestrel.widget("disk", {
                 interval = 30,
                 update = function()
                   return { icon = "hard-drive", text = kestrel.read("echo 41%") }
                 end,
                 click = "kitty -e btop",
               })
               kestrel.on("device", function(e)
                 if e.connected then kestrel.island{ icon = "headphones", title = e.name, detail = "Ready" } end
               end)
               for _, ev in ipairs({ "workspace", "window", "notification", "media", "power", "battery" }) do
                 kestrel.on(ev, function(e) end)
               end
               kestrel.exec("true") kestrel.notify("t", "b")"#,
        );
        assert!(errors(&seen).is_empty(), "{:?}", errors(&seen));
        let (bar, widgets) = loaded(&seen);
        assert_eq!(bar.style, Some(BarStyle::Bubbles));
        assert_eq!(widgets, ["disk"]);
        s.update_due(&emitter(&seen));
        assert_eq!(chips(&seen)[0].1.as_ref().unwrap().text, "41%");
        s.dispatch(
            "device",
            &vec![("name", json!("Buds")), ("connected", json!(true))],
            &emitter(&seen),
        );
        assert!(seen.borrow().iter().any(|e| matches!(e, Event::Island(..))));
    }

    /// Every name `defs::API` lists is in a script's `kestrel` table, and nothing else is:
    /// kestrel.d.lua and `--api-info` can't drift from what scripts are given.
    #[test]
    fn the_api_list_is_what_scripts_get() {
        let (s, _) = session("");
        let k = s.owners[0].api.clone().unwrap();
        let mut got = Vec::new();
        for pair in k.pairs::<String, Value>() {
            let (name, v) = pair.unwrap();
            // A table of functions is only its functions; `widget` is also called, `state`
            // is a value.
            if !matches!(v, Value::Table(_)) || name == "widget" || name == "state" {
                got.push(name.clone());
            }
            if let Value::Table(t) = v
                && name != "state"
            {
                for p in t.pairs::<String, Value>() {
                    got.push(format!("{name}.{}", p.unwrap().0));
                }
            }
        }
        got.sort();
        let mut listed: Vec<String> = defs::API.iter().map(|f| f.name.to_string()).collect();
        listed.sort();
        assert_eq!(got, listed);
    }

    /// A mistake is said once and the script goes on; a script that keeps going over its
    /// budget is turned off with why, its widgets shown as unavailable.
    #[test]
    fn only_a_script_over_budget_again_and_again_is_turned_off() {
        let (mut s, seen) = session(
            r#"kestrel.widget("w", { update = function() error("no data") end })
               kestrel.widget("spin", { update = function() while true do end end })"#,
        );
        let emit = emitter(&seen);
        for _ in 0..PER_MINUTE * 2 {
            s.update(0, &emit);
        }
        assert!(s.owners[0].off.is_none(), "a mistake does not turn it off");
        assert_eq!(errors(&seen).len(), 1, "said once: {:?}", errors(&seen));
        for _ in 0..IN_A_ROW {
            s.update(1, &emit);
        }
        assert!(s.owners[0].off.is_some());
        assert!(
            errors(&seen)
                .iter()
                .any(|e| e.starts_with("init.lua is turned off") && e.contains(OVER)),
            "{:?}",
            errors(&seen)
        );
        let unavailable = Some(Chip {
            text: String::new(),
            icon: Some(UNAVAILABLE.into()),
        });
        assert_eq!(chips(&seen).last().map(|c| &c.1), Some(&unavailable));
    }
}
