//! Sound: the output's level; opens the Desk, where its volume row is (the sound's home).
//! Scrolling changes the volume (the bar's one wheel path for it); right click mutes. Ambient;
//! muted (or no output at all) it is notable, since it changes what you hear. A muted
//! microphone is said beside it for as long as it is muted (end-4's, caelestia's and noctalia's
//! bars keep it shown; GNOME and KDE show it only while an app records, so a mic muted before a
//! call goes unseen until someone says they cannot hear you).

#![deny(clippy::disallowed_methods)]

use super::kit::*;

/// What a click opens: the Desk, where its volume row is (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::Main);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    match bar.cx.audio.sink() {
        Some(d) if !d.muted && d.volume > 0.001 && !mic_muted(bar) => Level::Ambient,
        _ => Level::Notable,
    }
}

/// The microphone (the default one) is muted.
fn mic_muted(bar: &Model<'_>) -> bool {
    bar.cx.audio.source().is_some_and(|m| m.muted)
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    use crate::theme::{Role, Space};
    let active = super::control_on(bar, open, desk::DeskPage::Main);
    let ink = level(bar, o).text();
    let glyph = |key: &str, i: Icon| el().key(key).child(crate::ui::icon(s, i, Role::Body, ink));
    // One capsule in both states (a lone glyph is a circle), so its hover is kept.
    let content = crate::ui::row(Space::Related)
        .key("sound")
        .center_cross()
        .child(glyph("speaker", desk::level_icon(bar.cx.audio.sink())))
        .children(mic_muted(bar).then(|| glyph("mic-off", Icon::MicOff)));
    vec![
        capsule(s, content, active)
            .on_press(opens(OPENS, o.id))
            .on_scroll(|b: &mut Outbox, w| {
                let l = lines(w);
                if l != 0.0 {
                    b.messages.push(Message::VolumeStep(l));
                }
            }),
    ]
}
