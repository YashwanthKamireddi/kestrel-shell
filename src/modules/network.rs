//! Network: Wi-Fi strength, Ethernet, or offline; opens the
//! control centre's Wi-Fi page.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    if !app.net.available {
        return Vec::new();
    }
    let state = match app.net.link {
        crate::services::network::Link::Wired => "wired",
        crate::services::network::Link::Wifi => "wifi",
        crate::services::network::Link::None if !app.net.wifi_enabled => "off",
        crate::services::network::Link::None => "none",
    };
    let glyph = symbol(
        app,
        state,
        lit(app).unwrap_or(control::wifi_icon(&app.net)),
        s.ink,
    );
    let active = super::control_on(app, open, control::Page::Main);
    vec![round(s, glyph, active).on_press(control_at(control::Page::Main, o.id))]
}

/// While Wi-Fi has just connected (`App::wifi_lit`): its bars lighting up one by one, from none
/// to the signal it has (SF Symbols' variable colour), a step every `tok::WIFI_STEP`.
pub(crate) fn lit(app: &App) -> Option<Icon> {
    let t = app.wifi_lit?.elapsed().as_secs_f32();
    let steps = [
        Icon::WifiZero,
        Icon::Wifi1,
        Icon::Wifi2,
        Icon::Wifi3,
        Icon::Wifi,
    ];
    let now = control::strength_icon(app.net.strength);
    let top = steps.iter().position(|i| *i == now)?;
    let step = (t / crate::motion::secs(tok::WIFI_STEP).max(0.001)) as usize;
    (step < top).then(|| steps[step])
}
