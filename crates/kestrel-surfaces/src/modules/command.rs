//! The Command button: the bar's way into the Command surface (the launcher, DESIGN-v2 §2.2),
//! at the bar's left on a fresh install (§11, B5), as Spotlight's magnifier sits in macOS's
//! menu bar. A press opens or closes it, centred, as `Super` does.

#![deny(clippy::disallowed_methods)]

use super::kit::*;

/// What a click opens: Command (`Info::opens`).
pub const OPENS: Route = Route::Surface(PanelKind::Command);

pub fn view(_bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let on = open == Some(PanelKind::Command);
    vec![glyph_chip(s, Icon::Search, Level::Ambient.text(), on).on_press(opens(OPENS, o.id))]
}
