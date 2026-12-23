//! Weather now: the sky's glyph (`ui::weather_icon`, the one picture of the sky everywhere) and
//! the temperature in the user's units; opens the Desk's Weather page, its home. Ambient once known; before the first reading (or with no place
//! set), hidden.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: the Desk's Weather (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Weather);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    // In the island instead.
    if !bar.cx.config.bar.stands_alone("weather") || bar.cx.weather.is_none() {
        Level::Hidden
    } else {
        Level::Ambient
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let Some(w) = &bar.cx.weather else {
        return Vec::new();
    };
    let active = super::control_on(bar, open, crate::panels::desk::DeskPage::Weather);
    let content = ui::row(Space::Tight)
        .center_cross()
        // The icon font's glyph at the bar's one icon size, like every other bar item, the same
        // glyph the Desk's Weather and the lock draw for this sky.
        .child(weather_glyph(w, s))
        .child(ui::figures(
            s,
            &fmt::temperature(w.temp, bar.cx.config.weather_units),
            Role::Body,
            level(bar, o).text(),
        ));
    vec![chip(s, content, active).on_press(opens(OPENS, o.id))]
}
