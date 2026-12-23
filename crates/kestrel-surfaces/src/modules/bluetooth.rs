//! Bluetooth: shown only while a device is connected (notable), as macOS's menu bar and
//! Omarchy's bar leave it out otherwise. On with nothing connected, or off, it has nothing to
//! say (DESIGN-v2 §3, level 0): the Desk's Bluetooth tile turns it on and pairs. A press opens
//! its home, the tile's page (DESIGN-SYSTEM §10 #9).

#![deny(clippy::disallowed_methods)]

use super::kit::*;

/// What a click opens: the Desk's Bluetooth (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Bluetooth);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if bar.cx.bt.available && bar.cx.bt.powered && bar.cx.bt.connected().next().is_some() {
        Level::Notable
    } else {
        Level::Hidden
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let active = super::control_on(bar, open, desk::DeskPage::Bluetooth);
    vec![
        glyph_chip(s, Icon::BluetoothConnected, level(bar, o).text(), active)
            .on_press(opens(OPENS, o.id)),
    ]
}
