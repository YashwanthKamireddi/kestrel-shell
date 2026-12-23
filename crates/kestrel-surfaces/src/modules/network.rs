//! Network: Wi-Fi strength, Ethernet, or offline; a press opens its home, the Wi-Fi tile's page
//! (DESIGN-SYSTEM §10 #5). Connected, it is ambient; offline, or on a network that does not
//! reach the internet (a sign-in page, a limited link), it is notable: drawn in full ink, since
//! that changes what you can do.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::services::network::{Connectivity, Link};

/// What a click opens: the Desk's Wi-Fi (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Wifi);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    let n = &bar.cx.net;
    if !n.available {
        return Level::Hidden;
    }
    let cut_off = n.link == Link::None
        || matches!(n.connectivity, Connectivity::Portal | Connectivity::Limited);
    if cut_off {
        Level::Notable
    } else {
        Level::Ambient
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let active = super::control_on(bar, open, desk::DeskPage::Wifi);
    vec![
        glyph_chip(s, desk::wifi_icon(bar.cx.net), level(bar, o).text(), active)
            .on_press(opens(OPENS, o.id)),
    ]
}
