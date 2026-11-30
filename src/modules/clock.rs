//! Time and date (without the island); opens the calendar.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    // The island is the time pill; a clock beside it would show the time twice.
    if app.config.bar.contains("island") {
        return Vec::new();
    }
    let mut r = row().gap(tok::M).center_cross().child(figures(
        app.time_text(),
        text::BODY,
        s.ink,
        theme::SEMIBOLD,
    ));
    if app.config.clock.date {
        r = r.child(label(
            app.now.format("%a %-d %b").to_string(),
            text::SMALL,
            s.ink,
        ));
    }
    if let Some(v) = super::island::visualiser(app, s) {
        r = r.child(v);
    }
    let active = open == Some(PanelKind::Calendar);
    vec![chip(s, r, active).on_press(toggle(PanelKind::Calendar, o.id))]
}
