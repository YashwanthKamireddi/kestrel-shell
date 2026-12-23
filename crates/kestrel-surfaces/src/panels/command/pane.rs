//! What can be done with a herdr pane's output, from the menu of the terminal window showing
//! it (Ctrl+K on its row, or Ctrl+K with nothing chosen when Command opened over it):
//! docs/research/LINUX-SHELLS-DEEP-2026-12-15.md §4.1 and §4.2.
//!
//! - **Open the next error**: Emacs' `next-error` (compilation mode) for any pane. Its last
//!   lines are read (`herdr::read`), every `file:line` in them found by plumbing's own rule
//!   (`plumb::places`) and looked for on the disk from the pane's folder first, then each is
//!   opened in the user's editor at its line, one per press (`Cursor`). A new output starts again at
//!   its first place.
//! - **Send its last output to an agent**: the same lines pasted into a coding agent's pane, with
//!   `herdr::paste`'s rules (control characters stripped; refused where herdr sees no agent).
//! - **Tell me when it prints…**: the query becomes the text to wait for (`State::asking`), and
//!   Enter asks `app::watch` (herdr pushes the match: nothing polls).
//!
//! Nothing is read until one is chosen.

use super::*;
use crate::services::herdr;

/// The lines of a pane's output read for its errors and sent to an agent.
const LAST: u32 = 200;

/// Something done with a pane's output.
#[derive(Clone, Debug, PartialEq)]
pub enum PaneDo {
    NextError,
    /// Its last output pasted into this agent's pane.
    Send(AgentPane),
    /// Told once it prints the text typed (`State::asking`).
    Prints,
}

/// Where "Open the next error" is: the pane, the places its output named when last read, and
/// the next one's index.
#[derive(Clone, Debug)]
pub struct Cursor {
    pane: String,
    places: Vec<String>,
    next: usize,
}

/// The herdr pane window `w` shows: the one titled as the window (a herdr client titles its
/// terminal as the pane it shows), the one shown in its workspace first among equals.
pub(super) fn of_window<'a>(
    st: &'a State,
    w: &crate::services::hyprland::Window,
) -> Option<&'a herdr::Pane> {
    let mut titled = st.panes.iter().filter(|p| p.titled(&w.title));
    let first = titled.next()?;
    Some(
        std::iter::once(first)
            .chain(titled)
            .find(|p| p.focused)
            .unwrap_or(first),
    )
}

/// A pane's name as the island says it: its first title, else its id.
fn name(p: &herdr::Pane) -> String {
    p.titles.first().cloned().unwrap_or_else(|| p.id.clone())
}

/// The actions on pane `p` for its window's menu: the next error, its output to each other
/// agent's pane, told when it prints.
pub(super) fn actions<'a>(p: &'a herdr::Pane, live: &'a Live) -> Vec<Entry<'a>> {
    std::iter::once(Entry::Pane(p, PaneDo::NextError))
        .chain(
            live.agents
                .iter()
                .filter(|a| a.pane != p.id)
                .map(|a| Entry::Pane(p, PaneDo::Send(a.clone()))),
        )
        .chain(std::iter::once(Entry::Pane(p, PaneDo::Prints)))
        .collect()
}

/// An action's words (`asking`: the text typed so far, while it is asked for).
pub(super) fn label(d: &PaneDo, asking: Option<&str>) -> String {
    match (d, asking) {
        (PaneDo::NextError, _) => "Open the next error".into(),
        (PaneDo::Send(a), _) => format!("Send its last output to {}", a.label),
        (PaneDo::Prints, Some(t)) if !t.trim().is_empty() => {
            format!("Tell me when it prints \u{201c}{}\u{201d}", t.trim())
        }
        (PaneDo::Prints, _) => "Tell me when it prints\u{2026}".into(),
    }
}

pub(super) fn glyph(d: &PaneDo) -> Icon {
    match d {
        PaneDo::NextError => Icon::Pencil,
        PaneDo::Send(_) => Icon::Claude,
        PaneDo::Prints => Icon::Bell,
    }
}

/// `d` done with pane `p`.
pub(super) fn act(st: &mut State, live: &Live, p: herdr::Pane, d: PaneDo) -> Act {
    match d {
        // Read, its places found, then opened (`found`).
        PaneDo::NextError => {
            let mut bases = plumb::Bases::of(st, live, None);
            if !p.cwd.is_empty() {
                bases.dirs.insert(0, PathBuf::from(&p.cwd));
            }
            let id = p.id.clone();
            Act::Run(Task::perform(
                async move {
                    let text = herdr::read(&p.id, LAST).await?;
                    super::super::blocking("Finding the places in a pane's output", move || {
                        plumb::settle(plumb::places(&text), &bases)
                    })
                    .await
                },
                move |r| Message::PaneErrors(id.clone(), r),
            ))
        }
        // Never while the session is locked or the screen is shared (`agents_refused`).
        PaneDo::Send(_) if live.agents_refused.is_some() => {
            let why = live.agents_refused.unwrap_or_default();
            Act::Failed("Not sent".into(), why.into())
        }
        PaneDo::Send(a) => {
            let to = a.pane.clone();
            Act::Try(
                "Not sent",
                Task::future(async move {
                    let text = herdr::read(&p.id, LAST).await?;
                    herdr::paste(&to, text.trim_end()).await
                }),
            )
            .and(Act::Close)
        }
        // The query is the text from now on (`asking`).
        PaneDo::Prints => {
            super::update::close_menu(st);
            st.nav.go(Route::Asking(p));
            st.query.clear();
            st.selected = 0;
            st.touched = true;
            Act::None
        }
    }
}

/// The text typed while "Tell me when it prints…" is asked: watched (`app::watch`), and the
/// surface closes. Nothing typed: nothing yet.
pub(super) fn ask(st: &mut State) -> Act {
    let text = st.query.trim().to_string();
    if text.is_empty() {
        return Act::None;
    }
    let Some(Route::Asking(p)) = st.nav.remove(|r| matches!(r, Route::Asking(_))) else {
        return Act::None;
    };
    st.query.clear();
    Act::TellWhen(crate::panels::action::Ask::Prints {
        label: name(&p),
        pane: p.id,
        text,
    })
    .and(Act::Close)
}

/// A pane's places read (`Message::PaneErrors`): the next one opened in the user's editor at its line.
/// The same output as last time goes on from where it was; after its last, a press says so and
/// the next starts again at the first.
pub(super) fn found(
    st: &mut State,
    live: &Live,
    pane: String,
    r: Result<Vec<plumb::Thing>, String>,
) -> Act {
    let places = match r {
        Ok(v) => v,
        Err(why) => return Act::Failed("Not read".into(), why).and(Act::Close),
    };
    if places.is_empty() {
        return Act::Notice(Icon::Pencil, "Its output names no file and line".into())
            .and(Act::Close);
    }
    let texts: Vec<String> = places.iter().map(plumb::Thing::text).collect();
    let i = match &st.errors {
        Some(c) if c.pane == pane && c.places == texts => c.next,
        _ => 0,
    };
    let n = places.len();
    if i >= n {
        st.errors = Some(Cursor {
            pane,
            places: texts,
            next: 0,
        });
        return Act::Notice(Icon::Pencil, "No more errors in its output".into()).and(Act::Close);
    }
    st.errors = Some(Cursor {
        pane,
        places: texts,
        next: i + 1,
    });
    Act::Notice(
        Icon::Pencil,
        format!(
            "Error {} of {}",
            crate::ui::fmt::count(i + 1).as_str(),
            crate::ui::fmt::count(n).as_str()
        ),
    )
    .and(plumb::act(
        &places[i],
        plumb::Verb::Edit,
        live.editor.clone(),
        plumb::Bases::default(),
    ))
}
