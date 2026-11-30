//! Sound: the output's level; opens the control centre's Sound page. Scrolling changes the
//! volume; right click mutes.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let active = super::control_on(app, open, control::Page::Main);
    vec![
        symbol_chip(
            app,
            s,
            if app.audio.sink().is_none_or(|d| d.muted) {
                "muted"
            } else {
                "sound"
            },
            control::level_icon(app.audio.sink()),
            s.ink,
            active,
        )
        .on_press(control_at(control::Page::Main, o.id))
        .on_right_press(send(Message::Change(crate::app::Change::SinkMute)))
        .on_scroll(|b: &mut Outbox, w| {
            let l = lines(w);
            if l != 0.0 {
                b.messages.push(Message::VolumeStep(l));
            }
        }),
    ]
}
