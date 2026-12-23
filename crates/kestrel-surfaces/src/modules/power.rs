//! The power button: opens the power menu (which asks before anything destructive). Ambient:
//! always there, in the ambient ink.

#![deny(clippy::disallowed_methods)]

use super::kit::*;

/// What a click opens: the power menu (`Info::opens`).
pub const OPENS: Route = Route::Surface(PanelKind::Power);

pub fn view(_bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    vec![
        glyph_chip(
            s,
            Icon::Power,
            Level::Ambient.text(),
            open == Some(PanelKind::Power),
        )
        .on_press(opens(OPENS, o.id)),
    ]
}
