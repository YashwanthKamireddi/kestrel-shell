//! An AI agent's tool call, approved or denied from the desktop: Claude Code's
//! `PermissionRequest` hook runs `kestrel agent approve` with the hook's JSON on standard input;
//! that reaches the prompt process (`ipc::approvals`), which shows this card: the agent (its
//! project and session), the tool, the full command or file path with a short summary of the
//! change, and "Allow once" / "Deny". No "always allow": every call is its own question.
//!
//! The shell asks here too, for kestrel's own agent tools whose effect is consequential
//! (`app::query`, grants by effect: docs/research/EXTENSIBILITY-2026-12-14.md gap 5). Such a
//! request says so in its own field (`ASK_KIND`, never read from a tool's name) with its
//! question, and adds "Allow for this session" when the agent's process is known: the shell
//! keeps that grant for the tool until the process ends. Only this process draws the question,
//! so the grant is the user's, never the agent's (macOS TCC's rule).
//!
//! Requests queue; the newest is shown, with how many wait behind it. Esc (or the agent giving
//! up, or the wait running out) answers nothing, and Claude Code asks in its terminal as it
//! would without the hook. Every answer is one line in `$XDG_STATE_HOME/kestrel/agent-audit.log`.
//!
//! A self-contained component like panels::auth: drawn only by the prompt process, so no app
//! window can cover or imitate it.
//!
//! On the design system: roles and inks, the command as machine text, the one dialog foot. A
//! restyle never changes what is answered: a button carries the request it was drawn for.
#![deny(clippy::disallowed_methods)]

use crate::theme::{Ink, Machine, Mark, Role, Scheme, Space, Surface, tok};
use crate::ui::{self, Icon, Kit, Shape, Well};
use serde_json::Value;

pub const WIDTH: f32 = crate::theme::tok::PANEL_M;

/// The most of a command's start shown on the card, in lines and in characters, and the most
/// of its end: the window has a fixed height, and the end is where a padded `rm` would sit, so
/// it is never the part cut. What is between is counted, not drawn.
const HEAD_LINES: usize = 8;
const HEAD_CHARS: usize = 600;
const TAIL_LINES: usize = 4;
const TAIL_CHARS: usize = 300;

/// A part of a command as the card shows it: its text, or how much of it is left out there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    Cut(String),
}

/// `detail` as the card shows it: whole when it fits, else its first lines, how much is left
/// out, and its last lines (`HEAD_*`, `TAIL_*`).
pub fn parts(detail: &str) -> Vec<Part> {
    let c: Vec<char> = detail.trim_end().chars().collect();
    // The head ends before its `HEAD_LINES`th line break, or at `HEAD_CHARS`.
    let mut head = c.len();
    let mut breaks = 0;
    for (i, ch) in c.iter().enumerate() {
        if i == HEAD_CHARS {
            head = i;
            break;
        }
        if *ch == '\n' {
            breaks += 1;
            if breaks == HEAD_LINES {
                head = i;
                break;
            }
        }
    }
    // The tail starts after its `TAIL_LINES`th line break from the end, or `TAIL_CHARS` from it.
    let mut tail = 0;
    let mut breaks = 0;
    for i in (0..c.len()).rev() {
        if c.len() - i > TAIL_CHARS {
            tail = i + 1;
            break;
        }
        if c[i] == '\n' {
            breaks += 1;
            if breaks == TAIL_LINES {
                tail = i + 1;
                break;
            }
        }
    }
    let text = |s: &[char]| s.iter().collect::<String>();
    // Nothing between but the line break that ends the head: it fits.
    if head >= tail || (tail == head + 1 && c[head] == '\n') {
        return vec![Part::Text(text(&c))];
    }
    // Blank or not, what is between is counted: a run of spaces or empty lines is how a
    // command's end is pushed out of sight.
    let middle = text(&c[head..tail]);
    let breaks = middle.matches('\n').count();
    let cut = if breaks > 0 {
        // The head ends at a line break and the tail starts after one: the lines between.
        format!(
            "{} not shown",
            count(breaks.saturating_sub(1).max(1), "more line")
        )
    } else {
        format!(
            "{} not shown",
            count(middle.chars().count(), "more character")
        )
    };
    vec![
        Part::Text(text(&c[..head]).trim_end().to_string()),
        Part::Cut(cut),
        Part::Text(text(&c[tail..]).trim_start_matches('\n').to_string()),
    ]
}

/// One tool call waiting for an answer, as the hook described it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Request {
    /// The question's number on the prompt socket (`ipc::answer`).
    pub id: u64,
    /// The agent's session as Claude Code names it (the hook's `session_id`, the shell's
    /// `agents::Session::id`): the triage run shows this card when it comes to that session
    /// (`State::grant_for`). Empty when the hook gave none.
    pub session_id: String,
    /// The project: the last part of the agent's working directory.
    pub project: String,
    /// The session: its title as Claude Code shows it, else its name (`kestrel agent approve`
    /// adds it, `services::agents::label_of`); empty when it has neither. Never its id.
    pub session: String,
    /// The tool's name (`Bash`, `Edit`, `mcp__server__tool` …).
    pub tool: String,
    /// The full command, file path, address or (for other tools) their input.
    pub detail: String,
    /// What the change does, when the tool says (`3 lines removed, 5 added`).
    pub summary: Option<String>,
    /// The question, in words ("Allow Bash?", "Open this link?").
    pub question: String,
    /// It may be allowed for the rest of the agent's session (the shell's own ask for a
    /// session it knows, `ASK_KIND`); never for a Claude Code hook.
    pub for_session: bool,
}

/// What became of a request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decision {
    Allow,
    /// Allowed, and the same tool for the rest of the agent's session (a request that offers
    /// it only: `Request::for_session`).
    AllowSession,
    Deny,
    /// Dismissed, the wait ran out, or the agent stopped waiting: Claude Code asks in its
    /// terminal.
    None,
}

impl Decision {
    fn word(self) -> &'static str {
        match self {
            Decision::Allow => "allow",
            Decision::AllowSession => "allow-session",
            Decision::Deny => "deny",
            Decision::None => "no-answer",
        }
    }
}

/// The key `kestrel agent approve` adds to the hook's JSON: the session's label.
pub const SESSION_LABEL: &str = "kestrel_session_label";

/// The key the shell's own question carries (`app::query`), with its kind of ask: `ASK_ONCE`,
/// or `ASK_SESSION` when the agent's session is known and may be granted the tool.
pub const ASK_KIND: &str = "kestrel_ask";
pub const ASK_ONCE: &str = "once";
pub const ASK_SESSION: &str = "session";
/// The keys with the shell's own question in words ("Open this link?") and what it shows
/// under it (the link, the path, the window's title).
pub const ASK_QUESTION: &str = "kestrel_question";
pub const ASK_DETAIL: &str = "kestrel_detail";

/// The decision's `scope` for "Allow for this session" (beside `behavior: allow`).
const SESSION_SCOPE: &str = "session";

/// Reads the hook's JSON (Claude Code's `PermissionRequest` input). None when it is not JSON
/// or names no tool.
pub fn parse(id: u64, hook: &str) -> Option<Request> {
    let v: Value = serde_json::from_str(hook).ok()?;
    let tool = v.get("tool_name")?.as_str()?.to_string();
    let input = v.get("tool_input").cloned().unwrap_or(Value::Null);
    let s = |k: &str| input.get(k).and_then(Value::as_str);
    let project = v
        .get("cwd")
        .and_then(Value::as_str)
        .map(|c| {
            std::path::Path::new(c)
                .file_name()
                .map_or_else(|| c.to_string(), |n| n.to_string_lossy().into_owned())
        })
        .unwrap_or_default();
    // The shell's own question (`ASK_KIND`), read from its field, never from the tool's name.
    let asked = v
        .get(ASK_KIND)
        .and_then(Value::as_str)
        .filter(|k| [ASK_ONCE, ASK_SESSION].contains(k));
    let question = match (asked, v.get(ASK_QUESTION).and_then(Value::as_str)) {
        (Some(_), Some(q)) if !q.trim().is_empty() => q.trim().to_string(),
        _ => format!("Allow {tool}?"),
    };
    let for_session = asked == Some(ASK_SESSION);
    let session = v
        .get(SESSION_LABEL)
        .and_then(Value::as_str)
        .map(|s| s.trim().to_string())
        .unwrap_or_default();
    let lines = |t: &str| if t.is_empty() { 0 } else { t.lines().count() };
    let own = asked.and(v.get(ASK_DETAIL).and_then(Value::as_str));
    let (detail, summary) = match tool.as_str() {
        _ if let Some(d) = own => (d.to_string(), None),
        "Bash" => (s("command").unwrap_or_default().to_string(), None),
        "Edit" => {
            let (old, new) = (
                lines(s("old_string").unwrap_or("")),
                lines(s("new_string").unwrap_or("")),
            );
            let every = input.get("replace_all").and_then(Value::as_bool) == Some(true);
            (
                s("file_path").unwrap_or_default().to_string(),
                Some(format!(
                    "{} removed, {} added{}",
                    count(old, "line"),
                    count(new, "line"),
                    if every { ", every match" } else { "" }
                )),
            )
        }
        "MultiEdit" => (
            s("file_path").unwrap_or_default().to_string(),
            input
                .get("edits")
                .and_then(Value::as_array)
                .map(|e| count(e.len(), "edit")),
        ),
        "Write" => (
            s("file_path").unwrap_or_default().to_string(),
            s("content").map(|c| format!("{} written", count(lines(c), "line"))),
        ),
        "NotebookEdit" => (s("notebook_path").unwrap_or_default().to_string(), None),
        "Read" => (s("file_path").unwrap_or_default().to_string(), None),
        "WebFetch" => (s("url").unwrap_or_default().to_string(), None),
        "WebSearch" => (s("query").unwrap_or_default().to_string(), None),
        _ => (
            match &input {
                Value::Null => String::new(),
                i => i.to_string(),
            },
            None,
        ),
    };
    Some(Request {
        id,
        session_id: v
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        project,
        session,
        tool,
        detail,
        summary,
        question,
        for_session,
    })
}

fn count(n: usize, what: &str) -> String {
    if n == 1 {
        format!("1 {what}")
    } else {
        format!("{n} {what}s")
    }
}

/// What `kestrel agent approve` prints for Claude Code: its `PermissionRequest` decision.
/// Nothing for no decision (Claude Code then asks in its terminal).
pub fn decision_json(d: Decision) -> String {
    let decision = match d {
        Decision::Allow => serde_json::json!({ "behavior": "allow" }),
        Decision::AllowSession => {
            serde_json::json!({ "behavior": "allow", "scope": SESSION_SCOPE })
        }
        Decision::Deny => serde_json::json!({
            "behavior": "deny",
            "message": "Denied from the desktop",
        }),
        Decision::None => return String::new(),
    };
    serde_json::json!({
        "hookSpecificOutput": {
            "hookEventName": "PermissionRequest",
            "decision": decision,
        }
    })
    .to_string()
}

/// The decision a reply of `decision_json` carries, as the shell reads its own question's
/// answer (`app::query`): anything else is no decision.
pub fn decided(reply: &str) -> Decision {
    let v: Value = serde_json::from_str(reply.trim()).unwrap_or(Value::Null);
    let d = &v["hookSpecificOutput"]["decision"];
    match (d["behavior"].as_str(), d["scope"].as_str()) {
        (Some("allow"), Some(SESSION_SCOPE)) => Decision::AllowSession,
        (Some("allow"), None) => Decision::Allow,
        (Some("deny"), _) => Decision::Deny,
        _ => Decision::None,
    }
}

#[derive(Default)]
pub struct State {
    /// Waiting requests, oldest first; the last is shown.
    pub queue: Vec<Request>,
    /// The keyboard, while `kestrel agent answer` has given it to the card.
    pub grant: Option<Grant>,
    /// Whether the card's window has the keyboard now (`wl_keyboard.enter` until `leave`).
    pub focused: bool,
}

/// How long after the card has got the keyboard, or shows another request, its keys still do
/// nothing: a key already on its way, typed for the window before, decides nothing (a refocus
/// that answered a permission dialog: claude-code #73353).
pub const ARM: std::time::Duration = std::time::Duration::from_millis(300);

/// How long a grant lasts: the keyboard goes back by itself after this, so a grant given and
/// forgotten never waits to answer a request that comes later.
pub const GRANT_FOR: std::time::Duration = std::time::Duration::from_secs(10);

/// The keyboard given to the card by `kestrel agent answer` (never otherwise: an Enter typed in
/// a terminal once denied a call through an on-demand keyboard, 2026-12-02). A allows once, S
/// for the session (where the request offers it: `State::update`), D denies, Esc gives the
/// keyboard back; Enter, Space and every other key do nothing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Grant {
    /// The request its keys answer: the one shown when they were armed.
    pub shown: u64,
    /// When it lapses (`GRANT_FOR` after it was given).
    pub until: std::time::Instant,
    /// When its keys start to work: `ARM` after the card got the keyboard (none until it has
    /// it: a grant on a card not yet drawn answers nothing).
    pub armed_at: Option<std::time::Instant>,
}

/// What a key does on a card that has the keyboard.
#[derive(Clone, Debug)]
pub enum KeyDo {
    Decide(Message),
    /// Esc: the keyboard goes back, the request stays on the card.
    Leave,
    Nothing,
}

impl Grant {
    /// What `key` (pressed with `modifiers`, `repeat` while held) does at `now`.
    pub fn key(
        &self,
        key: &kestrel_runtime::keyboard::Key,
        modifiers: kestrel_runtime::keyboard::Modifiers,
        repeat: bool,
        now: std::time::Instant,
    ) -> KeyDo {
        use kestrel_runtime::keyboard::{Key, key::Named};
        if repeat || modifiers.control() || modifiers.alt() || modifiers.logo() {
            return KeyDo::Nothing;
        }
        let armed = self.armed_at.is_some_and(|at| now >= at) && now < self.until;
        match key {
            Key::Named(Named::Escape) => KeyDo::Leave,
            Key::Character(c) if armed => match c.to_lowercase().as_str() {
                "a" => KeyDo::Decide(Message::Allow(self.shown)),
                "s" => KeyDo::Decide(Message::AllowSession(self.shown)),
                "d" => KeyDo::Decide(Message::Deny(self.shown)),
                _ => KeyDo::Nothing,
            },
            _ => KeyDo::Nothing,
        }
    }
}

#[derive(Clone, Debug)]
pub enum Message {
    /// A button on the card, with the request it was drawn for: a click lands on what was on
    /// screen, never on a request that arrived since.
    Allow(u64),
    /// "Allow for this session": acts only on a request that offers it.
    AllowSession(u64),
    Deny(u64),
    /// Esc: the shown request gets no answer.
    Dismiss,
}

impl State {
    pub fn is_empty(&self) -> bool {
        self.queue.is_empty()
    }

    pub fn ask(&mut self, r: Request) {
        self.queue.push(r);
    }

    /// `kestrel agent answer`: the keyboard given to the card at `now` for `GRANT_FOR` (its keys
    /// armed `ARM` after the card has the keyboard), or taken back when it had it. True: the
    /// card has it now. Nothing to answer: why not.
    pub fn toggle_grant(&mut self, now: std::time::Instant) -> Result<bool, &'static str> {
        if self.grant.take().is_some() {
            return Ok(false);
        }
        let shown = self
            .queue
            .last()
            .ok_or("no tool call waits for an answer")?
            .id;
        self.grant = Some(Grant {
            shown,
            until: now + GRANT_FOR,
            // The window may have the keyboard still (taken back and given again at once).
            armed_at: self.focused.then_some(now + ARM),
        });
        Ok(true)
    }

    /// `agent answer <session>` (the triage run come to that agent, `app::attention::Run`):
    /// the newest call session `session` asks shown, and given the keyboard as `toggle_grant`
    /// gives it (never taken back: the run asks once per agent). None waiting from it: why not
    /// (the agent asks something else, in its terminal).
    pub fn grant_for(
        &mut self,
        session: &str,
        now: std::time::Instant,
    ) -> Result<(), &'static str> {
        let at = self
            .queue
            .iter()
            .rposition(|r| !session.is_empty() && r.session_id == session)
            .ok_or("no tool call from that session waits for an answer")?;
        let r = self.queue.remove(at);
        let shown = r.id;
        self.queue.push(r);
        self.grant = Some(Grant {
            shown,
            until: now + GRANT_FOR,
            armed_at: self.focused.then_some(now + ARM),
        });
        Ok(())
    }

    /// The card's window got the keyboard at `now`: a grant's keys work `ARM` after.
    pub fn entered(&mut self, now: std::time::Instant) {
        self.focused = true;
        if let Some(g) = &mut self.grant {
            g.armed_at = Some(now + ARM);
        }
    }

    /// The card's window lost the keyboard: a grant's keys do nothing until it is back.
    pub fn left(&mut self) {
        self.focused = false;
        if let Some(g) = &mut self.grant {
            g.armed_at = None;
        }
    }

    /// When the grant lapses, while there is one.
    pub fn grant_until(&self) -> Option<std::time::Instant> {
        self.grant.map(|g| g.until)
    }

    /// After every change, at `now`, with the card `shown` or not (a system question shown
    /// over it has the window's keyboard): the keyboard goes with the last request answered, or
    /// once the grant has lapsed. The keys work only `ARM` after the card itself has had the
    /// keyboard: none while it is covered, armed again once it shows with the keyboard, and
    /// again when it shows another request, so a key meant for something else never answers it.
    pub fn follow(&mut self, now: std::time::Instant, shown: bool) {
        let Some(g) = self.grant else {
            return;
        };
        let armed_at = match g.armed_at {
            _ if !shown || !self.focused => None,
            None => Some(now + ARM),
            Some(at) => Some(at),
        };
        match self.queue.last().map(|r| r.id) {
            None => self.grant = None,
            Some(_) if now >= g.until => self.grant = None,
            Some(id) if g.shown != id => {
                self.grant = Some(Grant {
                    shown: id,
                    armed_at: armed_at.map(|_| now + ARM),
                    ..g
                });
            }
            Some(_) => self.grant = Some(Grant { armed_at, ..g }),
        }
    }

    /// A request answered: it leaves the queue and goes into the audit log; its answer (the
    /// question's number on the prompt socket and the decision) is returned for whoever asked.
    pub fn update(&mut self, m: Message) -> Option<(u64, String)> {
        let (id, d) = match m {
            Message::Allow(id) => (Some(id), Decision::Allow),
            Message::AllowSession(id) => (Some(id), Decision::AllowSession),
            Message::Deny(id) => (Some(id), Decision::Deny),
            Message::Dismiss => (self.queue.last().map(|r| r.id), Decision::None),
        };
        let i = id.and_then(|id| self.queue.iter().position(|r| r.id == id))?;
        // A session's grant is given only where it was offered (its key, S, works on every card).
        if d == Decision::AllowSession && !self.queue[i].for_session {
            return None;
        }
        let r = self.queue.remove(i);
        audit(&r, d);
        Some((r.id, decision_json(d)))
    }

    /// The request ended without an answer here (the wait ran out, the agent stopped).
    pub fn gone(&mut self, id: u64) {
        if let Some(i) = self.queue.iter().position(|r| r.id == id) {
            let r = self.queue.remove(i);
            audit(&r, Decision::None);
        }
    }
}

// --- The audit log -----------------------------------------------------------------------------

/// Where the log grows to before it is rotated (one old file kept).
const AUDIT_MAX: u64 = 1 << 20;

fn audit_path() -> std::path::PathBuf {
    crate::config::state_dir().join("agent-audit.log")
}

/// One line: time, project, tool, the command shortened to one line, the decision.
fn audit_line(r: &Request, d: Decision, at: &str) -> String {
    let one: String = r
        .detail
        .chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let short: String = if one.chars().count() > 160 {
        one.chars().take(159).chain(['…']).collect()
    } else {
        one
    };
    format!("{at}\t{}\t{}\t{}\t{short}\n", r.project, r.tool, d.word())
}

/// The decision appended to the audit log by the disk writer (it was written on the prompt's
/// UI thread), every failure logged: a full disk lost decisions from the log, unsaid.
fn audit(r: &Request, d: Decision) {
    let at = chrono::Local::now()
        .format("%Y-%m-%dT%H:%M:%S%z")
        .to_string();
    let line = audit_line(r, d, &at);
    let path = audit_path();
    crate::disk::write(move || {
        use std::io::Write;
        let written = (|| {
            if let Some(dir) = path.parent() {
                std::fs::create_dir_all(dir)?;
            }
            if std::fs::metadata(&path).is_ok_and(|m| m.len() >= AUDIT_MAX) {
                std::fs::rename(&path, path.with_extension("log.1"))?;
            }
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)?
                .write_all(line.as_bytes())
        })();
        if let Err(e) = written {
            log::error!(
                "agent audit {}: a decision was not written: {e}",
                path.display()
            );
        }
    });
}

// --- On kestrel's own core ---------------------------------------------------------------------

fn wrap(m: Message) -> crate::panels::Message {
    crate::panels::Message::Approve(m)
}

/// The card's padding inside its sheet (the system prompts' too: `auth`).
const PAD: Space = Space::Group;

/// The card: the newest request, how many wait behind it, and its two answers in the one
/// dialog foot (Deny, the quiet one, on the left of Allow once, the primary).
pub fn core_view(st: &State, s: Scheme) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::rgba;
    use kestrel_ui::el;
    let Some(r) = st.queue.last() else {
        return ui::stack(Space::None);
    };
    let inner = WIDTH - 2.0 * PAD.px();
    // The project and the session by its name (never its id: `parse`).
    let who = [r.project.as_str(), r.session.as_str()]
        .into_iter()
        .filter(|w| !w.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
    let waiting = st.queue.len() - 1;
    let mut words = ui::stack(Space::None).grow().child(ui::text_cut(
        s,
        r.question.clone(),
        Role::BodyStrong,
        Ink::Primary,
    ));
    if !who.is_empty() {
        words = words.child(ui::text_cut(s, who, Role::Caption, Ink::Secondary));
    }
    // kestrel 2's detail head (the Command surface's): the tool's mark on its large well.
    let mut head = ui::row(Space::Inset)
        .w_full()
        .center_cross()
        .child(ui::mark(s, icon(&r.tool), Well::Large, Mark::Off))
        .child(words);
    if waiting > 0 {
        head = head.child(ui::text(
            s,
            format!("{waiting} more waiting"),
            Role::Caption,
            Ink::Secondary,
        ));
    }
    // What it would run, as machine text: its first lines and its last ones, with how much is
    // between (`parts`): the end, where a padded `rm` hides, is never the part left out
    // (CRITIQUE A19).
    let room = inner - 2.0 * Space::Inset.px();
    let detail = ui::stack(Space::Tight).children(parts(&r.detail).into_iter().map(|p| match p {
        Part::Text(t) => {
            let t = if t.is_empty() {
                "(no input)".to_string()
            } else {
                t
            };
            ui::machine_paragraph(s, t, Machine::Caption, Ink::Primary, room)
        }
        Part::Cut(words) => ui::text(s, format!("… {words}"), Role::Caption, Ink::Secondary),
    }));
    let mut parts = vec![
        ("head", head),
        (
            "detail",
            el().w_full()
                .inset(Space::Inset, Space::Inset)
                .shaped(Shape::On(Surface::Sheet))
                .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
                .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::RULE)))
                .child(detail),
        ),
    ];
    if let Some(sum) = &r.summary {
        parts.push((
            "summary",
            ui::text(s, sum.clone(), Role::Caption, Ink::Secondary),
        ));
    }
    // With the keyboard (`kestrel agent answer`), each answer shows its key; Enter is never
    // one (`Grant::key`). The session's grant, where offered, sits apart from the pair at the
    // far end: the broader answer is never beside the frequent one.
    let key = |k: &'static str| st.grant.is_some().then_some(k);
    let session = r.for_session.then(|| {
        ui::button(
            s,
            "Allow for this session",
            Kind::Ghost,
            key("S"),
            true,
            wrap(Message::AllowSession(r.id)),
        )
    });
    parts.push((
        "buttons",
        ui::foot(
            session.into_iter().collect(),
            Some(ui::button(
                s,
                "Deny",
                Kind::Ghost,
                key("D"),
                true,
                wrap(Message::Deny(r.id)),
            )),
            Some(ui::button(
                s,
                "Allow once",
                Kind::Primary,
                key("A"),
                true,
                wrap(Message::Allow(r.id)),
            )),
        ),
    ));
    // The hairline sheet, as the system prompts' (`auth::core_view`).
    ui::stack(Space::Inset)
        .w_full()
        .inset(PAD, PAD)
        .shaped(Shape::Of(Surface::Sheet))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .children(parts.into_iter().map(|(key, e)| e.key(key)))
}

/// The tool's mark.
fn icon(tool: &str) -> Icon {
    match tool {
        "Bash" => Icon::Terminal,
        "Edit" | "MultiEdit" | "Write" | "NotebookEdit" | "Read" => Icon::Code,
        _ => Icon::Sparkles,
    }
}

/// Made-up requests for the screen pictures: a long command with two more waiting.
#[cfg(any(test, feature = "testing"))]
pub fn for_shots() -> State {
    let hook = |cmd: &str| {
        serde_json::json!({
            "session_id": "3f9c2a71-5d0e-4b8a-9e11-2c7d4b6a0f13",
            "cwd": "/home/user/Projects/kestrel",
            "hook_event_name": "PermissionRequest",
            "tool_name": "Bash",
            "tool_input": { "command": cmd, "description": "" },
        })
        .to_string()
    };
    let mut st = State::default();
    let edit = serde_json::json!({
        "session_id": "aa01", "cwd": "/home/user/Projects/quince", "tool_name": "Edit",
        "tool_input": { "file_path": "/home/user/Projects/quince/src/app.ts",
                        "old_string": "a\nb", "new_string": "a\nb\nc" },
    })
    .to_string();
    st.ask(parse(1, &edit).unwrap_or_else(|| unreachable!()));
    st.ask(parse(2, &hook("cargo test")).unwrap_or_else(|| unreachable!()));
    st.ask(
        parse(
            3,
            &hook(
                "git fetch origin && git rebase origin/main && cargo build --release \
                 --features devtools,memtrace 2>&1 | tail -n 40 && rm -rf target/fast/incremental",
            ),
        )
        .unwrap_or_else(|| unreachable!()),
    );
    st
}

/// A made-up question of the shell's own for the screen pictures: an agent's link to open, its
/// session known, so "Allow for this session" is offered.
#[cfg(any(test, feature = "testing"))]
pub fn for_shots_session() -> State {
    let ask = serde_json::json!({
        "tool_name": "open", "tool_input": { "target": "https://docs.rs/tokio/latest/tokio/" },
        "cwd": "/home/user/Projects/kestrel", SESSION_LABEL: "Fix the bar",
        ASK_KIND: ASK_SESSION, ASK_QUESTION: "Open this link?",
        ASK_DETAIL: "https://docs.rs/tokio/latest/tokio/",
    })
    .to_string();
    let mut st = State::default();
    st.ask(parse(1, &ask).unwrap_or_else(|| unreachable!()));
    st
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_bash_request_reads_its_project_session_and_full_command() {
        let hook = r#"{"session_id":"abc12345-6789","transcript_path":"/t.jsonl",
            "cwd":"/home/u/Projects/kestrel","permission_mode":"default",
            "hook_event_name":"PermissionRequest","tool_name":"Bash",
            "tool_input":{"command":"rm -rf node_modules\necho done","description":"x"},
            "permission_suggestions":[],"kestrel_session_label":"Fix the bar"}"#;
        let r = parse(7, hook).unwrap_or_else(|| unreachable!());
        assert_eq!(r.id, 7);
        assert_eq!(r.project, "kestrel");
        // Its name (critique A19), never the start of its id.
        assert_eq!(r.session, "Fix the bar");
        let unnamed = hook.replace(r#","kestrel_session_label":"Fix the bar""#, "");
        assert_eq!(parse(7, &unnamed).map(|r| r.session).as_deref(), Some(""));
        assert_eq!(r.tool, "Bash");
        assert_eq!(r.detail, "rm -rf node_modules\necho done");
        assert_eq!(r.summary, None);
    }

    #[test]
    fn edits_and_writes_show_the_path_and_a_summary() {
        let edit = r#"{"cwd":"/p","tool_name":"Edit","tool_input":{"file_path":"/p/a.rs",
            "old_string":"x","new_string":"y\nz","replace_all":true}}"#;
        let r = parse(1, edit).unwrap_or_else(|| unreachable!());
        assert_eq!(r.detail, "/p/a.rs");
        assert_eq!(
            r.summary.as_deref(),
            Some("1 line removed, 2 lines added, every match")
        );
        let write =
            r#"{"tool_name":"Write","tool_input":{"file_path":"/p/b","content":"1\n2\n3\n"}}"#;
        let r = parse(1, write).unwrap_or_else(|| unreachable!());
        assert_eq!(r.summary.as_deref(), Some("3 lines written"));
        let fetch = r#"{"tool_name":"WebFetch","tool_input":{"url":"https://x.org","prompt":"p"}}"#;
        assert_eq!(
            parse(1, fetch).map(|r| r.detail).as_deref(),
            Some("https://x.org")
        );
        let mcp = r#"{"tool_name":"mcp__s__t","tool_input":{"a":1}}"#;
        assert_eq!(
            parse(1, mcp).map(|r| r.detail).as_deref(),
            Some(r#"{"a":1}"#)
        );
    }

    /// The keyboard only by grant: A and D answer what was shown when they armed, never before
    /// `ARM`, never with Ctrl/Alt/Super or a held key; Enter and Space do nothing; Esc leaves.
    /// Another request shown re-arms them; the grant goes with the last request.
    #[test]
    fn a_granted_card_answers_only_a_d_and_esc_once_armed() {
        use kestrel_runtime::keyboard::{Key, Modifiers, key::Named};
        let mut st = for_shots();
        let t0 = std::time::Instant::now();
        assert_eq!(st.toggle_grant(t0), Ok(true));
        st.entered(t0);
        let g = st.grant.unwrap_or_else(|| unreachable!());
        assert_eq!(g.shown, 3);
        let ch = |c: &str| Key::Character(c.into());
        let none = Modifiers::empty();
        let soon = t0 + ARM / 2;
        let later = t0 + ARM;
        assert!(matches!(g.key(&ch("a"), none, false, soon), KeyDo::Nothing));
        assert!(matches!(
            g.key(&ch("a"), none, false, later),
            KeyDo::Decide(Message::Allow(3))
        ));
        assert!(matches!(
            g.key(&ch("D"), Modifiers::SHIFT, false, later),
            KeyDo::Decide(Message::Deny(3))
        ));
        assert!(matches!(
            g.key(&ch("a"), Modifiers::CTRL, false, later),
            KeyDo::Nothing
        ));
        assert!(matches!(
            g.key(&ch("a"), Modifiers::LOGO, false, later),
            KeyDo::Nothing
        ));
        assert!(matches!(g.key(&ch("a"), none, true, later), KeyDo::Nothing));
        assert!(matches!(
            g.key(&Key::Named(Named::Enter), none, false, later),
            KeyDo::Nothing
        ));
        assert!(matches!(
            g.key(&ch(" "), none, false, later),
            KeyDo::Nothing
        ));
        assert!(matches!(
            g.key(&Key::Named(Named::Escape), none, false, soon),
            KeyDo::Leave
        ));
        // Answered: the next request shows, and the keys arm again for it.
        st.queue.retain(|r| r.id != 3);
        let t1 = later + ARM;
        st.follow(t1, true);
        let g = st.grant.unwrap_or_else(|| unreachable!());
        assert_eq!((g.shown, g.armed_at), (2, Some(t1 + ARM)));
        // The same command again gives the keyboard back.
        assert_eq!(st.toggle_grant(t1), Ok(false));
        assert_eq!(st.grant, None);
        // The last one answered: the grant goes with it; nothing waits, nothing to grant.
        st.toggle_grant(t1).unwrap_or_else(|_| unreachable!());
        st.queue.clear();
        st.follow(t1, true);
        assert_eq!(st.grant, None);
        assert!(st.toggle_grant(t1).is_err());
    }

    /// Critique A19: the keys arm `ARM` after the card has the keyboard, not after the grant (a
    /// card not yet drawn answers nothing); losing the keyboard disarms them; the grant lapses
    /// after `GRANT_FOR`, and goes with the card.
    #[test]
    fn a_grant_arms_from_the_keyboard_and_lapses() {
        use kestrel_runtime::keyboard::{Key, Modifiers};
        let a = Key::Character("a".into());
        let none = Modifiers::empty();
        let mut st = for_shots();
        let t0 = std::time::Instant::now();
        st.toggle_grant(t0).unwrap_or_else(|_| unreachable!());
        let key = |st: &State, at| {
            st.grant
                .map(|g| matches!(g.key(&a, none, false, at), KeyDo::Decide(_)))
        };
        // Granted, the window not focused yet: nothing, however long after.
        assert_eq!(key(&st, t0 + 3 * ARM), Some(false));
        // The keyboard comes at t1: armed from then.
        let t1 = t0 + 2 * ARM;
        st.entered(t1);
        assert_eq!(key(&st, t1 + ARM / 2), Some(false));
        assert_eq!(key(&st, t1 + ARM), Some(true));
        // Lost and back: armed again from its return.
        st.left();
        assert_eq!(key(&st, t1 + 2 * ARM), Some(false));
        let t2 = t1 + 3 * ARM;
        st.entered(t2);
        assert_eq!(key(&st, t2 + ARM), Some(true));
        // A system question shown over the card has the keyboard: the card's keys do nothing,
        // and arm again only once the card shows again.
        st.follow(t2 + ARM, false);
        assert_eq!(key(&st, t2 + 2 * ARM), Some(false));
        let t3 = t2 + 3 * ARM;
        st.follow(t3, true);
        assert_eq!(key(&st, t3 + ARM / 2), Some(false));
        assert_eq!(key(&st, t3 + ARM), Some(true));
        // Lapsed: its keys do nothing, and the grant goes at the next change.
        assert_eq!(st.grant_until(), Some(t0 + GRANT_FOR));
        assert_eq!(key(&st, t0 + GRANT_FOR), Some(false));
        st.follow(t0 + GRANT_FOR, true);
        assert_eq!(st.grant, None);
        // Given again while the window still has the keyboard: armed from now.
        let t4 = t0 + GRANT_FOR;
        st.toggle_grant(t4).unwrap_or_else(|_| unreachable!());
        assert_eq!(key(&st, t4 + ARM), Some(true));
    }

    /// Critique A19: a long command shows its first lines and its last ones, never only its
    /// start (a padded `rm` at its end must be seen), with how much is left out between.
    #[test]
    fn a_long_command_shows_its_head_and_its_tail() {
        assert_eq!(parts("ls -la\n"), [Part::Text("ls -la".into())]);
        // Exactly as many lines as are shown: whole.
        let fits: String = (1..=HEAD_LINES + TAIL_LINES)
            .map(|n| format!("echo {n}\n"))
            .collect();
        assert_eq!(parts(&fits).len(), 1);
        // Pushed down by empty lines: the empty lines are what is left out.
        let blank = format!("echo hi{}rm -rf ~/important", "\n".repeat(200));
        let p = parts(&blank);
        assert!(matches!(&p[1], Part::Cut(c) if c.ends_with("more lines not shown")));
        assert!(matches!(p.last(), Some(Part::Text(t)) if t.ends_with("rm -rf ~/important")));
        let many: String =
            (1..=40).map(|n| format!("echo {n}\n")).collect::<String>() + "rm -rf ~/important";
        let p = parts(&many);
        assert_eq!(p.len(), 3);
        assert!(
            matches!(&p[0], Part::Text(t) if t.starts_with("echo 1\n") && t.lines().count() == HEAD_LINES)
        );
        assert!(matches!(&p[1], Part::Cut(c) if c == "29 more lines not shown"));
        assert!(
            matches!(&p[2], Part::Text(t) if t.ends_with("rm -rf ~/important") && t.lines().count() == TAIL_LINES)
        );
        // One long line padded with spaces: its end is still shown.
        let padded = format!("echo {}; rm -rf ~/important", " ".repeat(5000));
        let p = parts(&padded);
        assert!(matches!(&p[1], Part::Cut(c) if c.ends_with("more characters not shown")));
        assert!(matches!(p.last(), Some(Part::Text(t)) if t.ends_with("rm -rf ~/important")));
    }

    /// The shell's own question offers the session's grant from its own field only, and that
    /// answer acts only on a request that offered it; each decision reads back as itself.
    #[test]
    fn a_sessions_grant_answers_only_a_request_that_offered_it() {
        let shell = serde_json::json!({
            "tool_name": "open", "tool_input": { "target": "https://x.org" }, "cwd": "/p/app",
            ASK_KIND: ASK_SESSION, ASK_QUESTION: "Open this link?", ASK_DETAIL: "https://x.org",
        })
        .to_string();
        let r = parse(1, &shell).unwrap_or_else(|| unreachable!());
        assert!(r.for_session);
        assert_eq!(
            (r.question.as_str(), r.detail.as_str()),
            ("Open this link?", "https://x.org")
        );
        // A hook that names a tool like the shell's is a hook: no grant, its own question.
        let hook = r#"{"tool_name":"open","tool_input":{"target":"/"},"kestrel_ask":"always"}"#;
        let h = parse(2, hook).unwrap_or_else(|| unreachable!());
        assert!(!h.for_session);
        assert_eq!(h.question, "Allow open?");
        let mut st = State::default();
        st.ask(r);
        st.ask(h);
        st.update(Message::AllowSession(2));
        assert_eq!(st.queue.len(), 2, "not offered: nothing answered");
        st.update(Message::AllowSession(1));
        assert_eq!(st.queue.iter().map(|r| r.id).collect::<Vec<_>>(), [2]);
        for d in [
            Decision::Allow,
            Decision::AllowSession,
            Decision::Deny,
            Decision::None,
        ] {
            assert_eq!(decided(&decision_json(d)), d);
        }
    }

    #[test]
    fn what_is_not_a_request_is_refused() {
        assert_eq!(parse(1, "not json"), None);
        assert_eq!(parse(1, r#"{"cwd":"/p"}"#), None);
    }

    #[test]
    fn decisions_print_claude_codes_permission_request_output() {
        let allow: Value =
            serde_json::from_str(&decision_json(Decision::Allow)).unwrap_or_default();
        assert_eq!(
            allow["hookSpecificOutput"]["hookEventName"],
            "PermissionRequest"
        );
        assert_eq!(allow["hookSpecificOutput"]["decision"]["behavior"], "allow");
        assert!(
            allow["hookSpecificOutput"]["decision"]
                .get("message")
                .is_none()
        );
        let deny: Value = serde_json::from_str(&decision_json(Decision::Deny)).unwrap_or_default();
        assert_eq!(deny["hookSpecificOutput"]["decision"]["behavior"], "deny");
        assert!(deny["hookSpecificOutput"]["decision"]["message"].is_string());
        assert_eq!(decision_json(Decision::None), "");
    }

    #[test]
    fn an_audit_line_is_one_line_with_the_command_shortened() {
        let r = Request {
            id: 1,
            session_id: String::new(),
            project: "kestrel".into(),
            session: "abc".into(),
            tool: "Bash".into(),
            detail: format!("echo a\n{}", "x".repeat(300)),
            summary: None,
            question: "Allow Bash?".into(),
            for_session: false,
        };
        let line = audit_line(&r, Decision::Deny, "T");
        assert_eq!(line.matches('\n').count(), 1);
        assert!(line.starts_with("T\tkestrel\tBash\tdeny\techo a x"));
        assert!(line.trim_end().ends_with('…'));
        assert_eq!(
            line.trim_end()
                .split('\t')
                .nth(4)
                .map(|c| c.chars().count()),
            Some(160)
        );
    }
}
