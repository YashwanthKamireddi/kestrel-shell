//! The privacy item, shown only while something is in use: a screen recording (its stop mark
//! and running time; a press on them stops it), the screen shared, a camera in use, an app
//! recording from a microphone. Dictation's microphone is the island's while the island shows
//! it (its pop-up: listening, then writing; `App::dictation`), one place for it; with no
//! island in the bar it is a microphone in use here like any other. It is the recording's home
//! (DESIGN-SYSTEM §10 #16): the island shows a recording only when this item is not in the bar,
//! with the same mark and time (`recording`).

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role, Space};
use crate::ui::{self, fmt};

/// What a click opens: what is in use, the Desk's Privacy page (`Info::opens`).
pub const OPENS: Route = Route::Desk(crate::panels::desk::DeskPage::Privacy);

/// Notable while something is in use or a recording runs; otherwise hidden.
pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if recording_runs(bar) || !shown(bar).is_empty() {
        Level::Notable
    } else {
        Level::Hidden
    }
}

/// What is in use now, as the capsule's icons: the screen shared, the camera, the microphone.
/// The capsule keeps them a moment after they end (`App::track_privacy`), so a moment's use
/// never blinks it in and out.
pub fn glyphs(bar: &Model<'_>) -> Vec<Icon> {
    let mut g = Vec::new();
    // Shared with an app (PipeWire: exactly while it has it). A recording shows its own timer.
    if !bar.cx.screen_apps.is_empty() {
        g.push(Icon::ScreenShare);
    }
    if !bar.cx.camera_apps.is_empty() {
        g.push(Icon::Video);
    }
    if mic_in_use(bar) {
        g.push(Icon::Mic);
    }
    g
}

/// An app records from a microphone that hears, dictation's own stream left out while the island shows
/// dictation (its one place): the streams of voxtype's daemon (`services::dictation::Status`),
/// by the process each comes from.
fn mic_in_use(bar: &Model<'_>) -> bool {
    let dictation: Vec<&str> = match bar.dictation.daemon.filter(|_| bar.dictation_shown) {
        Some(pid) => bar
            .cx
            .audio
            .recorders
            .iter()
            .filter(|a| !a.pids.is_empty() && a.pids.iter().all(|p| *p == pid))
            .map(|a| a.name.as_str())
            .collect(),
        None => Vec::new(),
    };
    // A muted microphone is not in use: the Sound item says it is muted (GNOME 50, ChromeOS).
    bar.cx
        .audio
        .listening()
        .into_iter()
        .any(|n| !dictation.contains(&n))
}

/// The capsule's icons as drawn (none once it has gone).
fn shown(bar: &Model<'_>) -> Vec<Icon> {
    if bar.privacy_on {
        bar.privacy_glyphs.to_vec()
    } else {
        Vec::new()
    }
}

/// A screen recording under way: its stop mark and how long it has run ("4:05", `fmt::running`),
/// a press on them stopping it when kestrel knows its recorder. None while none runs. The one
/// look of a recording in the bar: the island draws this when the privacy item is not there.
pub fn recording(bar: &Model<'_>, s: Scheme) -> Option<View> {
    if !recording_runs(bar) {
        return None;
    }
    let ran = bar
        .cx
        .hypr
        .recording_since
        .and_then(|t| t.elapsed().ok())
        .unwrap_or_default();
    let r = ui::row(Space::Tight)
        .key("recording")
        .center_cross()
        .child(ui::stop_mark())
        // Tabular: the digits keep their places as they count.
        .child(ui::figures(s, &fmt::running(ran), Role::Body, Ink::Primary));
    // Only the recorder shown is stopped.
    Some(if bar.cx.hypr.recording_pid.is_some() {
        r.reach_top().on_press(send(Message::StopRecording))
    } else {
        r
    })
}

/// A screen recording runs (Hyprland says the screen is cast, and kestrel knows its recorder's
/// file).
fn recording_runs(bar: &Model<'_>) -> bool {
    bar.cx.hypr.screencast && bar.cx.hypr.recording.is_some()
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let glyphs = shown(bar);
    let recording = recording(bar, s);
    if recording.is_none() && glyphs.is_empty() {
        return Vec::new();
    }
    // What is in use: each thing's glyph in its own colour (green camera, orange microphone,
    // purple screen, as macOS, iOS and Android mark them).
    let mark = |g: Icon| match g {
        Icon::Video => tinted(g, theme::in_use::CAMERA),
        Icon::Mic => tinted(g, theme::in_use::MIC),
        _ => tinted(g, theme::in_use::SCREEN),
    };
    let content = ui::row(Space::Related)
        .key("in-use")
        .center_cross()
        .children(recording)
        .children(
            glyphs
                .into_iter()
                .map(|g| el().key(format!("{g:?}")).child(mark(g))),
        );
    vec![
        capsule(
            s,
            content,
            super::control_on(bar, open, crate::panels::desk::DeskPage::Privacy),
        )
        .on_press(opens(OPENS, o.id)),
    ]
}
