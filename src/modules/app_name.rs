//! The focused window's app name (on the focused monitor only).

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    // Nothing focused here: no item at all, not an empty one.
    if app.hypr.focused_monitor != o.name || app.hypr.window_class.is_empty() {
        return Vec::new();
    }
    vec![row().padding(tok::S, 0.0).child(label(
        crate::services::apps::name_for_class(&app.hypr.window_class),
        text::SMALL,
        s.ink,
    ))]
}
