//! Time and date (without the island); opens the Desk's Calendar. Ambient: the time `BodyStrong`
//! in full ink, tabular, in the user's 12 or 24 h (`ui::fmt::time`; the one emphasised thing in the
//! bar), the date in the ambient ink, in the short of the shell's two date formats.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: the Desk's Calendar (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Calendar);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    // The island is the time pill; a clock beside it would show the time twice.
    if bar.cx.config.bar.contains("island") {
        Level::Hidden
    } else {
        Level::Ambient
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let c = &bar.cx.config.clock;
    let time = if c.seconds {
        fmt::time_seconds(&bar.now, c.format)
    } else {
        fmt::time(&bar.now, c.format)
    };
    // With no island in the bar the clock holds the level-3 slot (`island::level_three`).
    let mut r = ui::row(Space::Related)
        .center_cross()
        .children(super::island::level_three(bar, s))
        .child(ui::figures_held(
            s,
            &time,
            &fmt::time_widest(c.format, c.seconds),
            Role::BodyStrong,
            Ink::Primary,
        ));
    if c.date {
        r = r.child(ui::text(
            s,
            fmt::date_short(&bar.now),
            Role::Body,
            level(bar, o).text(),
        ));
    }
    if let Some(v) = super::island::visualiser(bar, s) {
        r = r.child(v);
    }
    let active = super::control_on(bar, open, crate::panels::desk::DeskPage::Calendar);
    vec![chip(s, r, active).on_press(opens(OPENS, o.id))]
}
