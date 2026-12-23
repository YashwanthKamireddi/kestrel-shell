//! herdr, the terminal workspace for coding agents, through its own socket API
//! (`~/.config/herdr/herdr.sock`: one JSON request per line, answered with one line echoing
//! its `id`; methods and params from `herdr api schema --json`). Used to open agent sessions
//! in it, to go to the pane a session runs in, to hand a session text or a path (`paste`), to
//! follow every agent it runs (`agent_stream`, its event subscription), to read what a pane
//! printed (`read`) and to wait for a pane to print a text (`printed`).

use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// herdr's socket (`$HERDR_SOCKET`, else ~/.config/herdr/herdr.sock).
pub fn socket() -> PathBuf {
    if let Some(p) = std::env::var_os("HERDR_SOCKET") {
        return PathBuf::from(p);
    }
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default()
        .join("herdr/herdr.sock")
}

/// Whether herdr's server is running (its socket is there).
pub fn running() -> bool {
    socket().exists()
}

/// One request: its `result`, or why not (herdr's error message, or the socket's).
pub async fn call(method: &str, params: Value) -> Result<Value, String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let mut s = tokio::net::UnixStream::connect(socket())
        .await
        .map_err(|e| format!("herdr: {e}"))?;
    let req = json!({ "id": "kestrel", "method": method, "params": params });
    s.write_all(format!("{req}\n").as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut line = String::new();
    tokio::time::timeout(
        std::time::Duration::from_secs(5),
        BufReader::new(s).read_line(&mut line),
    )
    .await
    .map_err(|_| "herdr did not answer".to_string())?
    .map_err(|e| e.to_string())?;
    answer(&line)
}

/// A response line's `result`, or its error's message.
pub fn answer(line: &str) -> Result<Value, String> {
    let v: Value = serde_json::from_str(line.trim()).map_err(|e| e.to_string())?;
    if let Some(e) = v.get("error") {
        return Err(e
            .get("message")
            .and_then(Value::as_str)
            .unwrap_or("herdr refused")
            .to_string());
    }
    v.get("result")
        .cloned()
        .ok_or_else(|| "a broken answer".to_string())
}

/// The id of the workspace labelled `label` in a `workspace.list` result.
pub fn workspace_labelled(list: &Value, label: &str) -> Option<String> {
    list.get("workspaces")?
        .as_array()?
        .iter()
        .find(|w| w.get("label").and_then(Value::as_str) == Some(label))?
        .get("workspace_id")?
        .as_str()
        .map(str::to_string)
}

/// `command` run in a new tab of the workspace named after `dir`'s folder (made when there is
/// none), in `dir`, focused.
pub async fn open(dir: &Path, command: Vec<String>) -> Result<(), String> {
    let label = dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let cwd = dir.to_string_lossy().into_owned();
    let list = call("workspace.list", json!({})).await?;
    let workspace = match workspace_labelled(&list, &label) {
        Some(w) => w,
        None => call(
            "workspace.create",
            json!({ "cwd": cwd, "label": label, "focus": true }),
        )
        .await?
        .pointer("/workspace/workspace_id")
        .and_then(Value::as_str)
        .map(str::to_string)
        .ok_or_else(|| "herdr made no workspace".to_string())?,
    };
    call(
        "layout.apply",
        json!({
            "workspace_id": workspace,
            "tab_label": "claude",
            "focus": true,
            "root": { "type": "pane", "cwd": cwd, "command": command },
        }),
    )
    .await?;
    call("workspace.focus", json!({ "workspace_id": workspace })).await?;
    Ok(())
}

/// A herdr workspace, as `workspace.list` reports it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Workspace {
    pub id: String,
    pub label: String,
    /// Its place in herdr's list (from 1).
    pub number: u64,
    /// The one herdr shows.
    pub focused: bool,
    pub tabs: u64,
    /// What its agents do: idle, working, blocked, done or unknown.
    pub status: String,
}

/// The workspaces in a `workspace.list` result, in herdr's order.
pub fn workspaces_in(list: &Value) -> Vec<Workspace> {
    let mut v: Vec<Workspace> = list
        .get("workspaces")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|w| {
            let s = |k: &str| w.get(k).and_then(Value::as_str).unwrap_or_default();
            let n = |k: &str| w.get(k).and_then(Value::as_u64).unwrap_or_default();
            Some(Workspace {
                id: w.get("workspace_id")?.as_str()?.to_string(),
                label: s("label").to_string(),
                number: n("number"),
                focused: w.get("focused").and_then(Value::as_bool).unwrap_or(false),
                tabs: n("tab_count"),
                status: s("agent_status").to_string(),
            })
        })
        .collect();
    v.sort_by_key(|w| w.number);
    v
}

/// herdr's workspaces; none when its server is not running.
pub async fn workspaces() -> Vec<Workspace> {
    if !tokio::task::spawn_blocking(running).await.unwrap_or(false) {
        return Vec::new();
    }
    match call("workspace.list", json!({})).await {
        Ok(list) => workspaces_in(&list),
        Err(e) => {
            log::warn!("herdr: workspace.list: {e}");
            Vec::new()
        }
    }
}

/// Focuses workspace `id` in herdr.
pub async fn focus_workspace(id: &str) -> Result<(), String> {
    call("workspace.focus", json!({ "workspace_id": id }))
        .await
        .map(|_| ())
}

/// Focuses pane `id` in herdr.
pub async fn focus_pane(id: &str) -> Result<(), String> {
    call("pane.focus", json!({ "pane_id": id }))
        .await
        .map(|_| ())
}

/// `text` given to the coding agent in pane `id` as a paste, for the user to send (P4). What is
/// guaranteed:
/// - no control character reaches the pane but newline and tab (`pasteable`): no escape
///   sequence, so nothing in the text can end a paste early (`ESC [201~`), and no carriage
///   return, the Enter key's byte;
/// - it goes only to a pane where herdr still sees a coding agent (`pane.get`), refused
///   otherwise: herdr's socket API (0.9.5, its schema's `PaneInfo`) does not say whether the
///   pane's program asked for bracketed paste, so the agent is what is checked;
/// - it is sent with `pane.send_input` and no keys, which herdr wraps in the bracketed-paste
///   markers when the program asked for them (`api_helpers::encode_api_text`), as the agents'
///   prompts do: a newline is then a line of the paste, not Enter. In a program that did not
///   ask, a newline is a line feed (Ctrl+J), which a raw-mode prompt may still take as Enter:
///   that is the case the agent check stands for and cannot prove away.
///
/// `pane.send_text` writes the bytes as they are, never bracketed.
pub async fn paste(id: &str, text: &str) -> Result<(), String> {
    let pane = call("pane.get", json!({ "pane_id": id })).await?;
    let agent = pane
        .pointer("/pane/agent")
        .or_else(|| pane.pointer("/pane/display_agent"))
        .and_then(Value::as_str)
        .is_some_and(|a| !a.is_empty());
    let known = pane
        .pointer("/pane/agent_status")
        .and_then(Value::as_str)
        .is_some_and(|s| s != "unknown");
    if !agent || !known {
        return Err("this pane isn’t taking a paste: herdr sees no agent in it now".into());
    }
    let text = pasteable(text);
    if text.trim().is_empty() {
        return Err("there is nothing to paste".into());
    }
    call("pane.send_input", json!({ "pane_id": id, "text": text }))
        .await
        .map(|_| ())
}

/// `text` without the characters a terminal acts on: every C0 control but newline and tab
/// (ESC above all, and the carriage return), DEL, and the C1 controls (U+0080 to U+009F, an
/// 8-bit CSI among them). A Windows line end becomes a newline.
#[must_use]
pub fn pasteable(text: &str) -> String {
    text.replace("\r\n", "\n")
        .chars()
        .filter(|&c| c == '\n' || c == '\t' || !(c.is_control()))
        .collect()
}

// --- Its agents, as they change -------------------------------------------------------------------

/// An agent herdr sees in one of its panes (`agent.list`), whichever agent it is: herdr knows
/// Claude Code, Codex, OpenCode and others by their own reports or its detection manifests.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Agent {
    pub pane: String,
    /// Which agent ("claude", "codex", …).
    pub agent: String,
    /// herdr's state: idle, working, blocked or done ("done": finished, not yet seen).
    pub status: String,
    pub cwd: String,
    /// Its title, else its terminal's.
    pub title: String,
    /// The agent's own session id, when it told herdr (`agent_session` of kind `id`: Claude
    /// Code's session id through herdr's integration); empty otherwise.
    pub session: String,
}

/// The agents in an `agent.list` result: those whose agent and state herdr knows (an `unknown`
/// state says nothing to show).
pub fn agents_in(list: &Value) -> Vec<Agent> {
    list.get("agents")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| {
            let s = |k: &str| a.get(k).and_then(Value::as_str).unwrap_or_default();
            let status = s("agent_status");
            let agent = [s("agent"), s("display_agent")]
                .into_iter()
                .find(|n| !n.is_empty())?;
            if !matches!(status, "idle" | "working" | "blocked" | "done") {
                return None;
            }
            Some(Agent {
                pane: a.get("pane_id")?.as_str()?.to_string(),
                agent: agent.to_string(),
                status: status.to_string(),
                cwd: [s("foreground_cwd"), s("cwd")]
                    .into_iter()
                    .find(|c| !c.is_empty())
                    .unwrap_or_default()
                    .to_string(),
                title: [s("title"), s("terminal_title_stripped")]
                    .into_iter()
                    .find(|t| !t.is_empty())
                    .unwrap_or_default()
                    .to_string(),
                session: a
                    .get("agent_session")
                    .filter(|s| s.get("kind").and_then(Value::as_str) == Some("id"))
                    .and_then(|s| s.get("value"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string(),
            })
        })
        .collect()
}

/// The pane ids in a `pane.list` result.
pub fn panes_in(list: &Value) -> Vec<String> {
    list.get("panes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| Some(p.get("pane_id")?.as_str()?.to_string()))
        .collect()
}

/// What one line of an event subscription says.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Line {
    /// The subscription is on (`subscription_started`).
    Started,
    /// A pane came, went or got an agent: the set of panes to follow changed.
    Panes,
    /// A pane's agent changed state.
    Status,
    /// herdr refused the subscription, or let it go (`events_lost`): its code.
    Refused(String),
    /// Anything else.
    Other,
}

/// One line of an `events.subscribe` connection, read.
pub fn line_of(line: &str) -> Line {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
        return Line::Other;
    };
    if let Some(e) = v.get("error") {
        let code = e.get("code").and_then(Value::as_str).unwrap_or("error");
        return Line::Refused(code.to_string());
    }
    if v.pointer("/result/type").and_then(Value::as_str) == Some("subscription_started") {
        return Line::Started;
    }
    match v.get("event").and_then(Value::as_str).unwrap_or_default() {
        "pane_created" | "pane_closed" | "pane_agent_detected" | "pane_exited" => Line::Panes,
        "pane.agent_status_changed" | "pane_agent_status_changed" => Line::Status,
        _ => Line::Other,
    }
}

/// The subscription for `panes`: panes coming and going, and each one's agent state (herdr
/// takes a pane's state changes only by its id).
fn subscriptions(panes: &[String]) -> Value {
    let mut subs = vec![
        json!({ "type": "pane.created" }),
        json!({ "type": "pane.closed" }),
        json!({ "type": "pane.agent_detected" }),
    ];
    subs.extend(
        panes
            .iter()
            .map(|p| json!({ "type": "pane.agent_status_changed", "pane_id": p })),
    );
    json!({ "id": "kestrel-agents", "method": "events.subscribe",
            "params": { "subscriptions": subs } })
}

/// Every agent herdr runs, as it changes: a list on start and after each change, none once
/// herdr's server goes. herdr pushes the changes on an event subscription (`events.subscribe`;
/// as its socket API asks, an event is a signal to read `agent.list` again, and after
/// `events_lost`, or when the panes to follow changed, the subscription starts over and the
/// list is read again). While herdr is not running its socket's folder is watched with inotify
/// until the socket is made. No polling. The stream ends when herdr goes or refuses (the
/// supervisor makes it again, and it waits for the socket).
pub fn agent_stream() -> impl futures::Stream<Item = Vec<Agent>> {
    crate::stream::channel(1, async |mut out| {
        use futures::SinkExt;
        if let Err(e) = server_up().await {
            log::error!("herdr agents: {e}");
            return;
        }
        loop {
            match follow(&mut out).await {
                Followed::Again => {}
                Followed::Closed => return,
                Followed::Gone(why) => {
                    log::info!("herdr agents: {why}");
                    // Nothing of a herdr that went is shown.
                    let _ = out.send(Vec::new()).await;
                    return;
                }
            }
        }
    })
}

/// How following one subscription ended.
enum Followed {
    /// To start over with a new subscription (herdr still runs).
    Again,
    /// herdr went, or refused: why.
    Gone(String),
    /// Nobody listens any more.
    Closed,
}

/// Until herdr's socket answers: its folder watched (the nearest one there) for the socket
/// being made, read again on each change in it.
async fn server_up() -> Result<(), String> {
    use futures::StreamExt;
    let path = socket();
    loop {
        let dir = path
            .ancestors()
            .skip(1)
            .find(|d| d.is_dir())
            .ok_or("no folder to watch for herdr's socket")?
            .to_path_buf();
        let ino = inotify::Inotify::init().map_err(|e| e.to_string())?;
        ino.watches()
            .add(
                &dir,
                inotify::WatchMask::CREATE | inotify::WatchMask::MOVED_TO,
            )
            .map_err(|e| format!("{}: {e}", dir.display()))?;
        let mut changes = ino
            .into_event_stream(vec![0u8; 1024])
            .map_err(|e| e.to_string())?;
        // Checked once the watch is on, so a socket made in between is not missed.
        if tokio::net::UnixStream::connect(&path).await.is_ok() {
            return Ok(());
        }
        if changes.next().await.is_none() {
            return Err("herdr's socket folder can't be watched".into());
        }
    }
}

/// One subscription, followed until it must start over or herdr goes: the agents sent once it
/// is on and after each state change.
async fn follow(out: &mut futures::channel::mpsc::Sender<Vec<Agent>>) -> Followed {
    use futures::SinkExt;
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let panes = match call("pane.list", json!({})).await {
        Ok(list) => panes_in(&list),
        Err(e) => return Followed::Gone(e),
    };
    let s = match tokio::net::UnixStream::connect(socket()).await {
        Ok(s) => s,
        Err(e) => return Followed::Gone(format!("herdr: {e}")),
    };
    let (r, mut w) = s.into_split();
    if let Err(e) = w
        .write_all(format!("{}\n", subscriptions(&panes)).as_bytes())
        .await
    {
        return Followed::Gone(e.to_string());
    }
    let mut lines = BufReader::new(r).lines();
    let mut started = false;
    loop {
        let line = match lines.next_line().await {
            Ok(Some(l)) => l,
            Ok(None) => return Followed::Gone("herdr closed its event connection".into()),
            Err(e) => return Followed::Gone(e.to_string()),
        };
        match line_of(&line) {
            Line::Started => started = true,
            // A pane gone between the list and the subscription: asked again.
            Line::Refused(code) if code == "pane_not_found" && !started => return Followed::Again,
            // Events lost: read again from a new subscription, as herdr asks.
            Line::Refused(code) if code == "events_lost" => return Followed::Again,
            Line::Refused(code) => return Followed::Gone(format!("herdr refused: {code}")),
            Line::Panes => return Followed::Again,
            Line::Status => {}
            Line::Other => continue,
        }
        if !started {
            continue;
        }
        let agents = match call("agent.list", json!({})).await {
            Ok(list) => agents_in(&list),
            Err(e) => return Followed::Gone(e),
        };
        if out.send(agents).await.is_err() {
            return Followed::Closed;
        }
    }
}

// --- Its panes: what they printed, and a wait for a text ----------------------------------------

/// A pane herdr runs (`pane.list`): which it is, its titles and the folder it works in.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pane {
    pub id: String,
    /// Its titles, each bare of a mark before it (`bare_title`): its program's (an agent's own),
    /// its terminal's (a shell's "user@host:~/dir"), its label. Its client's window is titled
    /// as the one it shows.
    pub titles: Vec<String>,
    /// The folder its program works in (`foreground_cwd`, else its shell's).
    pub cwd: String,
    /// The coding agent herdr sees in it ("claude"), empty when none.
    pub agent: String,
    /// The pane herdr shows in its workspace.
    pub focused: bool,
}

impl Pane {
    /// Whether a window titled `title` shows this pane.
    pub fn titled(&self, title: &str) -> bool {
        let t = bare_title(title);
        !t.is_empty() && self.titles.contains(&t)
    }
}

/// A title without the mark a program puts before it (a spinner's glyph, "✳ "), trimmed.
pub fn bare_title(t: &str) -> String {
    t.trim_start_matches(|c: char| !c.is_alphanumeric())
        .trim()
        .to_string()
}

/// The panes in a `pane.list` result, in herdr's order.
pub fn panes_of(list: &Value) -> Vec<Pane> {
    list.get("panes")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let s = |k: &str| p.get(k).and_then(Value::as_str).unwrap_or_default();
            let mut titles: Vec<String> = Vec::new();
            for t in [s("title"), s("terminal_title_stripped"), s("label")] {
                let t = bare_title(t);
                if !t.is_empty() && !titles.contains(&t) {
                    titles.push(t);
                }
            }
            Some(Pane {
                id: p.get("pane_id")?.as_str()?.to_string(),
                titles,
                cwd: [s("foreground_cwd"), s("cwd")]
                    .into_iter()
                    .find(|c| !c.is_empty())
                    .unwrap_or_default()
                    .to_string(),
                agent: [s("agent"), s("display_agent")]
                    .into_iter()
                    .find(|a| !a.is_empty())
                    .unwrap_or_default()
                    .to_string(),
                focused: p.get("focused").and_then(Value::as_bool).unwrap_or(false),
            })
        })
        .collect()
}

/// Every pane herdr runs; none when its server is not running.
pub async fn panes() -> Vec<Pane> {
    if !tokio::task::spawn_blocking(running).await.unwrap_or(false) {
        return Vec::new();
    }
    match call("pane.list", json!({})).await {
        Ok(list) => panes_of(&list),
        Err(e) => {
            log::warn!("herdr: pane.list: {e}");
            Vec::new()
        }
    }
}

/// The last `lines` lines pane `id` printed, as text: soft wraps joined, no escape sequences
/// (`pane.read`, source `recent_unwrapped`, herdr's choice for logs).
pub async fn read(id: &str, lines: u32) -> Result<String, String> {
    call(
        "pane.read",
        json!({ "pane_id": id, "source": "recent_unwrapped", "lines": lines }),
    )
    .await?
    .pointer("/read/text")
    .and_then(Value::as_str)
    .map(str::to_string)
    .ok_or_else(|| "a broken answer".to_string())
}

/// The most lines from a pane's bottom a wait for a text looks at (`printed`).
const WATCHED: usize = 50;

/// How a wait for `text` looks at a pane whose last lines are `recent` (`printed`): how many
/// lines from its bottom herdr matches in, and whether its first match may be one printed
/// before the wait began. herdr matches in those lines as they are now (`pane.output_matched`,
/// measured on herdr 0.9.5: an event when they come to hold the text, none while they go on
/// holding it), so a text printed before the wait is left out by looking only below its last
/// line. One just above the bottom can't be (two lines are the fewest worth watching: the
/// line printed and the prompt under it): it is watched, and its first match passed over.
pub fn watched(recent: &str, text: &str) -> (u32, bool) {
    let lines: Vec<&str> = recent.split('\n').collect();
    match lines.iter().rposition(|l| l.contains(text)) {
        None => (WATCHED as u32, false),
        Some(i) => {
            let below = lines.len() - i - 1;
            if below >= 2 {
                (below.min(WATCHED) as u32, false)
            } else {
                (2, true)
            }
        }
    }
}

/// What one line of a wait's event connection says (`printed`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Heard {
    Started,
    /// The pane's lines came to hold the text: the line that did.
    Matched(String),
    /// The pane closed, or its program ended.
    Gone,
    /// herdr let the subscription go (`events_lost`).
    Lost,
    /// herdr refused it: its code.
    Refused(String),
    Other,
}

/// One line of a wait's event connection on pane `id`, read.
pub fn heard(line: &str, id: &str) -> Heard {
    let Ok(v) = serde_json::from_str::<Value>(line.trim()) else {
        return Heard::Other;
    };
    if let Some(e) = v.get("error") {
        let code = e.get("code").and_then(Value::as_str).unwrap_or("error");
        return if code == "events_lost" {
            Heard::Lost
        } else {
            Heard::Refused(code.to_string())
        };
    }
    if v.pointer("/result/type").and_then(Value::as_str) == Some("subscription_started") {
        return Heard::Started;
    }
    if v.pointer("/data/pane_id").and_then(Value::as_str) != Some(id) {
        return Heard::Other;
    }
    match v.get("event").and_then(Value::as_str).unwrap_or_default() {
        "pane.output_matched" | "pane_output_matched" => Heard::Matched(
            v.pointer("/data/matched_line")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
        ),
        "pane_exited" | "pane_closed" | "pane.exited" | "pane.closed" => Heard::Gone,
        _ => Heard::Other,
    }
}

/// Done once pane `id` prints `text` (a part of a line, as typed), or why it never will (the
/// pane closed, herdr stopped or refused). herdr matches and pushes the event
/// (`events.subscribe` with `pane.output_matched`, and the pane's end): nothing is polled.
/// What it printed before the wait does not count (`watched`).
pub async fn printed(id: &str, text: &str) -> Result<(), String> {
    loop {
        let recent = read(id, WATCHED as u32).await?;
        let (lines, old) = watched(&recent, text);
        let before: Vec<&str> = if old {
            recent.split('\n').collect()
        } else {
            Vec::new()
        };
        if wait_printed(id, text, lines, &before).await? {
            return Ok(());
        }
    }
}

/// One subscription of `printed`: true once the text is printed, false when herdr let it go
/// and it must start over. A first match on a line among `before` is the one printed before.
async fn wait_printed(id: &str, text: &str, lines: u32, before: &[&str]) -> Result<bool, String> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let s = tokio::net::UnixStream::connect(socket())
        .await
        .map_err(|e| format!("herdr: {e}"))?;
    let (r, mut w) = s.into_split();
    let sub = json!({ "id": "kestrel-watch", "method": "events.subscribe", "params": {
        "subscriptions": [
            { "type": "pane.output_matched", "pane_id": id, "source": "recent_unwrapped",
              "lines": lines, "match": { "type": "substring", "value": text } },
            { "type": "pane.exited" },
            { "type": "pane.closed" },
        ] } });
    w.write_all(format!("{sub}\n").as_bytes())
        .await
        .map_err(|e| e.to_string())?;
    let mut events = BufReader::new(r).lines();
    let mut first = true;
    loop {
        let line = match events.next_line().await {
            Ok(Some(l)) => l,
            Ok(None) => return Err("herdr stopped".into()),
            Err(e) => return Err(e.to_string()),
        };
        match heard(&line, id) {
            Heard::Matched(l) => {
                let old = first && before.contains(&l.as_str());
                first = false;
                if !old {
                    return Ok(true);
                }
            }
            Heard::Gone => return Err("its pane closed".into()),
            Heard::Lost => return Ok(false),
            Heard::Refused(code) if code == "pane_not_found" => {
                return Err("its pane closed".into());
            }
            Heard::Refused(code) => return Err(format!("herdr refused: {code}")),
            Heard::Started | Heard::Other => {}
        }
    }
}

/// The herdr pane process `pid` runs in (its `HERDR_PANE_ID`), if any. Blocking: reads /proc.
pub fn pane_of(pid: u32) -> Option<String> {
    let env = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    env.split(|b| *b == 0)
        .find_map(|kv| kv.strip_prefix(b"HERDR_PANE_ID="))
        .map(|v| String::from_utf8_lossy(v).into_owned())
        .filter(|v| !v.is_empty())
}

/// The processes the herdr clients (the TUIs attached in terminals) run under: each `herdr`
/// process's parents, so the terminal window showing herdr is the one whose pid is among
/// them. Blocking: reads /proc.
pub fn client_parents() -> Vec<u32> {
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return Vec::new();
    };
    rd.flatten()
        .filter_map(|e| e.file_name().to_str()?.parse::<u32>().ok())
        .filter(|pid| {
            std::fs::read_to_string(format!("/proc/{pid}/comm")).is_ok_and(|c| c.trim() == "herdr")
        })
        .flat_map(crate::agents::ancestry)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing in a pasted text can end the paste or press a key.
    #[test]
    fn pasted_text_keeps_no_control_but_newline_and_tab() {
        assert_eq!(
            pasteable("a\x1b[201~b\r\nc\u{9b}d\te\rf\x7f"),
            "a[201~b\ncd\tef"
        );
    }

    #[test]
    fn answers_are_read() {
        let list = answer(r#"{"id":"kestrel","result":{"type":"workspace_list","workspaces":[{"workspace_id":"w1","label":"kestrel"},{"workspace_id":"w2","label":"quince"}]}}"#).unwrap();
        assert_eq!(workspace_labelled(&list, "quince").as_deref(), Some("w2"));
        assert_eq!(workspace_labelled(&list, "nope"), None);
        let list = answer(r#"{"id":"kestrel","result":{"workspaces":[{"workspace_id":"w2","number":2,"label":"beta","focused":true,"pane_count":3,"tab_count":2,"active_tab_id":"t","agent_status":"working"},{"workspace_id":"w1","number":1,"label":"alpha","focused":false,"pane_count":1,"tab_count":1,"active_tab_id":"t","agent_status":"idle"},{"number":3}]}}"#).unwrap();
        let w = workspaces_in(&list);
        assert_eq!(
            w.iter().map(|w| w.label.as_str()).collect::<Vec<_>>(),
            ["alpha", "beta"]
        );
        assert!(w[1].focused && w[1].tabs == 2 && w[1].status == "working");
        assert_eq!(
            answer(r#"{"id":"kestrel","error":{"code":"not_found","message":"pane not found"}}"#),
            Err("pane not found".to_string())
        );
    }

    /// As herdr 0.9.5 answered on a server of its own (agent.list after pane.report_agent,
    /// and the lines of an events.subscribe connection).
    #[test]
    fn agents_and_event_lines_are_read() {
        let list = answer(r#"{"id":"c","result":{"type":"agent_list","agents":[
            {"terminal_id":"t1","agent":"codex","terminal_title_stripped":"u@h:/tmp","agent_status":"blocked","workspace_id":"w1","tab_id":"w1:t1","pane_id":"w1:p1","focused":true,"cwd":"/tmp","foreground_cwd":"/tmp/x","revision":1},
            {"terminal_id":"t2","agent":"claude","title":"Fix the bar","agent_status":"done","workspace_id":"w1","tab_id":"w1:t1","pane_id":"w1:p2","focused":false,"revision":1,"agent_session":{"source":"herdr","agent":"claude","kind":"id","value":"66b1cbc0"}},
            {"terminal_id":"t3","agent":"claude","agent_status":"unknown","workspace_id":"w1","tab_id":"w1:t1","pane_id":"w1:p3","focused":false,"revision":1},
            {"terminal_id":"t4","agent_status":"working","workspace_id":"w1","tab_id":"w1:t1","pane_id":"w1:p4","focused":false,"revision":1}]}}"#).unwrap();
        let a = agents_in(&list);
        assert_eq!(a.len(), 2);
        assert_eq!(
            (
                a[0].pane.as_str(),
                a[0].agent.as_str(),
                a[0].status.as_str()
            ),
            ("w1:p1", "codex", "blocked")
        );
        assert_eq!(
            (a[0].cwd.as_str(), a[0].title.as_str()),
            ("/tmp/x", "u@h:/tmp")
        );
        assert_eq!(
            (a[1].title.as_str(), a[1].session.as_str()),
            ("Fix the bar", "66b1cbc0")
        );
        assert_eq!(a[0].session, "");
        assert_eq!(
            panes_in(&json!({"panes":[{"pane_id":"w1:p1"},{"pane_id":"w2:p1"}]})),
            ["w1:p1", "w2:p1"]
        );
        assert_eq!(
            line_of(r#"{"id":"A","result":{"type":"subscription_started"}}"#),
            Line::Started
        );
        assert_eq!(
            line_of(
                r#"{"data":{"agent":"codex","agent_status":"working","pane_id":"w1:p1","workspace_id":"w1"},"event":"pane.agent_status_changed"}"#
            ),
            Line::Status
        );
        assert_eq!(
            line_of(
                r#"{"data":{"pane_id":"w1:p1","type":"pane_closed","workspace_id":"w1"},"event":"pane_closed"}"#
            ),
            Line::Panes
        );
        assert_eq!(
            line_of(r#"{"id":"C","error":{"code":"events_lost","message":"x"}}"#),
            Line::Refused("events_lost".into())
        );
        assert_eq!(
            line_of(r#"{"event":"pane_focused","data":{}}"#),
            Line::Other
        );
        let sub = subscriptions(&["w1:p1".to_string()]);
        assert_eq!(sub["method"], "events.subscribe");
        assert_eq!(
            sub["params"]["subscriptions"][3],
            json!({ "type": "pane.agent_status_changed", "pane_id": "w1:p1" })
        );
    }
}
