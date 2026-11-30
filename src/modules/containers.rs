//! Containers running (`services::containers`): a container glyph and how many, shown while
//! any runs; a click lists them all (`panels::containers`). Off unless added to the bar.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    if app.containers_running == 0 {
        return Vec::new();
    }
    let content = row()
        .gap(tok::S)
        .center_cross()
        .child(icon(Icon::Container, tok::ICON, s.ink))
        .child(label_w(
            app.containers_running.to_string(),
            text::SMALL,
            s.ink,
            theme::SEMIBOLD,
        ));
    vec![
        chip(s, content, open == Some(PanelKind::Containers))
            .on_press(toggle(PanelKind::Containers, o.id)),
    ]
}
