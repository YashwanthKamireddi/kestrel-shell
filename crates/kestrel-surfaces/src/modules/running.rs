//! What of yours runs (DESIGN-v2 §3, level 2; WORLD-UX §2 C2): a server glyph and how many, shown
//! only while a dev server listens (a port held by a program started from a terminal:
//! `services::ports::stream`) or a container is up; nothing, hidden. Open to the network, the
//! glyph is in the microphone's orange (something reachable from outside; a mark, the count stays
//! ink). A click toggles Command on what runs (`OPENS`), as every bar item toggles what it
//! opens: it was an "open", so a second click closed Command and made it again, a new surface
//! drawn from nothing under the pointer (a report 2026-12-15: "it reacts as a double click,
//! the panel glitches"). The separate Ports and Containers sheets and their two buttons were
//! this one thing twice.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::panels::command::Scope;
use crate::theme::{Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: Command on what runs (`Info::opens`).
pub const OPENS: Route = Route::Command(Scope::Running);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if bar.ports.is_empty() && bar.containers_running == 0 {
        Level::Hidden
    } else {
        Level::Notable
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let ink = level(bar, o).text();
    // A port the network can reach: the warning's mark, as its row in Command (it was the
    // microphone's privacy orange: CONSISTENCY-2026-12-16 B9).
    let glyph = if bar.ports.iter().any(|p| p.exposed) {
        tinted(Icon::Server, crate::theme::Mark::Warn.color(s))
    } else {
        ui::icon(s, Icon::Server, Role::Body, ink)
    };
    let content = ui::row(Space::Tight)
        .center_cross()
        .child(glyph)
        .child(ui::figures(
            s,
            &fmt::count(bar.ports.len() + bar.containers_running),
            Role::Body,
            ink,
        ));
    let on = open == Some(PanelKind::Command)
        && crate::panels::command::scope_now(bar.command) == Scope::Running;
    vec![chip(s, content, on).on_press(opens(OPENS, o.id))]
}
