//! Coding agents running on this computer (Claude Code sessions, and any agent whose hooks call
//! `kestrel agent event`): which run, in which folder, and whether each is working, waiting
//! for the user, done or failed. kestrel never talks to a model; it only shows and routes the
//! agents already in use.
//!
//! Two sources, merged into one snapshot:
//! - Claude Code's own session files, `<folder>/sessions/<pid>.json` (pid, sessionId, cwd,
//!   name, status, statusUpdatedAt, and waitingFor while it waits) in every Claude Code folder
//!   (`config_dirs`: each `~/.claude*` and `$CLAUDE_CONFIG_DIR`, as Claude Code runs under more
//!   than one), read again when inotify reports a change in one. Each session's process is
//!   followed with a pidfd, so a session whose process ends leaves the snapshot at once, even
//!   when its file stays behind (a crash). These files are what `claude agents --json`, Claude
//!   Code's supported view of its sessions, reads too (its entries' `status` and `waitingFor`
//!   are the file's own, read in its 2.1.332 binary), so they are read here directly: running it
//!   would add a process and nothing else.
//! - Events from the agents' hooks (`kestrel agent event`, `push`): they say what the files do
//!   not (waiting for permission, failed) and carry agents that write no files. An event only
//!   means "this is newer": the snapshot takes, per session, the newer of the file's status
//!   and the last event.
//! - Each Claude Code session's transcript, `<folder>/projects/<project>/<session>.jsonl`, read
//!   from its end: its title (the one Claude gives the terminal), its last tool call and what
//!   it was given ("Bash: make install"), and its own background agents, each with a
//!   transcript of its own under `<session>/subagents/` (`agent-<id>.jsonl`, and a
//!   `.meta.json` saying what it was asked to do). No hook is needed for any of it.
//! - Each Claude Code session's statusline (`kestrel agent status` as its `statusLine.command`,
//!   `push_usage`): its context used and its account's plan limits (5-hour and 7-day), pushed
//!   by Claude Code on each answer. Kept per session, the account's newest figures given to each
//!   of its sessions (`details`); a window leaves at its reset. Nothing is asked of any server.
//!
//! - herdr's agents (`herdr::agent_stream`, its event subscription): any agent in a herdr pane
//!   is a session of its own (`herdr:<pane>`), unless a session above already shows it (it
//!   runs in that pane, or told herdr its session id), so none is shown twice.
//!
//! No polling: the stream sleeps until a file changes, an event arrives or a process ends.
//! Transcripts grow with every message, so their changes are read at most once a second.

use futures::{SinkExt, Stream, StreamExt};
use serde::Deserialize;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

mod herdr;
mod projects;
mod transcripts;
mod usage;
pub use herdr::*;
pub use projects::*;
pub use transcripts::*;
pub use usage::*;

/// A session's id as its agent names it (Claude Code: a UUID).
pub type SessionId = String;

/// What a session is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Status {
    Working,
    /// Waiting for the user (a question, a permission, input).
    Waiting,
    Done,
    Failed,
}

impl Status {
    /// Its words in a tooltip or a notification.
    pub fn label(self) -> &'static str {
        match self {
            Status::Working => "Working",
            Status::Waiting => "Needs you",
            Status::Done => "Done",
            Status::Failed => "Failed",
        }
    }

    /// Its name for scripts (`kestrel q agents`): working, waiting, done or failed.
    pub fn name(self) -> &'static str {
        match self {
            Status::Working => "working",
            Status::Waiting => "waiting",
            Status::Done => "done",
            Status::Failed => "failed",
        }
    }

    /// Claude Code's `status` field: "busy" is working; anything naming a wait (a permission,
    /// input) is waiting; the rest ("idle") is done.
    fn from_file(s: &str) -> Status {
        let s = s.to_ascii_lowercase();
        if s == "busy" || s == "working" || s == "running" {
            Status::Working
        } else if s.contains("wait") || s.contains("permission") || s.contains("input") {
            Status::Waiting
        } else if s.contains("fail") || s.contains("error") {
            Status::Failed
        } else {
            Status::Done
        }
    }
}

/// One running session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Session {
    pub id: SessionId,
    /// The agent's process (0: not known).
    pub pid: u32,
    /// The folder it works in.
    pub cwd: PathBuf,
    /// Its name ("kestrel-2e"); empty when it has none.
    pub name: String,
    pub status: Status,
    /// When it entered that status.
    pub since: SystemTime,
    /// What it last said (a hook's message: "Claude needs your permission to use Bash").
    pub message: String,
    /// The tool it is on, when a hook said.
    pub tool: String,
    /// Its process and that process's parents, nearest first (which window it runs in: the
    /// terminal's process is one of them).
    pub parents: Vec<u32>,
    /// The herdr pane it runs in (`HERDR_PANE_ID` in its environment), if any.
    pub herdr_pane: Option<String>,
    /// Its title as Claude Code shows it and sets its terminal's title to (the transcript's
    /// own title, else its name); empty when it has none yet.
    pub title: String,
    /// Its last tool call, from its transcript.
    pub activity: Option<Activity>,
    /// Its own background agents still at work, oldest first.
    pub agents: Vec<SubAgent>,
}

/// A tool call: the tool, what it was given in a few words, and when.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Activity {
    pub tool: String,
    /// The command, file name, pattern, address or task ("make install", "agents.rs").
    pub detail: String,
    pub at: SystemTime,
}

/// A background agent a session started (Claude Code's Agent tool), while it works.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SubAgent {
    pub id: String,
    /// What it was asked to do, in a few words ("Agents bubble + panel designs").
    pub description: String,
    /// Its kind ("general-purpose", "Explore").
    pub kind: String,
    /// When it started.
    pub since: SystemTime,
    pub activity: Option<Activity>,
}

impl Session {
    /// What it is called: its title, else its name, else its project's.
    pub fn label(&self) -> String {
        if !self.title.is_empty() {
            self.title.clone()
        } else if !self.name.is_empty() {
            self.name.clone()
        } else {
            self.project()
        }
    }

    /// The project's name: the last part of its folder.
    pub fn project(&self) -> String {
        self.cwd
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.cwd.to_string_lossy().into_owned())
    }
}

/// What a hook says (`kestrel agent event <json>`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EventKind {
    Working,
    Waiting,
    Done,
    Failed,
    /// The session is over.
    Ended,
}

/// One hook event, as `kestrel agent event` sends it.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
pub struct Event {
    #[serde(alias = "session_id", alias = "sessionId")]
    pub session: SessionId,
    #[serde(default)]
    pub pid: Option<u32>,
    #[serde(default)]
    pub cwd: Option<String>,
    pub kind: EventKind,
    #[serde(default)]
    pub message: String,
    #[serde(default, alias = "tool_name")]
    pub tool: String,
    /// Which agent it is ("claude", "codex"…); empty when it did not say.
    #[serde(default)]
    pub agent: String,
    /// What its turn ended with, on `done` (Claude Code's Stop hook: `last_assistant_message`),
    /// cut to `SUMMARY_CHARS`.
    #[serde(default, alias = "last_assistant_message")]
    pub summary: String,
}

impl EventKind {
    /// Its name in an event's JSON.
    pub fn name(self) -> &'static str {
        match self {
            EventKind::Working => "working",
            EventKind::Waiting => "waiting",
            EventKind::Done => "done",
            EventKind::Failed => "failed",
            EventKind::Ended => "ended",
        }
    }
}

impl Event {
    /// The event as one line of JSON (what `parse_event` reads back).
    pub fn to_json(&self) -> String {
        serde_json::json!({
            "session": self.session,
            "pid": self.pid,
            "cwd": self.cwd,
            "kind": self.kind.name(),
            "message": self.message,
            "tool": self.tool,
            "agent": self.agent,
            "summary": self.summary,
        })
        .to_string()
    }
}

/// An event as `kestrel agent event` reads it: one JSON object; `Err` says why not.
pub fn parse_event(json: &str) -> Result<Event, String> {
    let e: Event = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    if e.session.trim().is_empty() {
        return Err("no session id".into());
    }
    Ok(e)
}

/// A Claude Code hook's input (its JSON on standard input) as an event of `kind`: the
/// session id, folder, message and tool it carries. The pid is found by the caller.
pub fn from_hook(kind: EventKind, json: &str) -> Result<Option<Event>, String> {
    #[derive(Deserialize)]
    struct Hook {
        session_id: String,
        /// A Notification's kind (Claude Code): `permission_prompt` and `elicitation_dialog`
        /// ask the user something; `idle_prompt` ("waiting for your input" after a while, a new chat
        /// included) and `auth_success` do not.
        #[serde(default)]
        notification_type: String,
        #[serde(default)]
        cwd: Option<String>,
        #[serde(default)]
        message: String,
        #[serde(default)]
        tool_name: String,
        #[serde(default)]
        last_assistant_message: String,
    }
    let h: Hook = serde_json::from_str(json.trim()).map_err(|e| e.to_string())?;
    // Nothing that needs the user: no event. Every Notification was "waiting for you", with its
    // sound, a chat left open at its prompt (a new one too) included; a finished turn is
    // already said by Stop ("done").
    if kind == EventKind::Waiting
        && matches!(h.notification_type.as_str(), "idle_prompt" | "auth_success")
    {
        return Ok(None);
    }
    Ok(Some(Event {
        session: h.session_id,
        pid: None,
        cwd: h.cwd,
        kind,
        message: h.message,
        tool: h.tool_name,
        agent: "claude".into(),
        summary: summary_of(&h.last_assistant_message),
    }))
}

/// The most of a finished turn's last message kept (a line or two on a card).
pub const SUMMARY_CHARS: usize = 200;

/// A message as a summary: its spaces and line breaks made one, cut to `SUMMARY_CHARS` (with
/// "…" when it was longer).
pub fn summary_of(text: &str) -> String {
    let one = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() <= SUMMARY_CHARS {
        return one;
    }
    let cut: String = one.chars().take(SUMMARY_CHARS - 1).collect();
    format!("{}…", cut.trim_end())
}

/// The kind named on the command line (`kestrel agent event waiting`).
pub fn kind_named(s: &str) -> Option<EventKind> {
    serde_json::from_value(serde_json::Value::String(s.to_ascii_lowercase())).ok()
}

/// The sessions folder of the Claude Code folder this process runs under (a hook's or a
/// statusline's: Claude Code starts them with its session's environment).
pub fn sessions_dir() -> PathBuf {
    claude_dir().join("sessions")
}

/// The Claude Code folder this process runs under: `$CLAUDE_CONFIG_DIR`, else `~/.claude`.
fn claude_dir() -> PathBuf {
    std::env::var_os("CLAUDE_CONFIG_DIR")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".claude")))
        .unwrap_or_default()
}

/// Every Claude Code folder on this computer: each `~/.claude*` folder and the shell's own
/// `$CLAUDE_CONFIG_DIR`. Claude Code runs under more than one (`CLAUDE_CONFIG_DIR` per login),
/// each with its own sessions and transcripts; the shell's environment names at most one of
/// them. Those with a `sessions/` folder are read; the rest are watched for one being made.
pub fn config_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    config_dirs_in(
        home.as_deref(),
        std::env::var_os("CLAUDE_CONFIG_DIR").map(PathBuf::from),
    )
}

/// Whether a name in the home folder is a Claude Code folder's (`.claude`, `.claude-work`…).
fn claude_named(name: &std::ffi::OsStr) -> bool {
    name.to_str().is_some_and(|n| n.starts_with(".claude"))
}

/// `config_dirs` for home folder `home` and `$CLAUDE_CONFIG_DIR` `env`, sorted, each once.
fn config_dirs_in(home: Option<&Path>, env: Option<PathBuf>) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = env
        .filter(|d| !d.as_os_str().is_empty())
        .into_iter()
        .collect();
    if let Some(rd) = home.and_then(|h| std::fs::read_dir(h).ok()) {
        v.extend(
            rd.flatten()
                .filter(|e| claude_named(&e.file_name()))
                .map(|e| e.path())
                .filter(|p| p.is_dir()),
        );
    }
    v.sort();
    v.dedup();
    v
}

/// What a folder is watched for: a sessions folder's files changing, or (a Claude Code folder
/// without one, the home folder) a Claude Code folder or its sessions folder being made.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Watched {
    Sessions,
    Made,
}

impl Watched {
    fn mask(self) -> inotify::WatchMask {
        use inotify::WatchMask as M;
        match self {
            Watched::Sessions => {
                M::CREATE | M::DELETE | M::MOVED_TO | M::MOVED_FROM | M::CLOSE_WRITE
            }
            Watched::Made => M::CREATE | M::MOVED_TO,
        }
    }
}

/// What a change in a watched folder means.
#[derive(Debug, PartialEq, Eq)]
enum Change {
    /// A session file changed (or events were lost): read again.
    Read,
    /// A Claude Code folder or a sessions folder made: the folders looked at again.
    LookAgain,
    /// A watched folder went, and its watch with it.
    Gone(inotify::WatchDescriptor),
    /// Another name made beside them, a watch taken off by kestrel.
    Nothing,
}

/// What change `e` in a watched folder (`folders`, by path) means, for the Claude Code folders
/// `dirs`: a session file changed; a folder made that is (or leads to) a Claude Code folder or a
/// sessions folder; a watched folder gone; or nothing.
fn folder_change(
    folders: &HashMap<PathBuf, (inotify::WatchDescriptor, Watched)>,
    dirs: &[PathBuf],
    e: &inotify::Event<std::ffi::OsString>,
) -> Change {
    use inotify::EventMask as E;
    // The queue overflowed: what changed is not known.
    if e.mask.contains(E::Q_OVERFLOW) {
        return Change::Read;
    }
    let Some((path, (wd, role))) = folders.iter().find(|(_, (wd, _))| *wd == e.wd) else {
        return Change::Nothing;
    };
    if e.mask.contains(E::IGNORED) {
        return Change::Gone(wd.clone());
    }
    match role {
        Watched::Sessions => Change::Read,
        // A folder only (Claude Code rewrites `~/.claude.json`, a file, all the time): a
        // `.claude*` one, a `sessions` one, or one on the way to a `$CLAUDE_CONFIG_DIR` not
        // made yet.
        Watched::Made => {
            let made = e.name.as_deref().map(|n| path.join(n));
            let wanted = made.as_deref().is_some_and(|m| {
                m.is_dir()
                    && (m
                        .file_name()
                        .is_some_and(|n| claude_named(n) || n == "sessions")
                        || dirs.iter().any(|d| d.starts_with(m)))
            });
            if wanted {
                Change::LookAgain
            } else {
                Change::Nothing
            }
        }
    }
}

/// The folders to watch for Claude Code's sessions in `dirs`: each one's `sessions/` where it
/// has one, else the folder itself (or, not there yet, the folder it would be made in), and
/// the home folder `home` for a new `~/.claude*` folder.
fn session_watches(dirs: &[PathBuf], home: Option<&Path>) -> Vec<(PathBuf, Watched)> {
    let mut v: Vec<(PathBuf, Watched)> = Vec::new();
    let mut add = |p: PathBuf, w: Watched| {
        if !v.iter().any(|(q, _)| *q == p) {
            v.push((p, w));
        }
    };
    for d in dirs {
        let sessions = d.join("sessions");
        if sessions.is_dir() {
            add(sessions, Watched::Sessions);
        } else if let Some(made) = d.ancestors().find(|a| a.is_dir()) {
            add(made.to_path_buf(), Watched::Made);
        }
    }
    if let Some(h) = home.filter(|h| h.is_dir()) {
        add(h.to_path_buf(), Watched::Made);
    }
    v
}

/// One session file, as read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSession {
    pub pid: u32,
    pub id: SessionId,
    pub cwd: PathBuf,
    pub name: String,
    pub status: Status,
    pub since: SystemTime,
    /// What it waits for while it waits (`waitingFor`: "permission prompt", "input needed",
    /// …); empty otherwise.
    pub waiting_for: String,
    /// The Claude Code folder it was read from (its transcripts are there); empty from
    /// `parse_file` alone.
    pub config: PathBuf,
}

/// A session file's text, or None when it is not one (the `.key` files beside them, a file
/// half written).
pub fn parse_file(text: &str) -> Option<FileSession> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Raw {
        pid: u32,
        session_id: String,
        #[serde(default)]
        cwd: String,
        #[serde(default)]
        name: String,
        #[serde(default)]
        status: String,
        #[serde(default)]
        waiting_for: Option<String>,
        #[serde(default)]
        status_updated_at: Option<u64>,
        #[serde(default)]
        updated_at: Option<u64>,
        #[serde(default)]
        started_at: Option<u64>,
    }
    let r: Raw = serde_json::from_str(text).ok()?;
    let ms = r.status_updated_at.or(r.updated_at).or(r.started_at)?;
    Some(FileSession {
        pid: r.pid,
        id: r.session_id,
        cwd: PathBuf::from(r.cwd),
        name: r.name,
        status: Status::from_file(&r.status),
        since: UNIX_EPOCH + Duration::from_millis(ms),
        waiting_for: r.waiting_for.unwrap_or_default(),
        config: PathBuf::new(),
    })
}

/// What a session waits for (its file's `waitingFor`, the values code.claude.com/docs/en/
/// agent-view lists), as its card says it; empty for none.
pub fn waiting_words(waiting_for: &str) -> String {
    match waiting_for.trim() {
        "" => String::new(),
        "permission prompt" => "Waiting for your permission".into(),
        "input needed" => "Waiting for your answer".into(),
        "sandbox request" => "Waiting for a sandbox decision".into(),
        "worker request" => "Waiting for a worker's request".into(),
        "dialog open" => "Waiting in a dialog".into(),
        // A value not documented yet: its words, control characters dropped, one line, cut.
        other => {
            let clean: String = other
                .chars()
                .map(|c| if c.is_control() { ' ' } else { c })
                .collect::<String>()
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ");
            let cut = if clean.chars().count() > WAITING_CHARS {
                let head: String = clean.chars().take(WAITING_CHARS - 1).collect();
                format!("{}…", head.trim_end())
            } else {
                clean
            };
            format!("Waiting: {cut}")
        }
    }
}

/// The most of an undocumented `waitingFor` value said on a card.
const WAITING_CHARS: usize = 40;

/// A hook event kept until a newer status replaces it: when it came, and when its session
/// entered what it says (the first of a run of events of one kind: a session asking twice
/// has waited since the first).
#[derive(Clone, Debug)]
pub struct Kept {
    pub event: Event,
    pub at: SystemTime,
    pub since: SystemTime,
}

impl Kept {
    /// An event that came at `at`, the first of its kind.
    pub fn new(event: Event, at: SystemTime) -> Kept {
        Kept {
            event,
            at,
            since: at,
        }
    }
}

/// The last event per session (at most `KEEP`), and the wake for the stream.
static EVENTS: std::sync::Mutex<Vec<Kept>> = std::sync::Mutex::new(Vec::new());
static WAKE: tokio::sync::Notify = tokio::sync::Notify::const_new();
/// Events kept at most (older sessions' are dropped first).
const KEEP: usize = 64;

/// What each session's last finished turn said (a `done` event's summary), kept until it works
/// again or ends (at most `KEEP`, the oldest dropped first).
static SUMMARIES: std::sync::Mutex<Vec<(SessionId, String)>> = std::sync::Mutex::new(Vec::new());

/// A hook's event, from `kestrel agent event`: kept, and the stream reads again. One that does
/// not name its agent keeps the name the session's last event gave (only some hooks say it).
pub fn push(mut e: Event) {
    {
        let mut v = SUMMARIES
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match e.kind {
            EventKind::Done if !e.summary.is_empty() => {
                v.retain(|(id, _)| *id != e.session);
                v.push((e.session.clone(), summary_of(&e.summary)));
                let over = v.len().saturating_sub(KEEP);
                v.drain(..over);
            }
            EventKind::Working | EventKind::Ended => v.retain(|(id, _)| *id != e.session),
            _ => {}
        }
    }
    {
        let mut v = EVENTS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = v.iter().find(|k| k.event.session == e.session);
        if e.agent.is_empty()
            && let Some(k) = before
        {
            e.agent.clone_from(&k.event.agent);
        }
        let now = SystemTime::now();
        let since = before
            .filter(|k| k.event.kind == e.kind)
            .map_or(now, |k| k.since);
        v.retain(|k| k.event.session != e.session);
        v.push(Kept {
            event: e,
            at: now,
            since,
        });
        let over = v.len().saturating_sub(KEEP);
        v.drain(..over);
    }
    WAKE.notify_one();
}

fn summaries() -> HashMap<SessionId, String> {
    SUMMARIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .cloned()
        .collect()
}

fn events() -> Vec<Kept> {
    EVENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

/// Events of sessions whose process ended are dropped.
fn forget_pid(pid: u32) {
    EVENTS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .retain(|k| k.event.pid != Some(pid));
}

/// How long a session known only from its hooks' events, with no process to follow, stays
/// without a new event (the hook that would end it may never run: the agent killed, its
/// terminal closed).
const HOOK_QUIET: Duration = Duration::from_secs(30 * 60);

/// Whether an event at `at` is older than `HOOK_QUIET` at `now`.
fn quiet(at: SystemTime, now: SystemTime) -> bool {
    now.duration_since(at).unwrap_or_default() > HOOK_QUIET
}

/// How long after `now` the next of `events`' process-less sessions goes quiet
/// (`HOOK_QUIET`), if one is still shown.
fn next_quiet(events: &[Kept], now: SystemTime) -> Option<Duration> {
    events
        .iter()
        .filter(|k| {
            k.event.pid.unwrap_or(0) == 0 && k.event.kind != EventKind::Ended && !quiet(k.at, now)
        })
        .filter_map(|k| (k.at + HOOK_QUIET).duration_since(now).ok())
        .min()
}

/// The snapshot from the files and the events at `now`: per session the newer of the two; a
/// session an event ended is gone; `alive` says whether a pid still runs. Sorted by project,
/// then id. A status's `since` is the session's own: its file's time, or when its events
/// first said it (never moved on by the same thing said again).
pub fn merge(
    files: &[FileSession],
    events: &[Kept],
    alive: impl Fn(u32) -> bool,
    now: SystemTime,
) -> Vec<Session> {
    let mut out: Vec<Session> = Vec::new();
    for f in files.iter().filter(|f| alive(f.pid)) {
        out.push(Session {
            id: f.id.clone(),
            pid: f.pid,
            cwd: f.cwd.clone(),
            name: f.name.clone(),
            status: f.status,
            since: f.since,
            // What it waits for, said on its card; a newer hook's message replaces it.
            message: if f.status == Status::Waiting {
                waiting_words(&f.waiting_for)
            } else {
                String::new()
            },
            tool: String::new(),
            parents: Vec::new(),
            herdr_pane: None,
            title: String::new(),
            activity: None,
            agents: Vec::new(),
        });
    }
    let mut ended: HashSet<&str> = HashSet::new();
    for k in events {
        let (e, at) = (&k.event, &k.at);
        let i = out.iter().position(|s| s.id == e.session);
        if e.kind == EventKind::Ended {
            if i.is_some_and(|i| out[i].since <= *at) || i.is_none() {
                ended.insert(e.session.as_str());
            }
            continue;
        }
        let status = match e.kind {
            EventKind::Working => Status::Working,
            EventKind::Waiting => Status::Waiting,
            EventKind::Done => Status::Done,
            EventKind::Failed => Status::Failed,
            EventKind::Ended => continue,
        };
        match i {
            Some(i) => {
                let s = &mut out[i];
                if *at >= s.since {
                    // Since its events first said so, unless its file said otherwise after
                    // that (then since this event).
                    if s.status != status {
                        s.since = if k.since >= s.since { k.since } else { *at };
                    }
                    s.status = status;
                    s.message = e.message.clone();
                    s.tool = e.tool.clone();
                }
            }
            // An agent without session files (or a file not read yet): from its event alone,
            // while its process runs; one whose process is not known, until it ends or has
            // been quiet for `HOOK_QUIET`.
            None => {
                let pid = e.pid.unwrap_or(0);
                if pid != 0 && !alive(pid) || pid == 0 && quiet(*at, now) {
                    continue;
                }
                out.push(Session {
                    id: e.session.clone(),
                    pid,
                    cwd: e.cwd.clone().map(PathBuf::from).unwrap_or_default(),
                    name: String::new(),
                    status,
                    since: k.since,
                    message: e.message.clone(),
                    tool: e.tool.clone(),
                    parents: Vec::new(),
                    herdr_pane: None,
                    title: String::new(),
                    activity: None,
                    agents: Vec::new(),
                });
            }
        }
    }
    out.retain(|s| !ended.contains(s.id.as_str()));
    out.sort_by(|a, b| a.project().cmp(&b.project()).then(a.id.cmp(&b.id)));
    out
}

/// Whether process `pid` still runs. One that ended but was not yet reaped by its parent (a
/// zombie) has ended: its pidfd has already said so, and taking it as alive would follow it
/// again at once, and again, until the reap.
fn pid_alive(pid: u32) -> bool {
    pid != 0 && std::fs::read_to_string(format!("/proc/{pid}/stat")).is_ok_and(|s| stat_running(&s))
}

/// Whether a /proc/PID/stat line's state (the field after the parenthesised name, which may
/// itself hold spaces and parentheses) is a running process's: not Z (zombie) or X (dead).
fn stat_running(stat: &str) -> bool {
    stat.rsplit_once(')')
        .and_then(|(_, rest)| rest.split_whitespace().next())
        .is_some_and(|state| !matches!(state, "Z" | "X" | "x"))
}

/// Every session file of every Claude Code folder in `dirs`, each with its folder. Blocking (a
/// handful of small files).
fn read_files(dirs: &[PathBuf]) -> Vec<FileSession> {
    dirs.iter()
        .flat_map(|config| {
            std::fs::read_dir(config.join("sessions"))
                .into_iter()
                .flatten()
                .flatten()
                .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
                .filter_map(|e| std::fs::read_to_string(e.path()).ok())
                .filter_map(|t| parse_file(&t))
                .map(|f| FileSession {
                    config: config.clone(),
                    ..f
                })
        })
        .collect()
}

type Exit = std::pin::Pin<Box<dyn std::future::Future<Output = u32> + Send>>;

/// How long a burst of transcript writes is gathered before it is read (a session at work
/// writes several lines a second; its activity line need not change faster than this).
const SETTLE: Duration = Duration::from_secs(1);

/// The sessions: a snapshot on start and after every change (deduplicated).
pub fn stream() -> impl Stream<Item = Snapshot> {
    crate::stream::channel(1, async |mut out| {
        let home = std::env::var_os("HOME").map(PathBuf::from);
        // Every Claude Code folder's sessions (`config_dirs`: the user runs Claude Code under more
        // than one, and the shell's environment names one at most), and the folders a new
        // Claude Code folder or sessions folder would be made in (`session_watches`): the set
        // is looked at again when one is made, so a folder made after kestrel started is
        // read from then on. One that can't be watched at all ends the stream with why (the
        // supervisor tries again) instead of going on with hook events only.
        let changes =
            inotify::Inotify::init().and_then(|ino| ino.into_event_stream(vec![0u8; 1024]));
        let mut changes = match changes {
            Ok(c) => c,
            Err(e) => {
                log::error!("agents: the sessions folders can't be watched: {e}");
                return;
            }
        };
        let mut dirs: Vec<PathBuf> = Vec::new();
        let mut folders: HashMap<PathBuf, (inotify::WatchDescriptor, Watched)> = HashMap::new();
        let mut look_again = true;
        // The running sessions' transcripts and their agents' (`transcript_dirs`), watched
        // while those sessions run.
        let written =
            inotify::Inotify::init().and_then(|ino| ino.into_event_stream(vec![0u8; 4096]));
        let mut written = match written {
            Ok(w) => Some(w),
            Err(e) => {
                log::error!("agents: transcripts can't be watched: {e}");
                return;
            }
        };
        let mut watched: HashMap<PathBuf, inotify::WatchDescriptor> = HashMap::new();
        let mut exits = futures::stream::FuturesUnordered::<Exit>::new();
        let mut followed: HashSet<u32> = HashSet::new();
        let mut last: Option<Snapshot> = None;
        // What the transcripts said so far: handed to the reading thread and back.
        let mut seen = Seen::default();
        // Every agent herdr runs (its event subscription), with when each entered its state.
        let mut herdr_agents = std::pin::pin!(crate::stream::forever(
            "herdr-agents",
            crate::herdr::agent_stream
        ));
        let mut herdr: Vec<(crate::herdr::Agent, SystemTime)> = Vec::new();
        loop {
            if look_again {
                look_again = false;
                dirs = config_dirs();
                let want = session_watches(&dirs, home.as_deref());
                let mut watches = changes.watches();
                folders.retain(|p, (wd, role)| {
                    let keep = want.contains(&(p.clone(), *role));
                    if !keep {
                        let _ = watches.remove(wd.clone());
                    }
                    keep
                });
                for (p, role) in want {
                    if folders.contains_key(&p) {
                        continue;
                    }
                    match watches.add(&p, role.mask()) {
                        Ok(wd) => {
                            folders.insert(p, (wd, role));
                        }
                        Err(e) => {
                            log::error!("agents: {} can't be watched: {e}", p.display());
                            return;
                        }
                    }
                }
            }
            let d = dirs.clone();
            let evs = events();
            let at = SystemTime::now();
            let quiet_at = next_quiet(&evs, at).map(|d| tokio::time::Instant::now() + d);
            let usage = usages();
            let said = summaries();
            // A plan limit's window that resets leaves the snapshot then.
            let reset_at = next_reset(&usage, at).map(|d| tokio::time::Instant::now() + d);
            let mut kept = std::mem::take(&mut seen);
            let in_herdr = herdr.clone();
            let read = tokio::task::spawn_blocking(move || {
                let files = read_files(&d);
                // Which agent each is: Claude Code's own files, else what its events said.
                let mut names: HashMap<SessionId, String> = files
                    .iter()
                    .map(|f| (f.id.clone(), "claude".to_string()))
                    .collect();
                for e in evs.iter().map(|k| &k.event).filter(|e| !e.agent.is_empty()) {
                    names
                        .entry(e.session.clone())
                        .or_insert_with(|| e.agent.clone());
                }
                let mut now = merge(&files, &evs, pid_alive, at);
                let mut read = Seen::default();
                // Each session's Claude Code folder: the one its file is in, else the one
                // holding its transcript (a session known from its hooks alone).
                let mut configs: HashMap<SessionId, PathBuf> = HashMap::new();
                for s in &mut now {
                    s.parents = ancestry(s.pid);
                    s.herdr_pane = crate::herdr::pane_of(s.pid);
                    let config = files
                        .iter()
                        .find(|f| f.id == s.id)
                        .map(|f| f.config.clone())
                        .or_else(|| transcript_home(s, &d));
                    if let Some(c) = config {
                        read_transcripts(s, &c, at, &mut kept, &mut read);
                        configs.insert(s.id.clone(), c);
                    }
                }
                with_herdr(&mut now, &in_herdr, &mut names);
                let details = details(&now, &names, &said, &usage, at);
                let mut config_dirs: Vec<PathBuf> = now
                    .iter()
                    .filter(|s| s.pid != 0 && names.get(&s.id).is_some_and(|n| n == "claude"))
                    .filter_map(|s| config_dir_of(s.pid))
                    .collect();
                config_dirs.sort();
                config_dirs.dedup();
                // Only what the sessions shown now still have is kept.
                (
                    Snapshot {
                        sessions: now,
                        details,
                        config_dirs,
                    },
                    read,
                    configs,
                )
            })
            .await;
            // A panic in the reading thread is passed on (the supervisor logs it and starts
            // over): before, it read as no sessions at all.
            let (now, kept, configs) = match read {
                Ok(v) => v,
                Err(e) => match e.try_into_panic() {
                    Ok(p) => std::panic::resume_unwind(p),
                    Err(e) => {
                        log::error!("agents: the sessions' read ended: {e}");
                        return;
                    }
                },
            };
            seen = kept;
            for s in &now.sessions {
                if s.pid != 0 && followed.insert(s.pid) {
                    let pid = s.pid;
                    exits.push(Box::pin(async move {
                        crate::hyprland::process_exit_logged(pid, "agent session").await;
                        pid
                    }));
                }
            }
            if let Some(w) = written.as_mut() {
                let want: HashMap<PathBuf, inotify::WatchMask> = now
                    .sessions
                    .iter()
                    .filter_map(|s| Some(transcript_dirs(s, configs.get(&s.id)?)))
                    .flatten()
                    .collect();
                let mut watches = w.watches();
                watched.retain(|p, wd| {
                    let keep = want.contains_key(p);
                    if !keep {
                        let _ = watches.remove(wd.clone());
                    }
                    keep
                });
                for (p, mask) in want {
                    if !watched.contains_key(&p)
                        && let Ok(wd) = watches.add(&p, mask)
                    {
                        watched.insert(p, wd);
                    }
                }
            }
            if last.as_ref() != Some(&now) {
                if out.send(now.clone()).await.is_err() {
                    return;
                }
                last = Some(now);
            }
            // Transcript writes are gathered for `SETTLE`; anything else is read at once.
            let mut due: Option<tokio::time::Instant> = None;
            loop {
                tokio::select! {
                    () = WAKE.notified() => break,
                    Some(pid) = exits.next(), if !exits.is_empty() => {
                        followed.remove(&pid);
                        forget_pid(pid);
                        break;
                    }
                    Some(ev) = changes.next() => {
                        // A session file written: read again, a burst (a file written in
                        // steps) once. A Claude Code folder or sessions folder made: the
                        // folders looked at again. Anything else made beside them: nothing.
                        let mut read = false;
                        let mut gone = Vec::new();
                        let mut take = |ev: std::io::Result<inotify::Event<std::ffi::OsString>>| {
                            match ev.map(|e| folder_change(&folders, &dirs, &e)) {
                                Ok(Change::Read) | Err(_) => read = true,
                                Ok(Change::LookAgain) => look_again = true,
                                // Its folder went (its watch with it): watched afresh.
                                Ok(Change::Gone(wd)) => {
                                    gone.push(wd);
                                    read = true;
                                    look_again = true;
                                }
                                Ok(Change::Nothing) => {}
                            }
                        };
                        take(ev);
                        let start = tokio::time::Instant::now();
                        while let Some(Some(ev)) =
                            crate::stream::in_burst(&mut changes, start, Duration::from_millis(50)).await
                        {
                            take(ev);
                        }
                        folders.retain(|_, (wd, _)| !gone.contains(wd));
                        if read || look_again {
                            break;
                        }
                    }
                    Some(_) = async {
                        match written.as_mut() {
                            Some(w) => w.next().await,
                            None => std::future::pending().await,
                        }
                    } => {
                        due.get_or_insert_with(|| tokio::time::Instant::now() + SETTLE);
                    }
                    () = async {
                        match due {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    } => break,
                    // herdr's agents changed.
                    Some(list) = herdr_agents.next() => {
                        herdr = herdr_since(&list, &herdr, SystemTime::now());
                        break;
                    }
                    // A plan limit's window resets.
                    () = async {
                        match reset_at {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    } => break,
                    // A session known only from its events goes quiet.
                    () = async {
                        match quiet_at {
                            Some(at) => tokio::time::sleep_until(at).await,
                            None => std::future::pending().await,
                        }
                    } => break,
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    const FILE: &str = r#"{"pid":261157,"sessionId":"66b1cbc0","cwd":"/home/u/Projects/kestrel","startedAt":1796120896709,"kind":"interactive","name":"kestrel-2e","updatedAt":1796186429946,"status":"busy","statusUpdatedAt":1796186429946}"#;

    #[test]
    fn a_session_file_is_read() {
        let f = parse_file(FILE).unwrap();
        assert_eq!(f.pid, 261157);
        assert_eq!(f.id, "66b1cbc0");
        assert_eq!(f.name, "kestrel-2e");
        assert_eq!(f.status, Status::Working);
        assert_eq!(f.since, UNIX_EPOCH + Duration::from_millis(1796186429946));
        // The .key files beside them are not sessions.
        assert!(parse_file(r#"{"peerToken":"a4","procStart":"22"}"#).is_none());
        assert!(parse_file("{\"pid\":").is_none());
    }

    /// A waiting session's file, in the shape Claude Code 2.1.332 writes it (its keys as read on
    /// this machine; the values made up): what it waits for reaches its card.
    #[test]
    fn a_waiting_session_file_says_what_it_waits_for() {
        let waiting = r#"{"asksForConvertedSkills":false,"cwd":"/home/u/Projects/app",
            "entrypoint":"cli","kind":"interactive","messagingSocketPath":"/run/x.sock",
            "name":"app-1","nameSince":1796120896709,"nameSource":"default","peerFeatures":[],
            "peerProtocol":1,"pid":4242,"pidDomain":"host","procStart":"22","sessionId":"s1",
            "startedAt":1796120896709,"status":"waiting","waitingFor":"permission prompt",
            "statusUpdatedAt":1796186429946,"updatedAt":1796186429946,"version":"2.1.332"}"#;
        let f = parse_file(waiting).unwrap();
        assert_eq!(
            (f.status, f.waiting_for.as_str()),
            (Status::Waiting, "permission prompt")
        );
        let s = merge(&[f], &[], |_| true, UNIX_EPOCH);
        assert_eq!(s[0].message, "Waiting for your permission");
        // Busy, it has none.
        let busy = parse_file(FILE).unwrap();
        assert_eq!(busy.waiting_for, "");
        assert_eq!(merge(&[busy], &[], |_| true, UNIX_EPOCH)[0].message, "");
        // An unknown value: one clean line, cut.
        let odd = waiting_words(&format!("a\u{1b}[2J\nb {}", "x".repeat(100)));
        assert!(odd.starts_with("Waiting: a [2J b x"), "{odd}");
        assert!(!odd.chars().any(char::is_control));
        assert_eq!(odd.chars().count(), "Waiting: ".len() + WAITING_CHARS);
    }

    #[test]
    fn statuses_from_files() {
        assert_eq!(Status::from_file("busy"), Status::Working);
        assert_eq!(Status::from_file("idle"), Status::Done);
        assert_eq!(Status::from_file("waiting_for_permission"), Status::Waiting);
    }

    #[test]
    fn events_are_read() {
        let e = parse_event(
            r#"{"session":"s1","pid":4,"cwd":"/p/x","kind":"waiting","message":"m","tool":"Bash"}"#,
        )
        .unwrap();
        assert_eq!(e.kind, EventKind::Waiting);
        assert_eq!(e.pid, Some(4));
        assert_eq!(e.tool, "Bash");
        assert!(parse_event(r#"{"session":"","kind":"done"}"#).is_err());
        assert!(parse_event(r#"{"session":"s","kind":"sleeping"}"#).is_err());
        let h = from_hook(
            EventKind::Waiting,
            r#"{"session_id":"abc","cwd":"/p","hook_event_name":"Notification","message":"Claude needs your permission","notification_type":"permission_prompt"}"#,
        )
        .unwrap()
        .unwrap();
        // A chat waiting at its prompt (a new one too) needs nothing: no event.
        let idle = from_hook(
            EventKind::Waiting,
            r#"{"session_id":"abc","hook_event_name":"Notification","message":"Claude is waiting for your input","notification_type":"idle_prompt"}"#,
        )
        .unwrap();
        assert!(idle.is_none());
        assert_eq!(h.session, "abc");
        assert_eq!(h.message, "Claude needs your permission");
        assert_eq!(kind_named("Done"), Some(EventKind::Done));
        assert_eq!(kind_named("nope"), None);
    }

    #[test]
    fn the_newer_of_file_and_event_wins() {
        let f = parse_file(FILE).unwrap();
        let t = |ms| UNIX_EPOCH + Duration::from_millis(ms);
        let ev = |kind, at| {
            Kept::new(
                Event {
                    session: "66b1cbc0".into(),
                    pid: Some(261157),
                    cwd: None,
                    kind,
                    message: "Needs permission".into(),
                    tool: String::new(),
                    agent: String::new(),
                    summary: String::new(),
                },
                t(at),
            )
        };
        let newer = merge(
            std::slice::from_ref(&f),
            &[ev(EventKind::Waiting, 1796186430000)],
            |_| true,
            t(1796186430000),
        );
        assert_eq!(newer[0].status, Status::Waiting);
        assert_eq!(newer[0].message, "Needs permission");
        let older = merge(
            std::slice::from_ref(&f),
            &[ev(EventKind::Waiting, 1796186000000)],
            |_| true,
            t(1796186430000),
        );
        assert_eq!(older[0].status, Status::Working);
        let ended = merge(
            std::slice::from_ref(&f),
            &[ev(EventKind::Ended, 1796186430000)],
            |_| true,
            t(1796186430000),
        );
        assert!(ended.is_empty());
        // A dead process's file is left out.
        assert!(merge(&[f], &[], |_| false, t(0)).is_empty());
    }

    /// The statusline's input as code.claude.com/docs/en/statusline documents it (cut down).
    const STATUSLINE: &str = r#"{"cwd":"/home/u/Projects/kestrel","session_id":"66b1cbc0",
        "model":{"id":"claude-opus-5-5","display_name":"Opus"},"effort":{"level":"high"},
        "workspace":{"current_dir":"/home/u/Projects/kestrel","project_dir":"/home/u/Projects/kestrel"},
        "context_window":{"used_percentage":42.6,"remaining_percentage":57.4},
        "rate_limits":{"five_hour":{"used_percentage":81.2,"resets_at":1796200000},
                       "seven_day":{"used_percentage":41.2,"resets_at":1796600000}}}"#;

    #[test]
    fn a_statusline_is_read_and_sent_whole() {
        let u = usage_from_statusline(STATUSLINE, ".claude-personal").unwrap();
        assert_eq!(u.session, "66b1cbc0");
        assert_eq!(u.account, ".claude-personal");
        assert_eq!(u.context, Some(42.6));
        let five = u.five_hour.unwrap();
        assert_eq!(five.used, 81.2);
        assert_eq!(five.resets_at, UNIX_EPOCH + Duration::from_secs(1796200000));
        assert_eq!(parse_usage(&u.to_json()), Ok(u));
        // Before the first answer: no limits, context null.
        let early = usage_from_statusline(
            r#"{"session_id":"s","context_window":{"used_percentage":null}}"#,
            ".claude",
        )
        .unwrap();
        assert_eq!(
            (early.context, early.five_hour, early.seven_day),
            (None, None, None)
        );
        assert!(usage_from_statusline("{}", ".claude").is_err());
        let line = statusline_text(STATUSLINE);
        assert!(
            line.starts_with("Opus  ·  high  ·  ctx 42%  ·  5h 81% → "),
            "{line}"
        );
        assert!(line.ends_with("  ·  week 41%  ·  kestrel"), "{line}");
        assert_eq!(statusline_text("not json"), "");
    }

    #[test]
    fn an_accounts_newest_limits_go_to_each_of_its_sessions_until_they_reset() {
        let t = |s| UNIX_EPOCH + Duration::from_secs(s);
        let f = parse_file(FILE).unwrap();
        let sessions = merge(&[f], &[], |_| true, t(0));
        let w = |used, at| {
            Some(Window {
                used,
                resets_at: t(at),
            })
        };
        let usage = |id: &str, account: &str, five| Usage {
            session: id.into(),
            account: account.into(),
            context: Some(10.0),
            five_hour: five,
            seven_day: None,
        };
        let kept = vec![
            (usage("66b1cbc0", "a", w(50.0, 1000)), t(10)),
            // A newer report of the same account from another session.
            (usage("other", "a", w(70.0, 1000)), t(20)),
            // Another account's is never mixed in.
            (usage("third", "b", w(99.0, 1000)), t(30)),
        ];
        let d = details(&sessions, &HashMap::new(), &HashMap::new(), &kept, t(100));
        let mine = &d["66b1cbc0"];
        assert_eq!(mine.context, Some(10.0));
        let l = mine.limits.as_ref().unwrap();
        assert_eq!(
            (l.account.as_str(), l.five_hour.map(|w| w.used)),
            ("a", Some(70.0))
        );
        // Past the reset: gone, and the wake for it is when it resets.
        assert_eq!(next_reset(&kept, t(100)), Some(Duration::from_secs(900)));
        assert_eq!(
            details(&sessions, &HashMap::new(), &HashMap::new(), &kept, t(1000))["66b1cbc0"].limits,
            None
        );
    }

    /// herdr's agents join as sessions of their own, never twice: one in the pane a Claude
    /// session runs in, or that told herdr its session id, is that session.
    #[test]
    fn herdrs_agents_join_without_duplicates() {
        use crate::herdr::Agent;
        let t = |s| UNIX_EPOCH + Duration::from_secs(s);
        let mut sessions = merge(&[parse_file(FILE).unwrap()], &[], |_| true, t(0));
        sessions[0].herdr_pane = Some("w1:p1".into());
        let agent = |pane: &str, agent: &str, status: &str, session: &str| Agent {
            pane: pane.into(),
            agent: agent.into(),
            status: status.into(),
            cwd: "/home/u/Projects/app".into(),
            title: "Tests".into(),
            session: session.into(),
        };
        let list = vec![
            agent("w1:p1", "claude", "working", ""),
            agent("w1:p2", "claude", "done", "66b1cbc0"),
            agent("w2:p1", "codex", "blocked", ""),
        ];
        let herdr = herdr_since(&list, &[], t(50));
        let mut names = HashMap::from([("66b1cbc0".to_string(), "claude".to_string())]);
        with_herdr(&mut sessions, &herdr, &mut names);
        assert_eq!(sessions.len(), 2);
        let codex = sessions.iter().find(|s| s.id == "herdr:w2:p1").unwrap();
        assert_eq!(codex.status, Status::Waiting);
        assert_eq!(codex.since, t(50));
        assert_eq!(codex.herdr_pane.as_deref(), Some("w2:p1"));
        assert_eq!(codex.label(), "Tests");
        assert_eq!(names["herdr:w2:p1"], "codex");
        let d = details(&sessions, &names, &HashMap::new(), &[], t(60));
        assert_eq!(d["herdr:w2:p1"].agent, "codex");
        assert_eq!(d["66b1cbc0"].agent, "claude");
        // Its time stays while its state does; a new state starts it again.
        let again = herdr_since(&list, &herdr, t(90));
        assert_eq!(again[2].1, t(50));
        let mut moved = list.clone();
        moved[2].status = "working".into();
        assert_eq!(herdr_since(&moved, &herdr, t(90))[2].1, t(90));
        assert_eq!(herdr_status("idle"), Status::Done);
    }

    /// The Stop hook's last message, its first 200 characters on one line, kept on a session
    /// that is not working.
    #[test]
    fn a_finished_turn_keeps_what_it_said() {
        let stop = from_hook(
            EventKind::Done,
            r#"{"session_id":"s1","hook_event_name":"Stop","stop_hook_active":false,
                "last_assistant_message":"Tests pass.\n\nThe PR   is open."}"#,
        )
        .unwrap()
        .unwrap();
        assert_eq!(stop.summary, "Tests pass. The PR is open.");
        assert_eq!(parse_event(&stop.to_json()).unwrap().summary, stop.summary);
        let long = summary_of(&"word ".repeat(100));
        assert_eq!(long.chars().count(), SUMMARY_CHARS);
        assert!(long.ends_with('…'));
        let t = |s| UNIX_EPOCH + Duration::from_secs(s);
        let mut sessions = merge(&[], &[Kept::new(stop.clone(), t(10))], |_| true, t(10));
        let said = HashMap::from([("s1".to_string(), stop.summary.clone())]);
        let none = HashMap::new();
        assert_eq!(
            details(&sessions, &none, &said, &[], t(10))["s1"].summary,
            "Tests pass. The PR is open."
        );
        sessions[0].status = Status::Working;
        assert_eq!(
            details(&sessions, &none, &said, &[], t(10))["s1"].summary,
            ""
        );
    }

    /// A hook that does not say which agent it is keeps the name an earlier one gave.
    #[test]
    fn an_events_agent_stays_named() {
        let id = "agent-name-test";
        let mut e = parse_event(&format!(
            r#"{{"session":"{id}","kind":"working","agent":"codex"}}"#
        ))
        .unwrap();
        push(e.clone());
        e.kind = EventKind::Done;
        e.agent = String::new();
        push(e);
        let kept = events();
        let last = kept.iter().find(|k| k.event.session == id).unwrap();
        assert_eq!(
            (last.event.kind, last.event.agent.as_str()),
            (EventKind::Done, "codex")
        );
        push(parse_event(&format!(r#"{{"session":"{id}","kind":"ended"}}"#)).unwrap());
    }

    #[test]
    fn the_five_hour_notices_come_at_80_and_95_once_per_window() {
        let t = |s| UNIX_EPOCH + Duration::from_secs(s);
        let w = |used| Window {
            used,
            resets_at: t(1000),
        };
        assert_eq!(notice_due(w(79.9), None, t(0)), None);
        assert_eq!(notice_due(w(80.0), None, t(0)), Some(80));
        assert_eq!(notice_due(w(90.0), Some((80, t(1000))), t(0)), None);
        assert_eq!(notice_due(w(96.0), Some((80, t(1000))), t(0)), Some(95));
        assert_eq!(notice_due(w(99.0), Some((95, t(1000))), t(0)), None);
        // Straight past both: one notice, the higher.
        assert_eq!(notice_due(w(97.0), None, t(0)), Some(95));
        // A new window, after the one told about reset.
        let next = Window {
            used: 85.0,
            resets_at: t(3000),
        };
        assert_eq!(notice_due(next, Some((95, t(1000))), t(1500)), Some(80));
    }

    #[test]
    fn a_zombie_has_ended() {
        assert!(stat_running("42 (claude) S 1 42 42 0"));
        assert!(stat_running("42 (a (b) c) R 1 42"));
        assert!(!stat_running("42 (claude) Z 1 42 42 0"));
        assert!(!stat_running("42 (x) Z) X 1"));
        assert!(!stat_running(""));
    }

    #[test]
    fn a_session_without_a_process_ends_when_quiet() {
        let t = |s| UNIX_EPOCH + Duration::from_secs(s);
        let ev = vec![Kept::new(
            Event {
                session: "s".into(),
                pid: None,
                cwd: None,
                kind: EventKind::Working,
                message: String::new(),
                tool: String::new(),
                agent: String::new(),
                summary: String::new(),
            },
            t(1000),
        )];
        assert_eq!(merge(&[], &ev, |_| true, t(1000 + 60)).len(), 1);
        assert_eq!(
            next_quiet(&ev, t(1060)),
            Some(HOOK_QUIET - Duration::from_secs(60))
        );
        let later = t(1000) + HOOK_QUIET + Duration::from_secs(1);
        assert!(merge(&[], &ev, |_| true, later).is_empty());
        assert_eq!(next_quiet(&ev, later), None);
    }

    #[test]
    fn transcripts_folder_and_title() {
        assert_eq!(
            encoded(Path::new("/home/u/Projects/my.app_x")),
            "-home-u-Projects-my-app-x"
        );
        let tail = "{\"type\":\"ai-title\",\"aiTitle\":\"Old\"}\n{\"type\":\"user\"}\n{\"type\":\"custom-title\",\"customTitle\":\"New name\"}\n{\"type\":\"assist";
        assert_eq!(title_in(tail).as_deref(), Some("New name"));
        assert_eq!(title_in("{\"type\":\"user\"}"), None);
    }

    /// A transcript's end as Claude Code writes it: a cut first line, titles, a tool call, its
    /// answer.
    const TRANSCRIPT: &str = r#"ut":"x"}}
{"type":"custom-title","customTitle":"My name","sessionId":"s"}
{"type":"ai-title","aiTitle":"Model's name","sessionId":"s"}
{"type":"assistant","timestamp":"2026-12-02T07:37:02.318Z","message":{"role":"assistant","stop_reason":"tool_use","content":[{"type":"text","text":"Building."},{"type":"tool_use","id":"t1","name":"Bash","input":{"command":"  make   install\n echo done","description":"Build"}}]}}
{"type":"user","timestamp":"2026-12-02T07:37:03.000Z","message":{"role":"user","content":[{"type":"tool_result","tool_use_id":"t1","content":"ok"}]}}
{"type":"api-request","timestamp":"2026-12-02T07:37:03.100Z"}
"#;

    #[test]
    fn a_transcript_says_its_title_last_call_and_whether_it_ended() {
        let t = read_tail(TRANSCRIPT);
        assert_eq!(t.titles.newest().as_deref(), Some("My name"));
        let a = t.activity.unwrap();
        assert_eq!(a.tool, "Bash");
        assert_eq!(a.detail, "make install");
        assert_eq!(a.at, UNIX_EPOCH + Duration::from_millis(1_796_197_022_318));
        assert!(!t.ended);
        let done = format!(
            "{TRANSCRIPT}{}",
            r#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}"#
        );
        let t = read_tail(&done);
        assert!(t.ended);
        // The last call is still the one before the answer.
        assert_eq!(
            t.activity.map(|a| a.detail).as_deref(),
            Some("make install")
        );
        assert_eq!(read_tail("not json\n"), Tail::default());
    }

    /// A growing transcript is read on from where it was left: its new lines change what it
    /// says, a line still being written waits for the next read, a file cut shorter is read anew.
    #[test]
    fn a_transcript_is_followed_by_its_new_lines() {
        use std::io::Write;
        let path =
            std::env::temp_dir().join(format!("kestrel-follow-{}.jsonl", std::process::id()));
        std::fs::write(&path, TRANSCRIPT).unwrap();
        let (mut kept, mut read) = (Seen::default(), Seen::default());
        let next = |kept: &mut Seen, read: &mut Seen| {
            *kept = std::mem::take(read);
            followed(&path, kept, read)
        };
        let t = next(&mut kept, &mut read);
        assert_eq!(t, read_tail(TRANSCRIPT));
        assert!(!t.ended);
        let end = r#"{"type":"assistant","message":{"stop_reason":"end_turn","content":[{"type":"text","text":"Done."}]}}"#;
        let mut f = std::fs::OpenOptions::new()
            .append(true)
            .open(&path)
            .unwrap();
        // Half a line: nothing new yet.
        f.write_all(&end.as_bytes()[..20]).unwrap();
        assert!(!next(&mut kept, &mut read).ended);
        f.write_all(format!("{}\n", &end[20..]).as_bytes()).unwrap();
        let t = next(&mut kept, &mut read);
        assert!(t.ended);
        assert_eq!(t.titles.newest().as_deref(), Some("My name"));
        assert_eq!(
            t.activity.map(|a| a.detail).as_deref(),
            Some("make install")
        );
        std::fs::write(&path, "{\"type\":\"user\"}\n").unwrap();
        let t = next(&mut kept, &mut read);
        assert_eq!(t, read_tail("{\"type\":\"user\"}\n"));
        std::fs::remove_file(&path).unwrap();
    }

    #[test]
    fn a_title_stays_once_it_scrolls_out_of_the_tail() {
        // Seen once (its ends at first sight), then tails without any title line.
        let path =
            std::env::temp_dir().join(format!("kestrel-titles-{}.jsonl", std::process::id()));
        std::fs::write(
            &path,
            "{\"type\":\"ai-title\",\"aiTitle\":\"Model's\"}\n{\"type\":\"custom-title\",\"customTitle\":\"Old\"}\n{\"type\":\"custom-title\",\"customTitle\":\"Mine\"}\n{\"type\":\"user\"}\n",
        )
        .unwrap();
        let mut kept = titles_at_ends(&path);
        std::fs::remove_file(&path).unwrap();
        assert_eq!(kept.newest().as_deref(), Some("Mine"));
        kept.update(read_tail("{\"type\":\"user\"}\n").titles);
        assert_eq!(kept.newest().as_deref(), Some("Mine"));
        // A newer title line replaces its kind only.
        kept.update(read_tail("{\"type\":\"ai-title\",\"aiTitle\":\"New model's\"}\n").titles);
        assert_eq!(kept.newest().as_deref(), Some("Mine"));
        kept.update(read_tail("{\"type\":\"custom-title\",\"customTitle\":\"Renamed\"}\n").titles);
        assert_eq!(kept.newest().as_deref(), Some("Renamed"));
    }

    /// Every Claude Code folder is read, not only the shell's own (critique A3: sessions under
    /// another `CLAUDE_CONFIG_DIR` came only as hook events, with no title, no activity and
    /// kestrel's clock as their `since`): each `~/.claude*` folder and `$CLAUDE_CONFIG_DIR`,
    /// its sessions with their own time, and their titles from that folder's transcripts.
    #[test]
    fn sessions_from_every_claude_folder_are_seen_with_title_and_time() {
        let home = std::env::temp_dir().join(format!("kestrel-claude-dirs-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let work = home.join(".claude-work");
        let cwd = Path::new("/home/u/Projects/kestrel");
        let transcripts = work.join("projects").join(encoded(cwd));
        std::fs::create_dir_all(work.join("sessions")).unwrap();
        std::fs::create_dir_all(&transcripts).unwrap();
        std::fs::create_dir_all(home.join(".claude")).unwrap();
        std::fs::create_dir_all(home.join("other")).unwrap();
        std::fs::write(home.join(".claude.json"), "{}").unwrap();
        std::fs::write(work.join("sessions").join("261157.json"), FILE).unwrap();
        std::fs::write(
            transcripts.join("66b1cbc0.jsonl"),
            "{\"type\":\"custom-title\",\"customTitle\":\"Fix the bar\"}\n",
        )
        .unwrap();
        let env = home.join("elsewhere");
        let dirs = config_dirs_in(Some(&home), Some(env.clone()));
        assert_eq!(dirs, [home.join(".claude"), work.clone(), env.clone()]);
        // A folder with sessions is watched there; one without, for its sessions folder being
        // made (one not there yet, in the folder it would be made in); home for a new one.
        let watches = session_watches(&dirs, Some(&home));
        assert!(watches.contains(&(work.join("sessions"), Watched::Sessions)));
        assert!(watches.contains(&(home.join(".claude"), Watched::Made)));
        assert!(watches.contains(&(home.clone(), Watched::Made)));
        let files = read_files(&dirs);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].config, work);
        let t = |ms| UNIX_EPOCH + Duration::from_millis(ms);
        let mut s = merge(&files, &[], |_| true, t(1_796_186_500_000)).remove(0);
        // Its time is the session's own (statusUpdatedAt), not when kestrel read it.
        assert_eq!(s.since, t(1_796_186_429_946));
        assert_eq!(transcript_home(&s, &dirs), Some(work.clone()));
        read_transcripts(
            &mut s,
            &work,
            t(1_796_186_500_000),
            &mut Seen::default(),
            &mut Seen::default(),
        );
        assert_eq!(s.title, "Fix the bar");
        std::fs::remove_dir_all(&home).unwrap();
    }

    /// A session that says the same thing again has been in it since the first time; one its
    /// file says moved on in between starts again.
    #[test]
    fn a_status_said_again_keeps_its_since() {
        let id = "since-test";
        let ev =
            |kind: &str| parse_event(&format!(r#"{{"session":"{id}","kind":"{kind}"}}"#)).unwrap();
        push(ev("waiting"));
        let first = events()
            .into_iter()
            .find(|k| k.event.session == id)
            .unwrap();
        std::thread::sleep(Duration::from_millis(5));
        push(ev("waiting"));
        let again = events()
            .into_iter()
            .find(|k| k.event.session == id)
            .unwrap();
        assert_eq!(again.since, first.since);
        assert!(again.at > first.at);
        push(ev("working"));
        let moved = events()
            .into_iter()
            .find(|k| k.event.session == id)
            .unwrap();
        assert!(moved.since > first.since);
        push(ev("ended"));
        // Merged: a session known from its events alone keeps the first one's time.
        let t = |s| UNIX_EPOCH + Duration::from_secs(s);
        let mut k = Kept::new(ev("waiting"), t(50));
        k.since = t(10);
        assert_eq!(
            merge(&[], std::slice::from_ref(&k), |_| true, t(50))[0].since,
            t(10)
        );
        // Its file said working after that first wait: waiting since this event.
        let mut f = parse_file(FILE).unwrap();
        f.id = id.into();
        f.since = t(30);
        assert_eq!(merge(&[f], &[k], |_| true, t(50))[0].since, t(50));
    }

    #[test]
    fn a_calls_detail_is_a_few_words() {
        let v = |j: &str| serde_json::from_str::<serde_json::Value>(j).unwrap();
        assert_eq!(
            call_detail("Read", &v(r#"{"file_path":"/home/u/src/agents.rs"}"#)),
            "agents.rs"
        );
        assert_eq!(
            call_detail("WebFetch", &v(r#"{"url":"https://docs.rs/tokio/latest"}"#)),
            "docs.rs"
        );
        assert_eq!(
            call_detail(
                "Agent",
                &v(r#"{"description":"Find the bug","prompt":"..."}"#)
            ),
            "Find the bug"
        );
        assert_eq!(call_detail("mcp__x__y", &v(r#"{"query":"q"}"#)), "q");
        assert_eq!(call_detail("TodoWrite", &v(r#"{"todos":[]}"#)), "");
    }
}
