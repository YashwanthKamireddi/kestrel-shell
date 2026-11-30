//! Battery: its charge (red when nearly empty), with the
//! percentage if chosen; opens the control centre's Power page.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let active = super::control_on(app, open, control::Page::Main);
    battery(app, o, s, active).into_iter().collect()
}

/// Battery (`modules::battery`): its charge, red when nearly empty,
/// with the percentage if chosen; opens the control centre.
fn battery(app: &App, o: &Output, s: Scheme, active: bool) -> Option<View> {
    let p = &app.power;
    if !p.has_battery {
        return None;
    }
    let low = p.percent < 15.0 && !p.charging && !p.held;
    let color = if low { s.bad } else { s.ink };
    let state = if p.charging {
        "charging"
    } else if low {
        "low"
    } else {
        "battery"
    };
    let glyph = symbol(app, state, control::battery_icon(p), color);
    let press = control_at(control::Page::Main, o.id);
    if !app.config.bar.battery_percent {
        return Some(round(s, glyph, active).on_press(press));
    }
    let content = row().gap(tok::S).center_cross().child(glyph).child(figures(
        format!("{:.0}%", p.percent),
        text::SMALL,
        color,
        theme::MEDIUM,
    ));
    Some(chip(s, content, active).on_press(press))
}
