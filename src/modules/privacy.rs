//! Shown only while something is in use: a screen recording (red dot and its time; a click
//! stops it), the screen shared, a camera in use, or an app recording from a microphone.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    privacy(app, o, s, open)
}

/// A privacy dot: an accent circle with what is in use. No hover text (design call 2026-11-13).
/// What is in use now, as the capsule's icons: the screen shared, the camera, the microphone.
pub fn glyphs(app: &App) -> Vec<Icon> {
    let mut g = Vec::new();
    // Shared with an app (PipeWire: exactly while it has it). A recording shows its own timer.
    if !app.screen_apps.is_empty() {
        g.push(Icon::ScreenShare);
    }
    if !app.camera_apps.is_empty() {
        g.push(Icon::Video);
    }
    if !app.audio.recording.is_empty() {
        g.push(Icon::Mic);
    }
    g
}

/// The privacy indicator (`modules::privacy`): a recording's timer (a click stops it) and the
/// capsule of what is in use, growing in and narrowing away on the render thread.
fn privacy(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let out = o.id;
    let recording = app.hypr.screencast && app.hypr.recording.is_some();
    let glyphs = app.privacy_on && !app.privacy_glyphs.is_empty();
    if !recording && !glyphs {
        return Vec::new();
    }
    // One row, the same air at both ends as above and below a glyph (a lone glyph is a
    // circle, as every bar button), and every part on the island's own spring: a part joining
    // or leaving makes room for itself while the bubble grows or shrinks with it, so nothing
    // ever lies over anything (a glyph scaled in place while the bubble's width jumped: the
    // camera drew over the microphone for a dozen frames, a recording 2026-11-27).
    let morph = crate::modules::island::morph();
    let pad = (tok::BAR_ITEM - tok::ICON) / 2.0;
    let part = |e: View| -> View {
        match morph {
            Some(m) => e
                .motion(m)
                .tones(kestrel_ui::Motion::EaseOut(std::time::Duration::ZERO))
                .away(kestrel_ui::Away::FADE.scale(0.5)),
            None => e,
        }
    };
    let mut parts: Vec<View> = Vec::new();
    // A recording under way: a red dot and its time (a click stops it).
    if recording {
        let secs = app
            .hypr
            .recording_since
            .and_then(|t| t.elapsed().ok())
            .map_or(0, |d| d.as_secs());
        let time = if secs >= 3600 {
            format!("{}:{:02}:{:02}", secs / 3600, secs / 60 % 60, secs % 60)
        } else {
            format!("{}:{:02}", secs / 60, secs % 60)
        };
        let red = s.fade(theme::in_use::RECORDING);
        // Digits keep their place as they count (a fixed width per length).
        let digits = time.len() as f32 * 7.6;
        let mut r = row()
            .key("recording")
            .gap(tok::S)
            .center_cross()
            // A stop square, not a dot: it says a click ends the recording (macOS's menu-bar
            // stop button; a dot read as status only, a report 2026-11-28).
            .child(el().size(9.0, 9.0).radius(tok::XXS).fill(rgba(red)))
            .child(
                row()
                    .w(digits)
                    .child(label_w(time, text::BODY, s.ink, theme::SEMIBOLD)),
            );
        // Only the recorder shown is stopped.
        if app.hypr.recording_pid.is_some() {
            r = r.on_press(send(Message::StopRecording));
        }
        parts.push(part(r));
    }
    // What is in use: each thing's glyph in its own colour (green camera, orange microphone,
    // purple screen, as macOS, iOS and Android mark them).
    if glyphs {
        let colour = |g: Icon| {
            s.fade(match g {
                Icon::Video => theme::in_use::CAMERA,
                Icon::Mic => theme::in_use::MIC,
                _ => theme::in_use::SCREEN,
            })
        };
        for g in &app.privacy_glyphs {
            parts.push(part(el().key(format!("{g:?}")).child(icon(
                *g,
                tok::ICON,
                colour(*g),
            ))));
        }
    }
    let content = with_motion(
        row()
            .key("in-use")
            .h(tok::BAR_ITEM)
            .padding(pad, 0.0)
            .gap(tok::S)
            .center_cross()
            .children(parts),
        morph,
    );
    vec![
        states(s, content, open == Some(PanelKind::Privacy))
            .on_press(toggle(PanelKind::Privacy, out)),
    ]
}
