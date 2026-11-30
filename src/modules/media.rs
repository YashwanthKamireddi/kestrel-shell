//! Now playing: cover and title (in the pill style, a round bubble); opens the media panel.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    // In the island instead.
    if !app.config.bar.stands_alone("media") {
        return Vec::new();
    }
    // Pill styles: the music is a round bubble (one thing, one circle).
    if app.config.bar.style.floating() {
        return super::island::bubble(app, o, s).into_iter().collect();
    }
    let Some(p) = app.media.main() else {
        return Vec::new();
    };
    let active = open == Some(PanelKind::Media);
    let fg = if active { s.accent } else { s.ink };
    let content = row()
        .gap(tok::M)
        .center_cross()
        .child(art(s, p, 18.0, 5.0, 1.0))
        .child(label(crate::ui::ellipsize(&p.title, 32), text::SMALL, fg));
    vec![chip(s, content, active).on_press(toggle(PanelKind::Media, o.id))]
}
