//! The ports your programs listen on (`services::ports`): a server glyph and how many, shown
//! while any is open; a click lists them (`panels::ports`). Off unless added to the bar.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    if app.ports.is_empty() {
        return Vec::new();
    }
    // Open to the network: said in the microphone's orange (something reachable from outside).
    let exposed = app.ports.iter().any(|p| p.exposed);
    let colour = if exposed {
        s.fade(theme::in_use::MIC)
    } else {
        s.ink
    };
    let content = row()
        .gap(tok::S)
        .center_cross()
        .child(icon(Icon::Server, tok::ICON, colour))
        .child(label_w(
            app.ports.len().to_string(),
            text::SMALL,
            s.ink,
            theme::SEMIBOLD,
        ));
    vec![chip(s, content, open == Some(PanelKind::Ports)).on_press(toggle(PanelKind::Ports, o.id))]
}
