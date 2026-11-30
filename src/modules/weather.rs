//! Weather now: the condition's icon in its colour and the temperature; opens the weather
//! panel.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    // In the island instead.
    if !app.config.bar.stands_alone("weather") {
        return Vec::new();
    }
    let Some(w) = &app.weather else {
        return Vec::new();
    };
    let active = open == Some(PanelKind::Weather);
    let content = row()
        .gap(tok::S)
        .center_cross()
        // The illustrated icon (design pick, 2026-11-22: Meteocons fill in the bar too).
        .child(weather_glyph(w, s))
        .child(label_w(
            app.temp(w.temp),
            text::BODY,
            s.ink,
            theme::SEMIBOLD,
        ));
    vec![chip(s, content, active).on_press(toggle(PanelKind::Weather, o.id))]
}
