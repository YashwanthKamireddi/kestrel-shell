//! Pending updates, while there are any: a package and the count; opens Settings › Updates.

use super::kit::*;

pub fn view(app: &App, _o: &Output, s: Scheme, _open: Option<PanelKind>) -> Vec<View> {
    let n = app.updates.total();
    if n == 0 {
        return Vec::new();
    }
    let content = row()
        .gap(tok::S)
        .center_cross()
        .child(icon(Icon::Cube, tok::ICON, s.ink))
        .child(label(n.to_string(), text::SMALL, s.ink));
    vec![chip(s, content, false).on_press(send(Message::SettingsAt(
        crate::panels::settings::Page::Updates,
    )))]
}
