//! Bluetooth: on, connected, or off (dimmed, still there to turn it on); opens the control
//! centre's Bluetooth page.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    if !app.bt.available {
        return Vec::new();
    }
    let (state, i, color) = if !app.bt.powered {
        ("off", Icon::BluetoothOff, s.ink_dim)
    } else if app.bt.connected().next().is_some() {
        ("connected", Icon::BluetoothConnected, s.ink)
    } else {
        ("on", Icon::Bluetooth, s.ink)
    };
    let active = super::control_on(app, open, control::Page::Main);
    vec![
        symbol_chip(app, s, state, i, color, active)
            .on_press(control_at(control::Page::Main, o.id)),
    ]
}
