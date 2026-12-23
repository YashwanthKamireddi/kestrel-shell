//! Act on many (docs/research/WORLD-UX-2026-12-15.md §1 #18): Shift+↓ and Shift+↑ mark the
//! rows they pass over, and while rows are marked, Ctrl+K, a right click, the chords and the
//! detail act on all of them at once, with what they all share: "Close 4 windows", "Copy 3
//! paths", "Send 3 files to <agent>", "End 2 processes", "Delete 3 clips".
//!
//! The design is Embark's and Linear's. Embark's `embark-act-all` acts on "the full candidate
//! set, or on a user-made selection", and `embark-export` / `embark-collect` hand that set on
//! as one (oantolin/embark, README): one verb, every marked thing. Linear's multi-select marks
//! rows on the way (Shift with the arrows extends from where the run began; going back unmarks
//! what the run marked), and its one command menu then acts on the selection, offering only
//! the actions every selected issue has; Esc clears the selection. Here the same: a run starts
//! where Shift was first held and keeps the marks made before it; the menu lists only what
//! every marked row can have done; a new query keeps the marks it still finds and drops the
//! rest (what is acted on is always what is seen marked); Esc lets the marks go before it
//! leaves a scope or closes the surface.
//!
//! The one confirm (`arm`, `app::undo`): closing windows and ending processes can't be put
//! back, so they ask once for all of them ("Close 4 windows?"), the same chord or Enter doing
//! it; deleting clips can, so it acts at once and the island offers Undo.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::ui::fmt;

/// A marked row, by the thing it shows, so a new query finds it again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Mark {
    /// A window, by its address.
    Window(String),
    File(PathBuf),
    /// A process, by its pid.
    Process(u32),
    /// A clipboard entry, by its number.
    Clip(u64),
}

/// Row `e`'s mark, if it can be marked (the things there is something to do to many of).
pub(super) fn of(e: &Entry<'_>) -> Option<Mark> {
    Some(match e {
        Entry::Window(w) => Mark::Window(w.address.clone()),
        Entry::File(p, _) => Mark::File(p.clone()),
        Entry::Process(p) => Mark::Process(p.pid),
        Entry::Clip(c) => Mark::Clip(c.entry.id),
        _ => return None,
    })
}

/// What every marked row can have done to it, done to all of them.
#[derive(Clone, Debug, PartialEq)]
pub enum Bulk {
    /// The windows closed, by their addresses (asked once for all).
    Close(Vec<String>),
    /// Their paths copied, one a line.
    CopyPaths(Vec<PathBuf>),
    /// Their paths typed into a coding agent's pane, not sent (the user presses Enter there).
    Send(Vec<PathBuf>, AgentPane),
    /// The processes ended (asked once for all): pid and name.
    End(Vec<(u32, String)>),
    /// The clipboard entries deleted, at once, undone by Ctrl+Z or the island's Undo.
    Delete(Vec<u64>),
}

/// "4 windows", "1 file".
fn things(n: usize, one: &str, many: &str) -> String {
    format!(
        "{} {}",
        fmt::count(n).as_str(),
        if n == 1 { one } else { many }
    )
}

impl Bulk {
    /// Its words in the menu and the detail; asked, its question.
    pub(super) fn label(&self, asked: bool) -> String {
        let ask = if asked { "?" } else { "" };
        match self {
            Bulk::Close(v) => format!("Close {}{ask}", things(v.len(), "window", "windows")),
            Bulk::CopyPaths(v) => format!("Copy {}", things(v.len(), "path", "paths")),
            Bulk::Send(v, a) => format!("Send {} to {}", things(v.len(), "file", "files"), a.label),
            Bulk::End(v) => format!("End {}{ask}", things(v.len(), "process", "processes")),
            Bulk::Delete(v) => format!("Delete {}", things(v.len(), "clip", "clips")),
        }
    }

    pub(super) fn icon(&self) -> Icon {
        match self {
            Bulk::Close(_) | Bulk::End(_) => Icon::X,
            Bulk::CopyPaths(_) => Icon::Copy,
            Bulk::Send(..) => Icon::Claude,
            Bulk::Delete(_) => Icon::Trash,
        }
    }

    /// Its chord, the one its kind's single action has (`actions::chord`): Ctrl+D the
    /// destructive one, Ctrl+C the copy.
    pub(super) fn chord(&self) -> Option<actions::Chord> {
        match self {
            Bulk::Close(_) | Bulk::End(_) | Bulk::Delete(_) => Some(actions::Chord::CtrlD),
            Bulk::CopyPaths(_) => Some(actions::Chord::CtrlC),
            Bulk::Send(..) => None,
        }
    }

    /// It can't be undone: asked once first (`arm`).
    pub(super) fn asks(&self) -> bool {
        matches!(self, Bulk::Close(_) | Bulk::End(_))
    }
}

/// The query the rows shown were found for (under the menu, the one it was opened on).
fn shown_query(st: &State) -> &str {
    st.actions()
        .map_or(st.query.as_str(), |(_, q, _)| q.as_str())
}

/// The marked rows the results show now, each thing once.
pub(super) fn marked<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    if st.marks().is_empty() {
        return Vec::new();
    }
    let mut seen: Vec<Mark> = Vec::new();
    results(st, live, shown_query(st))
        .into_iter()
        .filter(|e| match of(e) {
            Some(m) if st.marks().contains(&m) && !seen.contains(&m) => {
                seen.push(m);
                true
            }
            _ => false,
        })
        .collect()
}

/// Whether each of `list`'s rows is marked (empty: none is).
pub(super) fn flags(st: &State, list: &[Entry<'_>]) -> Vec<bool> {
    if st.marks().is_empty() {
        return Vec::new();
    }
    list.iter()
        .map(|e| of(e).is_some_and(|m| st.marks().contains(&m)))
        .collect()
}

/// What the marked rows are, in words and a glyph: "4 windows", or "5 marked" when they are
/// of several kinds.
pub(super) fn summary(marked: &[Entry<'_>]) -> (String, Icon) {
    let n = marked.len();
    let kinds: Vec<std::mem::Discriminant<Mark>> = marked
        .iter()
        .filter_map(of)
        .map(|m| std::mem::discriminant(&m))
        .fold(Vec::new(), |mut v, d| {
            if !v.contains(&d) {
                v.push(d);
            }
            v
        });
    match (kinds.len(), marked.first().and_then(of)) {
        (1, Some(Mark::Window(_))) => (things(n, "window", "windows"), Icon::AppWindow),
        (1, Some(Mark::File(_))) => (things(n, "file", "files"), Icon::File),
        (1, Some(Mark::Process(_))) => (things(n, "process", "processes"), Icon::Activity),
        (1, Some(Mark::Clip(_))) => (things(n, "clip", "clips"), Icon::Clipboard),
        _ => (format!("{} marked", fmt::count(n).as_str()), Icon::Check),
    }
}

/// What all the marked rows share, as the menu lists it: the windows closed; the files' paths
/// copied, then typed into each agent's pane; the processes ended; the clips deleted. Rows of
/// several kinds share nothing: one row says so.
pub(super) fn actions<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    let marked = marked(st, live);
    if marked.is_empty() {
        return Vec::new();
    }
    let all = |f: fn(&Entry<'_>) -> bool| marked.iter().all(f);
    if all(|e| matches!(e, Entry::Window(_))) {
        let v = marked
            .iter()
            .filter_map(|e| match e {
                Entry::Window(w) => Some(w.address.clone()),
                _ => None,
            })
            .collect();
        return vec![Entry::Many(Bulk::Close(v))];
    }
    if all(|e| matches!(e, Entry::File(..))) {
        let paths: Vec<PathBuf> = marked
            .iter()
            .filter_map(|e| match e {
                Entry::File(p, _) => Some(p.clone()),
                _ => None,
            })
            .collect();
        return std::iter::once(Entry::Many(Bulk::CopyPaths(paths.clone())))
            .chain(
                live.agents
                    .iter()
                    .map(|a| Entry::Many(Bulk::Send(paths.clone(), a.clone()))),
            )
            .collect();
    }
    if all(|e| matches!(e, Entry::Process(..))) {
        let v = marked
            .iter()
            .filter_map(|e| match e {
                Entry::Process(p) => Some((p.pid, p.name.clone())),
                _ => None,
            })
            .collect();
        return vec![Entry::Many(Bulk::End(v))];
    }
    if all(|e| matches!(e, Entry::Clip(_))) {
        let v = marked
            .iter()
            .filter_map(|e| match e {
                Entry::Clip(c) => Some(c.entry.id),
                _ => None,
            })
            .collect();
        return vec![Entry::Many(Bulk::Delete(v))];
    }
    vec![Entry::Failed("They have nothing in common to do")]
}

/// Shift+↑ (-1) or Shift+↓ (1): the keys move one row, and every row from where the run began
/// to the one they reach is marked, on top of the marks made before the run (moving back
/// unmarks what the run marked). The first press with no row lit lights the first (or the
/// last) and marks it. In the action menu, a script's choice or the emoji grid there is
/// nothing to mark: the arrow alone.
pub(super) fn extend(st: &mut State, live: &Live, d: i32) -> Act {
    if st.actions().is_some() || st.dmenu.is_some() || view::grid(st) {
        let arrow = if d < 0 {
            crate::panels::Key::Up
        } else {
            crate::panels::Key::Down
        };
        return key(st, arrow, live);
    }
    let rows = entries(st, live);
    let n = rows.len();
    if n == 0 {
        return Act::None;
    }
    let (from, to) = if shown(st) {
        let from = st.selected.min(n - 1);
        (from, (from as i32 + d).clamp(0, n as i32 - 1) as usize)
    } else {
        let at = if d > 0 { 0 } else { n - 1 };
        (at, at)
    };
    let (anchor, base) = st
        .marking
        .clone()
        .unwrap_or_else(|| (from, st.marks().to_vec()));
    let mut marks = base.clone();
    for e in &rows[anchor.min(to).min(n - 1)..=anchor.max(to).min(n - 1)] {
        if let Some(m) = of(e)
            && !marks.contains(&m)
        {
            marks.push(m);
        }
    }
    drop(rows);
    st.set_marks(marks);
    st.marking = Some((anchor, base));
    st.selected = to;
    st.touched = true;
    st.by_pointer = false;
    super::arm::disarm(st);
    view::settle(st, live);
    Act::None
}

/// The run of Shift+arrows is over (the keys moved alone, the pointer chose a row, the query
/// changed): the marks stay.
pub(super) fn end_run(st: &mut State) {
    st.marking = None;
}

/// The marks the new query (or scope) no longer finds let go: what is acted on is what is
/// seen marked.
pub(super) fn keep_found(st: &mut State, live: &Live) {
    st.marking = None;
    if st.marks().is_empty() {
        return;
    }
    let found: Vec<Mark> = results(st, live, &st.query).iter().filter_map(of).collect();
    let kept = st
        .marks()
        .iter()
        .filter(|m| found.contains(m))
        .cloned()
        .collect();
    st.set_marks(kept);
}

/// Every mark let go (their level off the back stack).
pub(super) fn clear(st: &mut State) {
    st.marking = None;
    st.set_marks(Vec::new());
}

/// A path as typed into an agent's prompt: in single quotes when it has a space or a quote.
fn quoted(p: &std::path::Path) -> String {
    let s = p.to_string_lossy();
    if s.chars()
        .any(|c| c.is_whitespace() || c == '\'' || c == '"')
    {
        format!("'{}'", s.replace('\'', "'\\''"))
    } else {
        s.into_owned()
    }
}

/// `b` done to all the marked rows; the marks then go.
pub(super) fn act(st: &mut State, live: &Live, b: Bulk) -> Act {
    match b {
        // Never while the session is locked or the screen is shared (`agents_refused`).
        Bulk::Send(..) if live.agents_refused.is_some() => {
            let why = live.agents_refused.unwrap_or_default();
            Act::Failed("Not sent".into(), why.into())
        }
        Bulk::Close(addresses) => {
            clear(st);
            let closes: Vec<Act> = addresses
                .iter()
                .filter_map(|a| live.windows.iter().find(|w| w.address == *a))
                .map(|w| crate::panels::window_menu::Do::Close.act(w))
                .collect();
            Act::Close.and(Act::Many(closes))
        }
        Bulk::CopyPaths(paths) => {
            clear(st);
            let text = paths
                .iter()
                .map(|p| p.to_string_lossy().into_owned())
                .collect::<Vec<_>>()
                .join("\n");
            Act::Run(Task::future(crate::panels::clipboard::copy_text_logged(text)).discard())
                .and(Act::Close)
        }
        Bulk::Send(paths, agent) => {
            clear(st);
            let text = paths
                .iter()
                .map(|p| quoted(p))
                .collect::<Vec<_>>()
                .join(" ");
            Act::Try(
                "Not sent",
                Task::future(
                    async move { crate::services::herdr::paste(&agent.pane, &text).await },
                ),
            )
            .and(Act::Close)
        }
        // Each asked to end (`system::end`: never one the session runs on nor another user's,
        // read from the process itself, so a pid reused since the reading is checked again);
        // the ended leave the rows at once, the first refusal is said.
        Bulk::End(procs) => {
            clear(st);
            close_menu(st);
            let mut refused = None;
            for (pid, _) in &procs {
                match crate::services::system::end(*pid) {
                    Ok(()) => {
                        if let Some(d) = &mut st.machine {
                            d.procs.retain(|p| p.pid != *pid);
                        }
                    }
                    Err(why) => {
                        refused.get_or_insert(why);
                    }
                }
            }
            match refused {
                Some(why) => Act::Failed("Not ended".into(), why),
                None => Act::None,
            }
        }
        // Out of the list at once, set aside in the history and kept to be undone, the
        // surface left open on the results (as one clip's Delete).
        Bulk::Delete(ids) => {
            clear(st);
            close_menu(st);
            let n = ids.len();
            if let Some(clips) = st.clips.as_mut() {
                clips.retain(|c| !ids.contains(&c.entry.id));
            }
            for id in &ids {
                st.texts.remove(id);
            }
            super::clips::set_aside(crate::services::clips::Delete::These(ids), n)
        }
    }
}
