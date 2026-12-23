//! The coding agents' sessions (`services::agents`), as Claude's own mark in the bar, alive
//! as they are: at work, it is in the accent over an accent halo (a call 2026-12-05: at work
//! it is the bright one; before, work was a plain white mark and the wait was the accent, the
//! wrong way round for the user); waiting for you, plain; failed, red; all done, dim,
//! and after a while (`tok::HOLD_AGENT_DONE`) nothing. Several sessions: their count beside
//! it, in ink (the accent is "on" only, never words). A click opens the Desk's Agents, their
//! home. Nothing while no session runs; the sessions are tracked whatever the bar shows
//! (`app::listen::running`).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::services::agents::{Session, Status};
use crate::theme::{Ink, Mark, Role};
use crate::ui::{self, fmt};
use std::time::SystemTime;

/// What a click opens: the Desk's Agents (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Agents);

/// How much of the edge the working arc covers.
pub const ARC: f32 = 0.28;
/// The halo behind the working mark: its accent's strength.
const HALO: f32 = 0.34;

/// A session's state as every place draws it, the bar, the Desk and the island
/// (CONSISTENCY-2026-12-16 A2: a failure was red Claude in the bar, a red ✕ in the Desk and
/// plain Claude in the island): always Claude's mark, in the state's mark (at work the accent,
/// "on"; failed red; waiting and done plain), and the ink of its words (strong when it needs
/// you, a wait or a failure; quiet while it works or is done). Where a mark is drawn without a
/// well (the bar, the island), a plain one takes its words' ink.
pub fn look(status: Status) -> (Mark, Ink) {
    match status {
        Status::Working => (Mark::On, Ink::Secondary),
        Status::Waiting => (Mark::Off, Ink::Primary),
        Status::Done => (Mark::Off, Ink::Secondary),
        Status::Failed => (Mark::Bad, Ink::Primary),
    }
}

/// `look`'s colour for a glyph without a well: the mark's, or its words' ink when plain.
pub fn tint(s: Scheme, status: Status) -> crate::theme::Color {
    match look(status) {
        (Mark::Off, ink) => ink.color(s),
        (m, _) => m.color(s),
    }
}

/// What the bubble shows: the sessions' state, and how many it counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Summary {
    pub status: Status,
    /// The sessions in that state (waiting) or at work at all (working, failed); 0 when done.
    pub count: usize,
    /// More than one session is not done.
    pub several: bool,
}

/// The sessions' state as one: someone waiting for you first, then a failure, then work, else
/// all done. None when there is nothing to show: no session, or all done for longer than
/// `HOLD_AGENT_DONE`.
pub fn summary(agents: &[Session], now: SystemTime) -> Option<Summary> {
    let count = |st: Status| agents.iter().filter(|a| a.status == st).count();
    let live = agents.iter().filter(|a| a.status != Status::Done).count();
    let status = [Status::Waiting, Status::Failed, Status::Working]
        .into_iter()
        .find(|st| count(*st) > 0);
    let Some(status) = status else {
        let last = agents.iter().map(|a| a.since).max()?;
        let quiet = now.duration_since(last).unwrap_or_default();
        return (quiet < tok::HOLD_AGENT_DONE).then_some(Summary {
            status: Status::Done,
            count: 0,
            several: false,
        });
    };
    Some(Summary {
        status,
        count: if status == Status::Waiting {
            count(status)
        } else {
            live
        },
        several: live > 1,
    })
}

/// When the bubble, all done, goes (ms since the epoch): a wake then, so it does.
pub fn done_until(agents: &[Session], now: SystemTime) -> Option<u64> {
    let s = summary(agents, now)?;
    if s.status != Status::Done {
        return None;
    }
    let at = agents.iter().map(|a| a.since).max()? + tok::HOLD_AGENT_DONE;
    at.duration_since(std::time::UNIX_EPOCH)
        .ok()
        .map(|d| u64::try_from(d.as_millis()).unwrap_or(u64::MAX))
}

/// Hidden with no session (or all done a while); all done, ambient; at work or failed,
/// notable; one waiting for you, it needs you (the island says which: `app::attention`).
pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    // An agent the island's slot shows (waiting, or a failure not seen) is counted there once:
    // the bar's "✱ 1" beside the island's "✱ 2" counted them twice (AUDIT-SURFACES §1).
    if bar.cx.config.bar.contains("island")
        && matches!(
            bar.attention,
            Some(super::island::moment::Attention::Agent(..))
        )
    {
        return Level::Hidden;
    }
    match summary(bar.cx.agents, SystemTime::now()).map(|s| s.status) {
        None => Level::Hidden,
        Some(Status::Done) => Level::Ambient,
        Some(Status::Working | Status::Failed) => Level::Notable,
        Some(Status::Waiting) => Level::NeedsYou,
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let Some(sum) = summary(bar.cx.agents, SystemTime::now()) else {
        return Vec::new();
    };
    let count = sum
        .several
        .then(|| ui::figures(s, &fmt::count(sum.count), Role::Body, Ink::Primary).key("count"));
    vec![
        states(
            s,
            button(s, sum.status, count),
            super::control_on(bar, open, crate::panels::desk::DeskPage::Agents),
        )
        .on_press(opens(OPENS, o.id)),
    ]
}

/// The bubble: the mark filling a round button, and the count beside it, the bubble growing
/// into a capsule to hold it, the count as far from its end as the mark's glyph is from the
/// other. At work the whole bubble is the accent halo, count and all: a halo behind the mark
/// alone left the count stuck to its edge, outside it (a report 2026-12-15).
#[expect(
    clippy::disallowed_methods,
    reason = "the bar's button height (tok::BAR_ITEM, one measure with the island's), which the \
              mark fills"
)]
fn button(s: Scheme, status: Status, count: Option<View>) -> View {
    let air = (tok::BAR_ITEM - Role::Body.icon()) / 2.0;
    let end = if count.is_some() { air } else { 0.0 };
    let mut b = row()
        .h(tok::BAR_ITEM)
        .pad(0.0, 0.0, end, 0.0)
        .center_cross()
        .radius(tok::FULL)
        .child(mark(s, status))
        .children(count);
    if status == Status::Working {
        b = b.fill(rgba(s.accent.scale_alpha(HALO)));
    }
    b
}

/// A state's mark, a bar button across: Claude's mark in the state's colour (a mark's colours:
/// the accent at work, "on"; red failed), sized as the bar's body text's glyphs.
#[expect(
    clippy::disallowed_methods,
    reason = "the mark fills the bar's button (tok::BAR_ITEM)"
)]
fn mark(s: Scheme, status: Status) -> View {
    let ink = tint(s, status);
    let d = tok::BAR_ITEM;
    el().key("agents")
        .size(d, d)
        .center()
        .child(tinted(Icon::Claude, ink).key("agents-claude"))
}
