//! The Desk's Agents page (what the agents panel was, at parity, and P2, P6 and P14 placed:
//! docs/qa/B-panels.md): each account's plan limits (5-hour and 7-day, how much is used and
//! when it resets), then every session, one waiting for you first: its title, project, state
//! and for how long; what it asks or what it is doing now ("Bash: make install · 1 min 12 s");
//! its context used; what its last finished turn said; its own background agents under it. A
//! press goes to its session (its herdr pane or terminal). Approving a tool call stays on the
//! approval card of the prompt process (`panels::approve`). With no session and Claude Code
//! not connected to kestrel, it says so, and a press opens Settings › Agents.

#![deny(clippy::disallowed_methods)]

use super::sections::{end_slot, lead_slot, line, words};
use super::*;
use crate::services::agents::{Activity, Limits, Session, Status, SubAgent, Window};
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::core::{Lit, View, send};
use crate::ui::{Figure, Kit, Well, fmt};
use std::time::SystemTime;

/// The room under a session's words: the column less the row's sides, the mark and the gap.
const UNDER_W: f32 = INNER - 2.0 * super::sections::SIDE - Height::Control.px() - Space::Inset.px();
/// A time's room ("12 min 40 s").
const TIME_W: f32 = 72.0;
/// A limit's name ("5 hours") and its figure.
const NAME_W: f32 = 56.0;
const FIGURE_W: f32 = 40.0;
/// A limit's level: the column less its sides, its name's, its figure's and its time's room.
const LIMIT_W: f32 =
    INNER - 2.0 * super::sections::SIDE - NAME_W - FIGURE_W - TIME_W - 3.0 * Space::Inset.px();
/// The context's level under a session's words.
const CONTEXT_W: f32 = UNDER_W - NAME_W - FIGURE_W - 2.0 * Space::Inset.px();

/// How long since `then`: one span style everywhere ("45 s", "3 min 12 s", "1 h 4 min").
pub fn elapsed(now: SystemTime, then: SystemTime) -> Figure {
    fmt::span(now.duration_since(then).unwrap_or_default())
}

/// A tool call in words: "Bash: make install", or the tool alone.
pub fn call(a: &Activity) -> String {
    let tool = a
        .tool
        .strip_prefix("mcp__")
        .and_then(|t| t.rsplit("__").next())
        .unwrap_or(&a.tool);
    if a.detail.is_empty() {
        tool.to_string()
    } else {
        format!("{tool}: {}", a.detail)
    }
}

/// A tool's mark.
fn tool_icon(tool: &str) -> Icon {
    match tool {
        "Bash" => Icon::Terminal,
        "Read" | "Edit" | "MultiEdit" | "Write" | "NotebookEdit" => Icon::Code,
        "Grep" | "Glob" => Icon::Search,
        "WebFetch" | "WebSearch" => Icon::Globe,
        "Agent" | "Task" => Icon::Sparkles,
        _ => Icon::Activity,
    }
}

pub(in crate::panels::desk) fn page(model: &Model<'_>) -> (String, Option<View>, View) {
    let cx = &model.cx;
    let s = cx.scheme;
    let now = SystemTime::now();
    let n = model.cx.agents.len();
    let aside = (n > 0).then(|| {
        ui::text(
            s,
            format!("{n} session{}", if n == 1 { "" } else { "s" }),
            Role::Caption,
            Ink::Secondary,
        )
    });
    let mut body = ui::stack(Space::None)
        .w_full()
        .children(super::sections::way_back(model, s));
    // Each account's limits once, from the newest statusline of its sessions (P2).
    let mut accounts: Vec<&Limits> = Vec::new();
    for l in model
        .agent_details
        .values()
        .filter_map(|d| d.limits.as_ref())
    {
        if !accounts.iter().any(|a| a.account == l.account) {
            accounts.push(l);
        }
    }
    accounts.sort_by(|a, b| a.account.cmp(&b.account));
    for l in &accounts {
        body = body.child(limits(s, l, now).key(format!("limits-{}", l.account)));
    }
    if !accounts.is_empty() && n > 0 {
        body = body.child(k::rule(s));
    }
    if n == 0 {
        body = body.child(match model.desk.agents_connected {
            // Not connected: nothing will ever be reported, and it says why (CRITIQUE A2).
            Some(false) => k::hairline(
                s,
                line(Height::Row2)
                    .child(ui::mark(s, Icon::Claude, Well::Medium, Mark::Off))
                    .child(words(
                        s,
                        "Claude Code isn\u{2019}t connected",
                        "Its sessions are told to kestrel once it is",
                        Ink::Secondary,
                    ))
                    .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary)),
                Lit::Rest,
            )
            .key("connect")
            .on_press(send(wrap(Message::Open(crate::api::Command::Settings(
                Some(crate::panels::settings::Page::Agents),
            ))))),
            // Plainly empty: only a faint glyph (CLAUDE.md rule 4).
            _ => ui::empty(s, Icon::Claude).key("empty"),
        });
    }
    for a in in_order(model.cx.agents) {
        body = body.child(session(model, s, a, now).key(format!("agent-{}", a.id)));
    }
    if let Some(checks) = checks(model, s, now) {
        body = body.child(k::rule(s)).child(checks.key("checks"));
    }
    (DeskPage::Agents.name().to_string(), aside, body)
}

/// A failed check in words: "CI failed on main" (the island says it too).
pub fn ci_failed(run: &crate::services::ci::Run) -> String {
    if run.workflow.is_empty() {
        format!("Failed on {}", run.branch)
    } else {
        format!("{} failed on {}", run.workflow, run.branch)
    }
}

/// The repositories' checks on GitHub (WORLD-UX #14): each one's last run, the newest first,
/// its state in its mark and words and how long ago it ended (or how long it has run); a
/// press opens it in the browser. While they can't be read, one row says why. None with no
/// repository that has workflows.
fn checks(model: &Model<'_>, s: Scheme, now: SystemTime) -> Option<View> {
    use crate::services::ci::{Outcome, Problem};
    let ci = &model.ci;
    let mut rows: Vec<View> = Vec::new();
    if let Some(p) = &ci.problem {
        let (title, sub) = match p {
            Problem::SignedOut => (
                "Not signed in to GitHub".to_string(),
                "gh has no sign-in".to_string(),
            ),
            Problem::Refused => (
                "GitHub refused gh\u{2019}s sign-in".to_string(),
                "It has expired or was taken back".to_string(),
            ),
            Problem::Limited(at) => {
                let at = chrono::DateTime::<chrono::Local>::from(*at);
                (
                    "GitHub\u{2019}s rate limit is reached".to_string(),
                    format!(
                        "Asked again at {}",
                        fmt::time(&at, model.cx.config.clock.format).as_str()
                    ),
                )
            }
            Problem::Offline => (
                "Offline".to_string(),
                "GitHub can\u{2019}t be reached".to_string(),
            ),
            Problem::Failed(why) => ("Checks can\u{2019}t be read".to_string(), why.clone()),
        };
        rows.push(
            line(Height::Row2)
                .child(ui::mark(s, Icon::GitBranch, Well::Medium, Mark::Off))
                .child(words(s, title, sub, Ink::Secondary))
                .key("ci-why"),
        );
    }
    for r in &ci.repos {
        let run = &r.last;
        let (glyph, mark, state) = match run.outcome {
            Outcome::Passed => (Icon::Check, Mark::Good, "Passed"),
            Outcome::Failed => (Icon::X, Mark::Bad, "Failed"),
            Outcome::Running => (Icon::CircleDot, Mark::Off, "Running"),
            Outcome::Cancelled => (Icon::Ban, Mark::Off, "Cancelled"),
        };
        let sub = [state, run.workflow.as_str(), run.branch.as_str()]
            .into_iter()
            .filter(|w| !w.is_empty())
            .collect::<Vec<_>>()
            .join(" \u{b7} ");
        let when = if run.outcome == Outcome::Running {
            elapsed(now, run.since)
        } else {
            fmt::age(run.since, now)
        };
        let open = crate::services::compositor::Action::Open(run.url.clone());
        rows.push(
            k::hairline(
                s,
                line(Height::Row2)
                    .child(ui::mark(s, glyph, Well::Medium, mark))
                    .child(words(s, r.name.clone(), sub, Ink::Secondary))
                    .child(ui::figures(s, &when, Role::Caption, Ink::Tertiary)),
                Lit::Rest,
            )
            .key(format!("ci-{}", r.name))
            .on_press(send(crate::panels::Message::Batch(vec![
                crate::panels::Message::Close,
                crate::panels::Message::Dispatch(open),
            ]))),
        );
    }
    ui::section(s, "Checks", None, rows)
}

/// The sessions as the Desk lists them: the waiting ones first, the longest waiting on top (the
/// one that needs you, `waiting`), then the rest as they came.
pub(super) fn in_order(all: &[Session]) -> Vec<&Session> {
    let mut list: Vec<&Session> = all.iter().collect();
    list.sort_by_key(|a| {
        (
            a.status != Status::Waiting,
            (a.status == Status::Waiting).then_some(a.since),
        )
    });
    list
}

/// `e` in a slot `w` wide, at its start (a limit's name).
#[expect(
    clippy::disallowed_methods,
    reason = "a table's column: the limits' names line up"
)]
fn start_slot(w: f32, e: View) -> View {
    ui::row(Space::None).w(w).center_cross().child(e)
}

/// An account's plan limits: each window a level of what is used (the warning colour from
/// 80 %, the bad one from 95 %, as the notices are told) and when it resets.
fn limits(s: Scheme, l: &Limits, now: SystemTime) -> View {
    let whose = match l.account.as_str() {
        ".claude" => "Plan".to_string(),
        a => format!("Plan · {}", a.trim_start_matches('.')),
    };
    let window = |name: &str, w: Window| {
        let used = (w.used / 100.0).clamp(0.0, 1.0);
        let fill = Mark::fullness(used).unwrap_or(Mark::On);
        let left = w.resets_at.duration_since(now).unwrap_or_default();
        line(Height::Control)
            .child(start_slot(
                NAME_W,
                ui::text(s, name, Role::Caption, Ink::Secondary),
            ))
            .child(k::level_line(s, used, LIMIT_W, fill.color(s), false))
            .child(end_slot(
                FIGURE_W,
                ui::figures(s, &fmt::percent(w.used), Role::Body, Ink::Primary),
            ))
            .child(end_slot(
                TIME_W,
                ui::figures(s, &fmt::span(left), Role::Caption, Ink::Tertiary),
            ))
    };
    ui::stack(Space::None)
        .w_full()
        .child(
            line(Height::Control)
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    whose,
                    Role::Label,
                    Ink::Secondary,
                )))
                .child(ui::text(s, "Resets in", Role::Label, Ink::Secondary)),
        )
        .children(l.five_hour.map(|w| window("5 hours", w)))
        .children(l.seven_day.map(|w| window("7 days", w)))
}

/// One session: its mark and words (as the column's row), then what it asks or does, its
/// context, its last turn's summary and its background agents, under its words.
fn session(model: &Model<'_>, s: Scheme, a: &Session, now: SystemTime) -> View {
    let detail = model.agent_details.get(&a.id);
    // Its mark and words' ink, as every place draws it (`modules::agents::look`).
    let (mark, state_ink) = crate::modules::agents::look(a.status);
    let glyph = Icon::Claude;
    let sub = format!("{} · {}", a.project(), a.status.label());
    let head = line(Height::Row2)
        .child(ui::mark(s, glyph, Well::Medium, mark))
        .child(words(s, a.label(), sub, state_ink))
        .child(ui::figures(
            s,
            &elapsed(now, a.since),
            Role::Caption,
            Ink::Tertiary,
        ));
    let mut under = ui::stack(Space::None).grow();
    // What it asks when it waits or failed; else its tool call while at work. One line of
    // the same make as a tool call's (its glyph, its words), in the state's ink: it was a loose
    // body line between the rows (AUDIT-SURFACES §2, Desk › Agents).
    match a.status {
        Status::Waiting | Status::Failed if !a.message.is_empty() => {
            let glyph = if a.status == Status::Failed {
                Icon::Ban
            } else {
                Icon::BellRing
            };
            under = under.child(
                small_line()
                    .child(ui::icon(s, glyph, Role::Caption, state_ink))
                    .child(ui::row(Space::None).grow().child(ui::text_cut(
                        s,
                        a.message.clone(),
                        Role::Caption,
                        state_ink,
                    ))),
            );
        }
        Status::Working | Status::Waiting => {
            if let Some(c) = &a.activity {
                under = under.child(activity(s, c, now));
            }
        }
        _ => {}
    }
    // What its last finished turn said (P14), while it does not work again.
    if let Some(d) = detail.filter(|d| !d.summary.is_empty() && a.status != Status::Working) {
        under = under.child(ui::paragraph(
            s,
            crate::ui::two_lines(&d.summary, Role::Body.size(), UNDER_W),
            Role::Body,
            Ink::Secondary,
            UNDER_W,
        ));
    }
    // Its context used (P2): when to compact before quality drops.
    if let Some(c) = detail.and_then(|d| d.context) {
        let fill = Mark::fullness(c / 100.0).unwrap_or(Mark::Off);
        under = under.child(
            small_line()
                .child(start_slot(
                    NAME_W,
                    ui::text(s, "Context", Role::Caption, Ink::Secondary),
                ))
                .child(k::level_line(
                    s,
                    (c / 100.0).clamp(0.0, 1.0),
                    CONTEXT_W,
                    if fill == Mark::Off {
                        Ink::Secondary.color(s)
                    } else {
                        fill.color(s)
                    },
                    false,
                ))
                .child(end_slot(
                    FIGURE_W,
                    ui::figures(s, &fmt::percent(c), Role::Caption, Ink::Secondary),
                )),
        );
    }
    for g in &a.agents {
        under = under.child(sub_agent(s, g, now));
    }
    let mut r = ui::stack(Space::None).w_full().child(head);
    if !under_is_empty(a, detail) {
        r = r.child(
            ui::row(Space::Inset)
                .w_full()
                .inset(Space::Inset, Space::Related)
                .child(lead_slot())
                .child(under),
        );
    }
    k::hairline(s, r, Lit::Rest).on_press(send(crate::panels::Message::FocusAgent(a.id.clone())))
}

/// Whether a session has nothing to say under its words.
fn under_is_empty(a: &Session, d: Option<&crate::services::agents::Detail>) -> bool {
    let says = match a.status {
        Status::Waiting | Status::Failed if !a.message.is_empty() => true,
        Status::Working | Status::Waiting => a.activity.is_some(),
        _ => false,
    };
    !says
        && a.agents.is_empty()
        && d.is_none_or(|d| {
            d.context.is_none() && (d.summary.is_empty() || a.status == Status::Working)
        })
}

/// One line under a session's words, `Small` tall (on the grid whatever it holds).
fn small_line() -> View {
    ui::row(Space::Tight)
        .w_full()
        .tall(Height::Small)
        .center_cross()
}

/// A tool call with how long it has run: its tool's glyph, "Bash: make install", "1 min 12 s".
fn activity(s: Scheme, c: &Activity, now: SystemTime) -> View {
    small_line()
        .child(ui::icon(
            s,
            tool_icon(&c.tool),
            Role::Caption,
            Ink::Tertiary,
        ))
        .child(ui::row(Space::None).grow().child(ui::text_cut(
            s,
            call(c),
            Role::Caption,
            Ink::Secondary,
        )))
        .child(ui::figures(
            s,
            &elapsed(now, c.at),
            Role::Caption,
            Ink::Tertiary,
        ))
}

/// A background agent under its session: what it was asked to do, its own tool call, and how
/// long it has run.
fn sub_agent(s: Scheme, g: &SubAgent, now: SystemTime) -> View {
    let what = if g.description.is_empty() {
        g.kind.clone()
    } else {
        g.description.clone()
    };
    let mut words = ui::stack(Space::None).grow().child(
        small_line()
            // The working arc, the bar's agents mark's (still: no motion).
            .child(
                kestrel_ui::ring(
                    crate::modules::agents::ARC,
                    Role::Caption.icon(),
                    tok::XXS,
                    rgba(Ink::Secondary.color(s)),
                    rgba(s.ink.scale_alpha(tok::TRACK)),
                )
                .key(format!("ring-{}", g.id)),
            )
            .child(ui::row(Space::None).grow().child(ui::text_cut(
                s,
                what,
                Role::Caption,
                Ink::Primary,
            )))
            .child(ui::figures(
                s,
                &elapsed(now, g.since),
                Role::Caption,
                Ink::Tertiary,
            )),
    );
    if let Some(c) = &g.activity {
        words = words.child(
            small_line()
                .child(ui::icon(
                    s,
                    tool_icon(&c.tool),
                    Role::Caption,
                    Ink::Tertiary,
                ))
                .child(ui::text_cut(s, call(c), Role::Caption, Ink::Tertiary)),
        );
    }
    words.key(format!("sub-{}", g.id))
}

/// Made-up sessions for the screen pictures: one at work with two background agents, one
/// waiting, one done.
#[cfg(any(test, feature = "testing"))]
pub fn for_shots() -> Vec<Session> {
    use std::time::Duration;
    let now = SystemTime::now();
    let ago = |secs: u64| now - Duration::from_secs(secs);
    let session = |id: &str, cwd: &str, title: &str, status, secs| Session {
        id: id.into(),
        pid: 0,
        cwd: cwd.into(),
        name: String::new(),
        status,
        since: ago(secs),
        message: String::new(),
        tool: String::new(),
        parents: Vec::new(),
        herdr_pane: None,
        title: title.into(),
        activity: None,
        agents: Vec::new(),
    };
    let call = |tool: &str, detail: &str, secs| {
        Some(Activity {
            tool: tool.into(),
            detail: detail.into(),
            at: ago(secs),
        })
    };
    let mut work = session(
        "a",
        "/home/user/Projects/kestrel",
        "Agents bubble and panel",
        Status::Working,
        194,
    );
    work.activity = call("Bash", "make install", 72);
    work.agents = vec![
        SubAgent {
            id: "s1".into(),
            description: "Find where panels open from a bar button".into(),
            kind: "Explore".into(),
            since: ago(41),
            activity: call("Grep", "fn toggle", 3),
        },
        SubAgent {
            id: "s2".into(),
            description: "Review the diff".into(),
            kind: "reviewer".into(),
            since: ago(12),
            activity: call("Read", "agents.rs", 1),
        },
    ];
    let mut wait = session(
        "b",
        "/home/user/Projects/quince",
        "Checkout flow",
        Status::Waiting,
        38,
    );
    wait.message = "Claude needs your permission to use Bash".into();
    wait.activity = call("Bash", "npm run build", 38);
    let done = session(
        "c",
        "/home/user/Projects/sentinel",
        "Rate limiter tests",
        Status::Done,
        620,
    );
    vec![work, wait, done]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_call_reads_as_its_tool_and_detail() {
        let a = |tool: &str, detail: &str| Activity {
            tool: tool.into(),
            detail: detail.into(),
            at: SystemTime::UNIX_EPOCH,
        };
        assert_eq!(call(&a("Bash", "make install")), "Bash: make install");
        assert_eq!(call(&a("TodoWrite", "")), "TodoWrite");
        assert_eq!(call(&a("mcp__kestrel__windows", "")), "windows");
    }
}
