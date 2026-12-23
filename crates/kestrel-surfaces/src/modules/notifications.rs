//! Notifications: a bell, with the count of unseen ones, or crossed out in Do not disturb and
//! in a focus session (which holds them and hides the count); opens the Desk on its
//! Notifications, under the bell. Right click: Do not disturb on or off. With the island in the
//! bar it holds the bell, and this module draws nothing.
//!
//! Levels: unseen ones, or held, are notable (full ink); all seen, ambient. The count is ink,
//! never the accent: the accent means "on" only (DESIGN-v2 §11, B1; it was the accent's, which
//! read as a switch that was on).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: the Desk's Notifications (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Notifications);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if bar.cx.config.bar.contains("island") {
        Level::Hidden
    } else if bar.cx.dnd || bar.focusing || bar.unseen > 0 {
        Level::Notable
    } else {
        Level::Ambient
    }
}

/// The bell as every place draws it (the bar's bell, the island's mark): crossed while the
/// notifications are held (Do not disturb, a focus session; no count), with its dot and the
/// count while some are unseen, plain once seen. Whether it is news: held or unseen (the
/// island shows only news). The two held their own copies of this rule
/// (CONSISTENCY-2026-12-16 A7).
pub fn bell(bar: &Model<'_>) -> (Icon, Option<crate::ui::Figure>, bool) {
    if bar.cx.dnd || bar.focusing {
        (Icon::BellOff, None, true)
    } else if bar.unseen > 0 {
        (Icon::BellDot, Some(fmt::count(bar.unseen)), true)
    } else {
        (Icon::Bell, None, false)
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let active = super::control_on(bar, open, crate::panels::desk::DeskPage::Notifications);
    let ink = level(bar, o).text();
    // One button in every state (`capsule`), so the bell is the same element throughout: it
    // swaps glyph and widens for the count. A circle alone, a capsule with the count.
    let (glyph, count, _) = bell(bar);
    let count = count.map(|c| ui::figures(s, &c, Role::Body, ink).key("count"));
    let content = ui::row(Space::Tight)
        .center_cross()
        .child(ui::icon(s, glyph, Role::Body, ink))
        .children(count);
    vec![
        capsule(s, content, active)
            // Its list opens under the bell (it opened at the island, the bar's centre,
            // wherever the bell was: DESIGN-SYSTEM §12 #4).
            .on_press(opens(OPENS, o.id))
            // Its right click opens its menu (`modules::actions_of`), never acts by itself.
            .on_right_press(opens(Route::Menu("notifications"), o.id)),
    ]
}
