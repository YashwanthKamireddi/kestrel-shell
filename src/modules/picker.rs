//! The colour picker's button: a click picks a colour off the screen (`kestrel pick colour`,
//! `app::capture`), its code copied and shown in the island. Added or taken away in Settings ›
//! Bar, as every module.

use super::kit::*;

pub fn view(_app: &App, _o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    vec![
        icon_chip(s, Icon::Pipette, s.ink, open == Some(PanelKind::Picker))
            .on_press(send(Message::Ipc("pick colour".into()))),
    ]
}
