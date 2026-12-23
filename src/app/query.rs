//! Desktop state and actions for AI agents: `kestrel q <what>` (a read) and `kestrel mcp`'s tool
//! calls (`mcp [@<pid>] <tool> <json>` on the socket, `crate::mcp`). The shell holds the policy:
//! every call is refused while the session is locked or the screen is shared, and every call is
//! appended to `$XDG_STATE_HOME/kestrel/agent-audit.log`. Calls are let through by their tool's
//! effect (docs/research/EXTENSIBILITY-2026-12-14.md gap 5): reads and reversible actions at
//! once, notifications and the clipboard only when config.toml's `[agents]` allows them, and a
//! consequential action only after the user said yes on kestrel's own approval card, in the
//! prompt process (`panels::approve`): once, or for the rest of that agent's session, kept
//! until its process ends. Answers come from the state the shell already holds.

use super::*;
use crate::api::query::{Ask, rows_json, rows_text, rows_value};
use crate::api::{Effect, Query, Row};
use serde_json::{Value, json};

/// Why a call got no answer.
#[derive(Debug, PartialEq)]
pub(crate) enum No {
    /// Policy refused it (locked, shared, not allowed in config).
    Denied(String),
    /// It was not understood (an unknown query, a missing argument).
    Bad(String),
}

/// What a tool call does: its answer, `query`'s rows as JSON, and the work that does it. Its
/// whole effect is in `task`: nothing has happened until the task runs, so a call can be
/// planned, then asked about, and dropped.
pub(crate) struct Done {
    pub text: String,
    pub rows: Option<Value>,
    pub task: Task<Message>,
}

impl Done {
    /// Done, and said so.
    fn ok(task: Task<Message>) -> Self {
        Done {
            text: "ok".into(),
            rows: None,
            task,
        }
    }
}

/// One thing an agent can do through `kestrel mcp`, with what it does as the registry says
/// it (`api::Effect`) and whether it waits for the user's yes.
pub(crate) struct Tool {
    pub name: &'static str,
    pub effect: Effect,
    pub ask: Approval,
}

/// Whether a tool's call waits for the user's yes on kestrel's own card.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Approval {
    /// Done at once.
    No,
    /// Asked every time: Allow once or Deny (a destructive one is never allowed for a session).
    Once,
    /// Asked until the user allows it for the agent's session.
    Session,
}

const fn tool(name: &'static str, effect: Effect, ask: Approval) -> Tool {
    Tool { name, effect, ask }
}

/// What agents may do, in the order `tools/list` gives them: the Thing → Actions table's rows
/// an agent may reach (DESIGN-v2 §11 rule 2), never power, the lock, Settings, secrets or typing
/// into apps. `kestrel mcp` lists exactly these (`mcp::tools`), and `agent_do` acts on exactly
/// these.
///
/// A tool's name and arguments are a public interface (agents' permission lists name them,
/// `mcp__kestrel__focus_window`): as with the API's saved levels, a tool is only ever added at
/// the end, never renamed or removed, and its arguments only gain optional ones.
pub(crate) const TOOLS: [Tool; 8] = [
    tool("query", Effect::Read, Approval::No),
    // A window's default (Go to window), as `window` with `focus`.
    tool("focus_window", Effect::Reversible, Approval::No),
    // A workspace's default: shown.
    tool("switch_workspace", Effect::Reversible, Approval::No),
    // A link's or a file's default: opened in its app (Command's Open).
    tool("open", Effect::Consequential, Approval::Session),
    tool("notify", Effect::Reversible, Approval::No),
    // Reversible, but a panel opened can take the keyboard (Command and the overview at once,
    // the Desk while it has a field), so keys typed for the window in front would land there.
    tool("toggle_panel", Effect::Reversible, Approval::Session),
    // A window's actions: the table's window row (`window_menu`), Go to window first.
    tool("window", Effect::Reversible, Approval::No),
    // A window's destructive action (the table's Ctrl+D, `window_menu::Do::Close`): the window
    // asked to close, which can end what it shows; asked every time, for the window shown.
    tool("close_window", Effect::Consequential, Approval::Once),
];

/// The tool named `name`, if agents have it.
pub(crate) fn tool_named(name: &str) -> Option<&'static Tool> {
    TOOLS.iter().find(|t| t.name == name)
}

impl Tool {
    /// Whether a call of it waits for the user's yes (unless already allowed for the agent's
    /// session, where it may be).
    pub(crate) fn asks(&self) -> bool {
        self.ask != Approval::No
    }
}

// --- Grants by effect ----------------------------------------------------------------------------

/// An agent's process, with the time it started, so a pid used again by another process is
/// another agent: the parent of the process that sent the call (`kestrel mcp`, which its agent
/// starts), the sender known from the kernel (`ipc`'s SO_PEERCRED, `@<pid>` before the call),
/// never from anything the sender wrote.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Agent {
    pub pid: u32,
    start: u64,
}

impl Agent {
    /// Process `pid` as it runs now; none when it does not.
    fn of(pid: u32) -> Option<Agent> {
        let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        // Its start time: the 22nd field, the 20th after the parenthesised name.
        let start = stat
            .rsplit_once(')')?
            .1
            .split_whitespace()
            .nth(19)?
            .parse()
            .ok()?;
        Some(Agent { pid, start })
    }

    /// The agent behind the call's sender `peer`: the process that started it. None when that is
    /// init or a subreaper (the sender was handed to it when its own parent ended: no agent is
    /// behind it any more), so such a sender is never granted a session.
    fn above(peer: u32) -> Option<Agent> {
        let pid = services::agents::parent(peer)?;
        let comm = std::fs::read_to_string(format!("/proc/{pid}/comm")).unwrap_or_default();
        if pid <= 1 || matches!(comm.trim(), "systemd" | "init") {
            return None;
        }
        Agent::of(pid)
    }

    /// It still runs (its pid not yet another process's).
    fn alive(self) -> bool {
        Agent::of(self.pid) == Some(self)
    }
}

/// The tools allowed for the rest of an agent's session ("Allow for this session" on the
/// card), each kept until that agent's process ends.
static GRANTS: std::sync::Mutex<Vec<(Agent, &'static str)>> = std::sync::Mutex::new(Vec::new());

/// The calls the user allowed on the card, by their number on the socket, each with what the
/// card showed (`App::question`'s key): carried out once, when they come back to `agent_call`,
/// and only if it still holds. Only the shell puts a number here and the socket never gives one
/// twice, so nothing sent on the socket can claim one.
static ALLOWED: std::sync::Mutex<Vec<(u64, String)>> = std::sync::Mutex::new(Vec::new());

fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Whether `tool` is allowed for `agent`'s session (the grants of ended processes go).
fn granted(agent: Option<Agent>, tool: &str) -> bool {
    let mut g = lock(&GRANTS);
    g.retain(|(a, _)| a.alive());
    agent.is_some_and(|a| g.iter().any(|(b, t)| *b == a && *t == tool))
}

/// The cards waiting for the user's answer, by agent and tool: one at a time each.
static PENDING: std::sync::Mutex<Vec<(Option<Agent>, &'static str)>> =
    std::sync::Mutex::new(Vec::new());

/// How a question to the user on the card ended.
#[derive(Clone, Copy, Debug)]
enum Asked {
    Decided(crate::panels::approve::Decision),
    /// The prompt process could not be reached.
    NoPrompt,
    /// The call's asker went first.
    Gone,
}

/// `hook` (the card's question) asked of the prompt process on its socket, waited for without
/// a thread: its decision, none when the wait ran out or the card was dismissed. Dropped, its
/// connection closes, which the prompt process takes as the asker gone and drops the card.
async fn ask_prompt(hook: String) -> Asked {
    use crate::panels::approve::{Decision, decided};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let within = crate::ipc::APPROVE_DEFAULT;
    let Ok(mut s) = tokio::net::UnixStream::connect(crate::ipc::prompt_socket()).await else {
        return Asked::NoPrompt;
    };
    let line = format!("agent approve {} {hook}\n", within.as_secs());
    if s.write_all(line.as_bytes()).await.is_err() {
        return Asked::NoPrompt;
    }
    // The writing side stays open: its closing would say this asker went.
    let mut reply = String::new();
    let read = tokio::time::timeout(
        within + std::time::Duration::from_secs(5),
        s.read_to_string(&mut reply),
    )
    .await;
    match read {
        Ok(Ok(_)) => Asked::Decided(decided(&reply)),
        _ => Asked::Decided(Decision::None),
    }
}

/// Call `id` was allowed on the card: what the card showed, once.
fn allowed_once(id: u64) -> Option<String> {
    let mut v = lock(&ALLOWED);
    let at = v.iter().position(|(a, _)| *a == id);
    at.map(|i| v.remove(i).1)
}

/// A call's line, `[@<pid>] <tool> <json>`: the process that sent it (named by `ipc` from the
/// kernel, `caller_named`), the tool and its arguments.
fn call_parts(ask: &str) -> (Option<u32>, &str, &str) {
    let ask = ask.trim();
    let (pid, rest) = match ask.strip_prefix('@').and_then(|r| r.split_once(' ')) {
        Some((pid, rest)) => (pid.parse().ok(), rest.trim_start()),
        None => (None, ask),
    };
    let (tool, args) = rest.split_once(' ').unwrap_or((rest, "{}"));
    (pid, tool, args)
}

/// A window's actions an agent may take, by the name `window` takes: its row's default (Go to
/// window) and the window menu's reversible ones (`window_menu::Do`), each offered only where
/// the menu offers it for that window now (pin only while not fullscreen; a move to a
/// workspace it is not on).
pub(crate) const WINDOW_ACTIONS: [&str; 5] = ["focus", "fullscreen", "float", "pin", "move"];

pub(crate) use crate::api::names::AGENT_PANELS;

/// How many notifications a query gives when it names no number, and at most.
const NOTES_DEFAULT: usize = 10;
const NOTES_MAX: usize = 50;
/// The most of a copied text a query gives.
const CLIP_MAX: usize = 4096;

impl App {
    /// Why agents get nothing now: the session is locked, or the screen is shared, recorded or
    /// mirrored (the same signs that hold banners back, `sharing_quiet`, whatever that setting).
    pub(crate) fn agents_refused(&self) -> Option<&'static str> {
        if self.live.locked {
            Some("the session is locked")
        } else if !self.privacy.screen.is_empty()
            || self.hypr.screencast
            || self.hypr.recording.is_some()
            || self.hypr.mirrored
        {
            Some("the screen is shared")
        } else {
            None
        }
    }

    /// `kestrel q <what> [n] [--json] [--head]`, numbered by the socket (and read there,
    /// `api::query::parse`): answered with one tab-separated line per item (`--head` adds the
    /// field names first), or a JSON array.
    pub(crate) fn query(&mut self, id: u64, ask: Ask) -> Task<Message> {
        let result = match self.agents_refused() {
            Some(why) => Err(No::Denied(why.into())),
            None => self.read(ask.query, ask.n),
        };
        let (status, reply) = match result {
            Ok(rows) if ask.json => ("ok", rows_json(&rows)),
            Ok(rows) => ("ok", rows_text(&rows, ask.head)),
            Err(No::Denied(why)) => ("denied", format!("denied: {why}")),
            Err(No::Bad(why)) => ("error", format!("error: {why}")),
        };
        audit(&format!("q {}", ask.query.name()), &Value::Null, status);
        crate::ipc::answer(id, reply);
        Task::none()
    }

    /// An agent's tool call from `kestrel mcp` (`mcp [@<pid>] <tool> <json>`, numbered `id` by
    /// the socket): answered with one line of JSON, `{"status": "ok" | "denied" | "error",
    /// "text": …}`, with `"rows"` (the same rows as JSON objects) for a `query`. A call whose
    /// tool asks (`Tool::asks`) and is not allowed for its agent's session is put to the user
    /// first (`ask_user`), and comes back here once allowed.
    pub(crate) fn agent_call(&mut self, id: u64, ask: &str) -> Task<Message> {
        let (pid, tool, args) = call_parts(ask);
        let agent = pid.and_then(Agent::above);
        // The user's yes on the card, used once: this call is carried out now.
        let allowed = allowed_once(id);
        // Allowed, but its caller has gone meanwhile: nothing is done for nobody.
        if allowed.is_some() && !crate::ipc::waiting(id) {
            return Task::none();
        }
        // Args that are not JSON are said as that: read as nothing, the tool answered with a
        // misleading "summary is empty" (QA 2026-12-05).
        let parsed: Result<Value, String> =
            serde_json::from_str(args).map_err(|e| format!("args: {e}"));
        let args = parsed.as_ref().map_or(Value::Null, Clone::clone);
        let result = match (self.agents_refused(), parsed) {
            (Some(why), _) => Err(No::Denied(why.into())),
            (None, Err(why)) => Err(No::Bad(why)),
            // Allowed on the card, for what the card showed: not if that changed since (another
            // window at the address, a window retitled or of another app).
            (None, Ok(_))
                if allowed
                    .as_ref()
                    .is_some_and(|k| *k != self.question(tool, &args).2) =>
            {
                Err(No::Denied(format!(
                    "{tool}: what the user allowed has changed since, so nothing was done"
                )))
            }
            (None, Ok(_)) => match (tool_named(tool), self.agent_do(tool, &args)) {
                // Planned from the live state, then put to the user (its task dropped unrun).
                (Some(t), Ok(_)) if t.asks() && allowed.is_none() && !granted(agent, t.name) => {
                    return self.ask_user(id, ask, agent, t, &args);
                }
                (_, r) => r,
            },
        };
        let (status, text, rows, task) = match result {
            Ok(d) => ("ok", d.text, d.rows, d.task),
            Err(No::Denied(why)) => ("denied", why, None, Task::none()),
            Err(No::Bad(why)) => ("error", why, None, Task::none()),
        };
        audit(tool, &args, status);
        let mut answer = json!({ "status": status, "text": text });
        if let Some(rows) = rows {
            answer["rows"] = rows;
        }
        crate::ipc::answer(id, answer.to_string());
        task
    }

    /// Call `id` (`line` as it came) put to the user on kestrel's own approval card, drawn by
    /// the prompt process (`panels::approve`, the one surface no app can cover or imitate):
    /// allowed once, for the agent's session (kept in `GRANTS` until its process ends), or
    /// denied. An allowed call comes back to `agent_call` by its number and is carried out
    /// then, from the live state, the lock and sharing checked again; a denied or unanswered one
    /// is answered with why.
    fn ask_user(
        &self,
        id: u64,
        line: &str,
        agent: Option<Agent>,
        t: &'static Tool,
        args: &Value,
    ) -> Task<Message> {
        use crate::panels::approve::{self, Decision};
        let session = agent.and_then(|a| self.coding.sessions.iter().find(|s| s.pid == a.pid));
        let cwd = session
            .map(|s| s.cwd.clone())
            .or_else(|| agent.and_then(|a| std::fs::read_link(format!("/proc/{}/cwd", a.pid)).ok()))
            .unwrap_or_default();
        // Its name as Claude Code shows it (never its id), as a hook's card says it.
        let label = session
            .map(|s| {
                if s.title.is_empty() {
                    s.name.clone()
                } else {
                    s.title.clone()
                }
            })
            .unwrap_or_default();
        let (question, detail, shown) = self.question(t.name, args);
        let hook = json!({
            "tool_name": t.name,
            "tool_input": args,
            "cwd": cwd,
            approve::SESSION_LABEL: label,
            // The session may be granted the tool only when its process is known, and never a
            // destructive one.
            approve::ASK_KIND: if agent.is_some() && t.ask == Approval::Session {
                approve::ASK_SESSION
            } else {
                approve::ASK_ONCE
            },
            approve::ASK_QUESTION: question,
            approve::ASK_DETAIL: detail,
        })
        .to_string();
        let (line, name, logged) = (line.to_string(), t.name, args.clone());
        // One card at a time per agent and tool: a second ask while one waits is refused.
        {
            let mut pending = lock(&PENDING);
            if pending.contains(&(agent, name)) {
                drop(pending);
                let why = "the user has not answered this agent's last call of this tool yet";
                audit(name, &logged, "denied");
                crate::ipc::answer(id, json!({ "status": "denied", "text": why }).to_string());
                return Task::none();
            }
            pending.push((agent, name));
        }
        Task::perform(
            async move {
                // The card goes with the call: its asker gone (the agent cancelled it or
                // ended), the question to the prompt process is dropped, which drops the card.
                tokio::select! {
                    asked = ask_prompt(hook) => asked,
                    () = crate::ipc::asker_gone(id) => Asked::Gone,
                }
            },
            move |asked| {
                lock(&PENDING).retain(|p| *p != (agent, name));
                let d = match asked {
                    Asked::Decided(d) => d,
                    // Nobody to answer: nothing to say, nothing done.
                    Asked::Gone => return Message::Batch(Vec::new()),
                    Asked::NoPrompt => Decision::None,
                };
                // A yes for a caller that went meanwhile does nothing.
                if !crate::ipc::waiting(id) {
                    return Message::Batch(Vec::new());
                }
                let why = match (d, asked) {
                    (Decision::Allow | Decision::AllowSession, _) => {
                        if d == Decision::AllowSession
                            && t.ask == Approval::Session
                            && let Some(a) = agent
                        {
                            let mut g = lock(&GRANTS);
                            if !g.contains(&(a, name)) {
                                g.push((a, name));
                            }
                        }
                        lock(&ALLOWED).push((id, shown));
                        return Message::Asked(id, crate::api::Question::Mcp(line));
                    }
                    (Decision::Deny, _) => "the user denied it",
                    (Decision::None, Asked::NoPrompt) => {
                        "kestrel's prompt process is not running, so the user could not be asked"
                    }
                    (Decision::None, _) => "the user did not answer",
                };
                audit(name, &logged, "denied");
                crate::ipc::answer(id, json!({ "status": "denied", "text": why }).to_string());
                Message::Batch(Vec::new())
            },
        )
    }

    /// What the card asks of a call of `tool` with `args`, what it shows under the question
    /// (the link or path; the window's title), and what must still hold when the call is carried
    /// out once allowed (the target; the window's address, app and title).
    fn question(&self, tool: &str, args: &Value) -> (String, String, String) {
        let text = |k: &str| args.get(k).and_then(Value::as_str).unwrap_or("").trim();
        match tool {
            "open" => {
                let target = text("target");
                let lower = target.to_ascii_lowercase();
                let q = if lower.starts_with("https://") || lower.starts_with("http://") {
                    "Open this link?"
                } else if openable(target).is_ok_and(|p| std::path::Path::new(&p).is_dir()) {
                    "Open this folder?"
                } else {
                    "Open this file?"
                };
                (q.into(), target.into(), target.into())
            }
            "close_window" => {
                let address = text("address");
                match self.hypr.windows.iter().find(|w| w.address == address) {
                    Some(w) => (
                        crate::panels::window_menu::Do::Close
                            .confirm(w)
                            .unwrap_or_else(|| "Close this window?".into()),
                        w.title.clone(),
                        format!("{address}\n{}\n{}", w.class, w.title),
                    ),
                    None => ("Close this window?".into(), address.into(), address.into()),
                }
            }
            "toggle_panel" => {
                let panel = text("panel");
                let name = match panel {
                    "command" | "launcher" => "Command",
                    "desk" | "control" => "the Desk",
                    "overview" => "the overview",
                    "monitor" | "system" => "what runs, in Command",
                    "wallpaper" => "the wallpaper picker",
                    "media" => "the Desk's Now",
                    "calendar" | "weather" => "the Desk's Today",
                    "notifications" => "the Desk's notifications",
                    other => other,
                };
                (
                    format!("Open or close {name}?"),
                    "It may take the keyboard while it is open".into(),
                    panel.into(),
                )
            }
            _ => (format!("Allow {tool}?"), args.to_string(), args.to_string()),
        }
    }

    /// What tool `tool` does with `args`: its answer and the work that does it (`Done`), read
    /// from the live state; nothing acts here.
    pub(crate) fn agent_do(&mut self, tool: &str, args: &Value) -> Result<Done, No> {
        use crate::panels::window_menu::{self, Do};
        use services::compositor::Action;
        let text = |k: &str| args.get(k).and_then(Value::as_str).map(str::trim);
        let done = |a: Action| Ok(Done::ok(Task::done(Message::Dispatch(a))));
        let window = |address: &str| {
            self.hypr
                .windows
                .iter()
                .find(|w| w.address == address)
                .ok_or_else(|| No::Bad(format!("no window {address}")))
        };
        match tool {
            "query" => {
                let what = text("what").unwrap_or("");
                let Some(q) = Query::named(what) else {
                    return Err(No::Bad(format!(
                        "what: one of {}",
                        crate::api::query::names()
                    )));
                };
                let n = args.get("n").and_then(Value::as_u64).map(|n| n as usize);
                let rows = self.read(q, n)?;
                let out = rows_text(&rows, true);
                Ok(Done {
                    text: if out.is_empty() { "(none)".into() } else { out },
                    rows: Some(rows_value(&rows)),
                    task: Task::none(),
                })
            }
            // One path: focus_window is the window row's default.
            "window" | "focus_window" => {
                let w = window(text("address").unwrap_or(""))?;
                let action = match tool {
                    "focus_window" => "focus",
                    _ => text("action").unwrap_or("focus"),
                };
                let ws = args.get("workspace").and_then(Value::as_i64);
                let can = window_menu::list(w, &window_menu::Places::of(&self.hypr));
                let d = match action {
                    "focus" => return done(Action::FocusWindow(w.address.clone())),
                    "fullscreen" => Some(Do::Fullscreen),
                    "float" => Some(Do::Float),
                    "pin" => Some(Do::Pin),
                    "move" => can.iter().copied().find(|d| {
                        matches!(d, Do::MoveTo(id) | Do::ToMonitor(id, _)
                            if Some(i64::from(*id)) == ws)
                    }),
                    other => {
                        return Err(No::Bad(format!(
                            "action {other}: one of {}",
                            WINDOW_ACTIONS.join(", ")
                        )));
                    }
                };
                match d.filter(|d| can.contains(d)) {
                    Some(d) => {
                        let task = crate::app::route::perform(self, d.act::<()>(w), |()| {
                            Message::Batch(Vec::new())
                        });
                        Ok(Done::ok(task))
                    }
                    None if action == "move" => Err(No::Bad(match ws {
                        Some(ws) => format!("the window can't move to workspace {ws}"),
                        None => "move needs a workspace".into(),
                    })),
                    None => Err(No::Bad(format!("the window can't {action} now"))),
                }
            }
            "close_window" => {
                let w = window(text("address").unwrap_or(""))?;
                let task = crate::app::route::perform(self, Do::Close.act::<()>(w), |()| {
                    Message::Batch(Vec::new())
                });
                Ok(Done::ok(task))
            }
            "switch_workspace" => match args.get("id").and_then(Value::as_i64) {
                Some(id @ 1..=100) => done(Action::FocusWorkspace(id as i32)),
                _ => Err(No::Bad(
                    "id must be a workspace number from 1 to 100".into(),
                )),
            },
            "open" => {
                let target = openable(text("target").unwrap_or(""))?;
                done(Action::Open(target))
            }
            "notify" => {
                let summary = clip_chars(text("summary").unwrap_or(""), 200);
                if summary.is_empty() {
                    return Err(No::Bad("summary is empty".into()));
                }
                let body = clip_chars(text("body").unwrap_or(""), 1000);
                // Shown when the call is carried out (its task), never while it is planned.
                let said = Said::AgentNotice(Notice::new(summary, body));
                Ok(Done::ok(Task::done(Message::Say(Box::new(said)))))
            }
            "toggle_panel" => {
                let panel = text("panel").unwrap_or("");
                // `keys` was refused while it showed every key the user pressed on screen; it is the
                // shortcuts list now (Command's Shortcuts scope), and agents may open it.
                match crate::panels::registry::named(panel)
                    .filter(|_| AGENT_PANELS.contains(&panel))
                {
                    Some(p) => Ok(Done::ok(Task::done(Message::Command(
                        crate::api::Command::Toggle(p),
                    )))),
                    None => Err(No::Bad(format!(
                        "panel must be one of {}",
                        AGENT_PANELS.join(", ")
                    ))),
                }
            }
            other => Err(No::Bad(format!("unknown tool {other}"))),
        }
    }

    /// `kestrel subscribe`: its topics' rows first (a private one held, saying why, while the
    /// session is locked, the screen shared or `[agents]` does not allow it), then their
    /// events (`api::event::Hub::subscribe`).
    pub(crate) fn subscribe(&self, sub: crate::api::event::Subscriber) {
        // Agents' subscribers held from now if agents are refused now.
        self.hold_agents();
        let refused = self.agents_refused();
        crate::api::event::hub().subscribe(sub, |q| {
            match refused.or(self.private_refused(q)).filter(|_| q.private()) {
                Some(why) => Err(why),
                None => Ok(self.rows(q, None)),
            }
        });
    }

    /// After every turn: each read's rows to whoever listens to them (Lua's `<read>-rows`
    /// handlers, `kestrel subscribe`) when they changed, and private topics held from
    /// subscribers while the session is locked or the screen shared (then sent whole again).
    /// With nobody listening to anything, one atomic load.
    pub(crate) fn publish(&self) {
        let hub = crate::api::event::hub();
        if !hub.anyone() {
            return;
        }
        hub.sweep();
        // Before the private topics: their rows sent whole again go to agents only once
        // agents are no longer refused.
        self.hold_agents();
        for q in hub.private_subscribed() {
            let why = self.agents_refused().or(self.private_refused(q));
            if hub.hold(q, why) {
                hub.resume(q, self.rows(q, None));
            }
        }
        for q in hub.rows_wanted() {
            // The clipboard's text is read from its file: only when its newest entry changed.
            if q == Query::Clipboard
                && hub.same_source(q, services::clips::latest_text().map(|e| e.id))
            {
                continue;
            }
            hub.rows(q, self.rows(q, None));
        }
    }

    /// Agents' subscribers (`kestrel mcp`'s) held while agents are refused, every topic, so not
    /// even the timing of a change reaches them; when that ends, their topics' rows sent whole
    /// again (a private one only as `[agents]` allows, the rest by the private hold).
    fn hold_agents(&self) {
        let hub = crate::api::event::hub();
        if hub.hold_agents(self.agents_refused()) {
            for q in hub.agent_topics() {
                if !q.private() {
                    hub.resume_agents(q, self.rows(q, None));
                }
            }
        }
    }

    /// Why private read `q` is not given (config.toml's `[agents]` has not allowed it), if so.
    pub(crate) fn private_refused(&self, q: Query) -> Option<&'static str> {
        match q {
            Query::Notifications if !self.config.agents.allow_notifications => {
                Some("notifications are private ([agents] allow_notifications = true allows them)")
            }
            Query::Clipboard if !self.config.agents.allow_clipboard => {
                Some("the clipboard is private ([agents] allow_clipboard = true allows it)")
            }
            _ => None,
        }
    }

    /// Read `q` as scripts and agents may have it: a private read only as `[agents]` allows.
    pub(crate) fn read(&self, q: Query, n: Option<usize>) -> Result<Vec<Row>, No> {
        match self.private_refused(q) {
            Some(why) => Err(No::Denied(why.into())),
            None => Ok(self.rows(q, n)),
        }
    }

    /// The items of read `q` (`n`: how many notifications), from the shell's own state, with
    /// no policy (`read` has it), each row's fields in the registry's order (`Query::row`).
    pub(crate) fn rows(&self, q: Query, n: Option<usize>) -> Vec<Row> {
        let s = |v: &str| Value::String(v.to_string());
        match q {
            Query::Windows => self
                .hypr
                .windows
                .iter()
                .map(|w| {
                    let workspace = if w.special.is_empty() {
                        json!(w.workspace)
                    } else {
                        s(&w.special)
                    };
                    q.row([
                        s(&w.address),
                        s(&w.class),
                        s(&w.title),
                        workspace,
                        json!(w.address == self.hypr.window_address),
                        json!(w.pid),
                    ])
                })
                .collect(),
            Query::Workspaces => self
                .hypr
                .workspaces
                .iter()
                .map(|ws| {
                    let shown = self
                        .hypr
                        .active
                        .iter()
                        .any(|(m, id)| *m == ws.monitor && *id == ws.id);
                    q.row([
                        json!(ws.id),
                        s(&ws.monitor),
                        json!(ws.windows),
                        json!(shown),
                        s(&ws.app),
                    ])
                })
                .collect(),
            Query::Monitors => self
                .outputs
                .iter()
                .map(|o| {
                    let of = |v: &[(String, i32)]| {
                        v.iter().find(|(m, _)| *m == o.name).map(|(_, id)| *id)
                    };
                    let scale = self
                        .hypr
                        .scales
                        .iter()
                        .find(|(m, _)| *m == o.name)
                        .map_or(1.0, |(_, s)| *s);
                    q.row([
                        s(&o.name),
                        json!(o.size.width.round() as i64),
                        json!(o.size.height.round() as i64),
                        json!(scale),
                        json!(of(&self.hypr.active)),
                        json!(o.name == self.hypr.focused_monitor),
                    ])
                })
                .collect(),
            Query::Media => self
                .media
                .players
                .iter()
                .map(|p| {
                    q.row([
                        s(&p.identity),
                        s(if p.playing { "playing" } else { "paused" }),
                        s(&p.title),
                        s(&p.artist),
                    ])
                })
                .collect(),
            Query::Health => services::health::snapshot()
                .into_iter()
                .map(|e| {
                    q.row([
                        s(e.name),
                        s(e.state.label()),
                        json!(e.restarts),
                        s(&e.error.map(|(why, _)| why).unwrap_or_default()),
                    ])
                })
                .collect(),
            Query::Theme => {
                let c = &self.scheme;
                let wallpaper = self
                    .live
                    .current
                    .as_ref()
                    .map(|(p, _)| p.to_string_lossy().into_owned())
                    .or_else(|| self.config.wallpaper.clone())
                    .unwrap_or_default();
                vec![q.row([
                    s(&wallpaper),
                    s(&hex(c.accent)),
                    s(&hex(c.on_accent)),
                    s(&hex(c.base)),
                    s(&hex(c.raised)),
                    s(&hex(c.ink)),
                    s(&hex(c.ink_dim)),
                    s(&hex(c.good)),
                    s(&hex(c.warn)),
                    s(&hex(c.bad)),
                    s(&hex(c.info)),
                ])]
            }
            Query::Notifications => self
                .notes
                .list
                .iter()
                .rev()
                .take(n.unwrap_or(NOTES_DEFAULT).min(NOTES_MAX))
                .map(|n| {
                    let at: chrono::DateTime<chrono::Local> = n.time.into();
                    q.row([s(&at.format("%H:%M").to_string()), s(&n.app), s(&n.summary)])
                })
                .collect(),
            // Entries a password manager marks secret are never kept (services::clipboard).
            Query::Clipboard => services::clips::latest_text()
                .and_then(|e| Some((services::clips::head(e.id, CLIP_MAX)?, e.time)))
                .map(|(bytes, time)| {
                    let text = String::from_utf8_lossy(&bytes);
                    let at = chrono::DateTime::from_timestamp(time as i64, 0)
                        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
                        .unwrap_or_default();
                    q.row([s(&at), s(text.trim_end_matches('\u{FFFD}'))])
                })
                .into_iter()
                .collect(),
            Query::Devices => self
                .bt
                .devices
                .iter()
                .map(|d| q.row([s(&d.name), s(&d.icon), json!(d.connected), json!(d.battery)]))
                .collect(),
            Query::Power => vec![q.row([
                json!(self.power.has_battery),
                json!(self.power.percent.round() as i64),
                json!(self.power.has_battery && !self.power.on_battery),
                s(self.power.profile.map_or("", |p| p.as_str())),
            ])],
            Query::Network => {
                use services::network::{Connectivity, Link};
                let n = &self.net;
                let link = match n.link {
                    Link::Wifi => "wifi",
                    Link::Wired => "wired",
                    Link::None => "none",
                };
                let online = match n.connectivity {
                    Connectivity::Full => true,
                    Connectivity::Unknown => n.link != Link::None,
                    _ => false,
                };
                let wifi = n.link == Link::Wifi;
                vec![q.row([
                    s(link),
                    s(n.ssid.as_deref().filter(|_| wifi).unwrap_or("")),
                    if wifi { json!(n.strength) } else { json!(null) },
                    json!(n.wifi_enabled),
                    json!(online),
                ])]
            }
            Query::Audio => {
                let row = |kind: &str, d: &services::audio::Device| {
                    q.row([
                        s(kind),
                        s(&d.description),
                        json!((d.volume * 100.0).round() as i64),
                        json!(d.muted),
                    ])
                };
                self.audio
                    .sink()
                    .map(|d| row("output", d))
                    .into_iter()
                    .chain(self.audio.source().map(|d| row("input", d)))
                    .collect()
            }
            Query::Switches => {
                let (dnd_until, caffeine_until) =
                    crate::state::get(|st| (st.toggles.dnd_until, st.toggles.caffeine_until));
                let airplane = !self.net.wifi_enabled && !self.bt.powered;
                let until =
                    |on: bool, t: Option<u64>| t.filter(|_| on).map_or(json!(null), |t| json!(t));
                let mut v = vec![
                    q.row([s("wifi"), json!(self.net.wifi_enabled), json!(null)]),
                    q.row([s("bluetooth"), json!(self.bt.powered), json!(null)]),
                    q.row([s("airplane"), json!(airplane), json!(null)]),
                    q.row([
                        s("dnd"),
                        json!(self.switches.dnd),
                        until(self.switches.dnd, dnd_until),
                    ]),
                    q.row([
                        s("night-light"),
                        json!(self.switches.night_light),
                        json!(null),
                    ]),
                    q.row([
                        s("caffeine"),
                        json!(self.switches.caffeine),
                        until(self.switches.caffeine, caffeine_until),
                    ]),
                    q.row([s("game-mode"), json!(self.switches.game_mode), json!(null)]),
                    q.row([s("present"), json!(self.hypr.mirrored), json!(null)]),
                ];
                if let Some(on) = self.vpn.warp {
                    v.push(q.row([s("warp"), json!(on), json!(null)]));
                }
                if let Some(on) = self.vpn.tailscale {
                    v.push(q.row([s("tailscale"), json!(on), json!(null)]));
                }
                v
            }
            Query::Wallpaper => {
                let (state, reason, path) = self.wallpaper_state();
                vec![q.row([s(state), s(&reason), s(&path)])]
            }
            Query::Agents => self
                .coding
                .sessions
                .iter()
                .map(|a| {
                    let secs = |t: std::time::SystemTime| {
                        t.duration_since(std::time::UNIX_EPOCH)
                            .map_or(0, |d| d.as_secs())
                    };
                    let since = secs(a.since);
                    let d = self.coding.details.get(&a.id);
                    let limits = d.and_then(|d| d.limits.as_ref());
                    // Whole percent, as Claude Code's own line shows them (rounded down).
                    let pct = |p: Option<f32>| json!(p.map(|p| p.floor() as i64));
                    let window = |w: Option<services::agents::Window>| {
                        (pct(w.map(|w| w.used)), json!(w.map(|w| secs(w.resets_at))))
                    };
                    let (five, five_resets) = window(limits.and_then(|l| l.five_hour));
                    let (seven, seven_resets) = window(limits.and_then(|l| l.seven_day));
                    q.row([
                        s(&a.id),
                        s(&a.project()),
                        s(&a.cwd.to_string_lossy()),
                        s(&a.label()),
                        s(a.status.name()),
                        json!(since),
                        s(&a.message),
                        s(&a.tool),
                        json!(a.pid),
                        s(a.herdr_pane.as_deref().unwrap_or_default()),
                        pct(d.and_then(|d| d.context)),
                        s(d.map_or("", |d| d.account.as_str())),
                        five,
                        five_resets,
                        seven,
                        seven_resets,
                        s(d.map_or("", |d| d.agent.as_str())),
                        s(d.map_or("", |d| d.summary.as_str())),
                    ])
                })
                .collect(),
        }
    }
}

/// A colour as `#rrggbb`.
fn hex(c: crate::theme::Color) -> String {
    let [r, g, b, _] = c.into_rgba8();
    format!("#{r:02x}{g:02x}{b:02x}")
}

/// At most `max` characters of `s`.
fn clip_chars(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

/// What `open` may open: a web link, or a file or folder that is there and is not a program
/// (a program opened "with its default app" could run). Other link schemes go to whatever
/// handler claims them, so they are refused.
pub(crate) fn openable(target: &str) -> Result<String, No> {
    use std::os::unix::fs::PermissionsExt;
    if target.is_empty() || target.chars().any(char::is_control) {
        return Err(No::Bad("target must be a link or a path".into()));
    }
    let lower = target.to_ascii_lowercase();
    if lower.starts_with("https://") || lower.starts_with("http://") {
        return Ok(target.to_string());
    }
    let path = if let Some(rest) = target.strip_prefix("~/") {
        std::path::PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(rest)
    } else if let Some(p) = target.strip_prefix("file://") {
        std::path::PathBuf::from(services::open::percent_decode(p))
    } else if target.starts_with('/') {
        std::path::PathBuf::from(target)
    } else {
        return Err(No::Bad(
            "target must be an http(s) link or an absolute path".into(),
        ));
    };
    let meta = std::fs::metadata(&path).map_err(|e| No::Bad(format!("{}: {e}", path.display())))?;
    if meta.is_file() && meta.permissions().mode() & 0o111 != 0 {
        return Err(No::Denied(format!("{} is a program", path.display())));
    }
    Ok(path.to_string_lossy().into_owned())
}

/// The audit log: one line per call (time, tool, its arguments shortened, the result),
/// moved aside to `agent-audit.log.1` once it passes 1 MiB. Written by the disk writer.
fn audit(tool: &str, args: &Value, status: &'static str) {
    let line = audit_line(chrono::Local::now(), tool, args, status);
    crate::disk::write(move || {
        let dir = crate::config::state_dir();
        let path = dir.join("agent-audit.log");
        if let Err(e) = append_bounded(&path, &line, AUDIT_MAX) {
            log::warn!("{}: {e}", path.display());
        }
    });
}

/// How big the audit log grows before it is moved aside.
const AUDIT_MAX: u64 = 1 << 20;

/// One audit line: `time<TAB>tool<TAB>args<TAB>result`, the arguments at most 120 characters.
pub(crate) fn audit_line(
    at: chrono::DateTime<chrono::Local>,
    tool: &str,
    args: &Value,
    status: &str,
) -> String {
    let args = if args.is_null() {
        String::new()
    } else {
        args.to_string()
    };
    let mut short = crate::api::query::cell(&Value::String(args));
    if short.chars().count() > 120 {
        short = short.chars().take(119).collect::<String>() + "…";
    }
    format!(
        "{}\t{}\t{short}\t{status}\n",
        at.format("%Y-%m-%dT%H:%M:%S%z"),
        crate::api::query::cell(&Value::String(tool.to_string()))
    )
}

/// Appends `line` to `path`, first moving a file past `max` bytes to `<path>.1`.
pub(crate) fn append_bounded(path: &std::path::Path, line: &str, max: u64) -> std::io::Result<()> {
    use std::io::Write;
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    if std::fs::metadata(path).is_ok_and(|m| m.len() >= max) {
        let mut old = path.as_os_str().to_owned();
        old.push(".1");
        std::fs::rename(path, old)?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)?
        .write_all(line.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A destructive tool is never allowed for a session; a consequential one always asks.
    #[test]
    fn what_can_destroy_is_asked_every_time() {
        for t in &TOOLS {
            if t.name == "close_window" {
                assert_eq!(t.ask, Approval::Once);
            }
            if t.effect == Effect::Consequential {
                assert!(t.asks(), "{}", t.name);
            }
        }
    }

    /// A call names its agent first, or no one (then it is never granted for a session).
    #[test]
    fn a_call_line_names_its_agent_tool_and_arguments() {
        assert_eq!(
            call_parts("@42 open {\"target\":\"/\"}"),
            (Some(42), "open", "{\"target\":\"/\"}")
        );
        assert_eq!(call_parts("query {}"), (None, "query", "{}"));
        assert_eq!(call_parts("@x notify {}"), (None, "notify", "{}"));
        assert_eq!(call_parts("@7 query"), (Some(7), "query", "{}"));
    }

    #[test]
    fn open_takes_web_links_and_paths_but_no_programs_or_other_schemes() {
        assert!(openable("https://example.org/a b").is_ok());
        assert!(matches!(openable("steam://run/1"), Err(No::Bad(_))));
        assert!(matches!(openable("relative/file"), Err(No::Bad(_))));
        assert!(matches!(openable("/bin/sh"), Err(No::Denied(_))));
        assert!(matches!(openable("/no/such/file"), Err(No::Bad(_))));
        assert!(openable("/").is_ok());
        assert!(matches!(openable("https://x\n"), Err(No::Bad(_))));
    }

    #[test]
    fn the_audit_log_is_one_short_line_a_call_and_moves_aside_past_its_size() {
        let at = chrono::Local::now();
        let long = json!({ "summary": "x".repeat(500) });
        let line = audit_line(at, "notify", &long, "ok");
        assert!(line.ends_with("\tok\n"));
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.chars().count() < 200);
        let dir = std::env::temp_dir().join(format!("kestrel-audit-{}", std::process::id()));
        let path = dir.join("agent-audit.log");
        let _ = std::fs::remove_dir_all(&dir);
        append_bounded(&path, "one\n", 8).unwrap();
        append_bounded(&path, "two\n", 8).unwrap();
        append_bounded(&path, "three\n", 8).unwrap();
        assert_eq!(std::fs::read_to_string(&path).unwrap(), "three\n");
        assert_eq!(
            std::fs::read_to_string(dir.join("agent-audit.log.1")).unwrap(),
            "one\ntwo\n"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
