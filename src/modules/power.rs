//! The power button: opens the power menu (which asks before anything destructive).

use super::kit::*;

pub fn view(_app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    vec![
        icon_chip(s, Icon::Power, s.ink, open == Some(PanelKind::Power))
            .on_press(toggle(PanelKind::Power, o.id)),
    ]
}
