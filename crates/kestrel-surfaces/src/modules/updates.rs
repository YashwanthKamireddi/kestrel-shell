//! Pending updates, while there are any (notable): a package and the count; opens Settings ›
//! Updates. None, or during a focus session (a badge that asks for attention): hidden.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: Settings › Updates (`Info::opens`).
pub const OPENS: Route = Route::Settings(crate::panels::settings::Page::Updates);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if bar.updates.total() == 0 || bar.focusing {
        Level::Hidden
    } else {
        Level::Notable
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    let ink = level(bar, o).text();
    let content = ui::row(Space::Tight)
        .center_cross()
        .child(ui::icon(s, Icon::PackageUpdate, Role::Body, ink))
        .child(ui::figures(
            s,
            &fmt::count(bar.updates.total()),
            Role::Body,
            ink,
        ));
    vec![chip(s, content, false).on_press(opens(OPENS, o.id))]
}
