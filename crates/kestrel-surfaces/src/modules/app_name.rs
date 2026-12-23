//! The focused window's app name (on the focused monitor only): ambient while a window has the
//! focus there, hidden otherwise.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Role, Space};
use crate::ui::{self, Kit};

pub fn level(bar: &Model<'_>, o: &Screen<'_>) -> Level {
    if bar.cx.hypr.focused_monitor != o.name || bar.cx.hypr.window_class.is_empty() {
        Level::Hidden
    } else {
        Level::Ambient
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    vec![
        ui::row(Space::None)
            .inset(Space::Related, Space::None)
            .center_cross()
            .child(ui::text(
                s,
                crate::services::apps::name_for_class(&bar.cx.hypr.window_class),
                Role::Body,
                level(bar, o).text(),
            )),
    ]
}
