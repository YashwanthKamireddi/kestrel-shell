//! The Desk's Privacy page: what is using the camera, the microphone and the screen (GNOME's
//! and macOS's privacy indicator menus), reached from the bar's privacy item or `kestrel toggle
//! privacy`. Each device in use by its mark in its own in-use colour (the bar indicator's:
//! macOS's green camera, orange microphone) and its name, with the apps using it under it, each
//! by its icon and name; a screen recording with its Stop (GNOME's screen-cast indicator stops
//! it too); then what used the camera or microphone lately, with when (macOS's Control Center
//! "Recent"). It was a pop-up of its own holding one sentence most of the time (AUDIT-SURFACES
//! §3 #9, a yes 2026-12-17): one home, the Desk.

#![deny(clippy::disallowed_methods)]

use super::sections::{end_slot, line, words};
use super::*;
use crate::theme::{Color, Height, Ink, Mark, Role, Space, in_use};
use crate::ui::control::Kind;
use crate::ui::core::{View, rgba, send};
use crate::ui::{Kit, Shape, Well};

/// How long ago `t` was, as every age in the shell is written (`ui::fmt::age`: "now", "2 min",
/// "3 h").
fn ago(t: std::time::Instant) -> String {
    let now = std::time::SystemTime::now();
    ui::fmt::age(now - t.elapsed(), now).as_str().to_string()
}

/// A device's mark in a row's mark's place: its glyph on its own in-use colour.
#[expect(
    clippy::disallowed_methods,
    reason = "a device's in-use colour is its own, not one of the marks' (theme::in_use)"
)]
fn device(s: Scheme, i: Icon, tint: Color) -> View {
    let px = Well::Medium.px();
    ui::Column::DESK.slot(Some(
        kestrel_ui::el()
            .size(px, px)
            .center()
            .shaped(Shape::Sized(Height::Small))
            .fill(rgba(tint))
            .child(k::icon(i, Role::Body.icon(), s.base)),
    ))
}

/// An app by its icon and name, with what it did (the recent ones).
fn app(s: Scheme, name: &str, sub: Option<String>) -> View {
    let mark = ui::Column::DESK.slot(Some(k::app_icon(
        s,
        name,
        Well::Medium.px(),
        Icon::AppWindow,
    )));
    let words = match sub {
        Some(sub) => words(s, name.to_string(), sub, Ink::Secondary),
        None => ui::row(Space::None).grow().child(ui::text_cut(
            s,
            name.to_string(),
            Role::Body,
            Ink::Primary,
        )),
    };
    line(Height::Row).child(mark).child(words)
}

/// A device in use: its mark and name, then the apps using it.
fn group<S: AsRef<str>>(s: Scheme, i: Icon, tint: Color, what: &str, apps: &[S]) -> View {
    marked_group(s, device(s, i, tint), what, apps)
}

/// A group under any mark (a muted microphone's is the quiet one: nothing is heard).
fn marked_group<S: AsRef<str>>(s: Scheme, mark: View, what: &str, apps: &[S]) -> View {
    ui::stack(Space::None)
        .w_full()
        .child(
            line(Height::Row)
                .child(mark)
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    what,
                    Role::Body,
                    Ink::Primary,
                ))),
        )
        .children(apps.iter().map(|a| app(s, a.as_ref(), None)))
}

/// The page: its name, no aside, what is in use (or that nothing is), what was lately.
pub fn page(cx: &crate::panels::cx::Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let mut body = ui::stack(Space::None).w_full();
    let mut any = false;
    if !cx.camera_apps.is_empty() {
        any = true;
        body = body
            .child(group(s, Icon::Video, in_use::CAMERA, "Camera", cx.camera_apps).key("camera"));
    }
    // The microphone heard by apps, in its in-use colour; apps recording a muted one apart,
    // under the quiet mark: they hear nothing (GNOME 50 and ChromeOS drop the in-use mark).
    let listening = cx.audio.listening();
    if !listening.is_empty() {
        any = true;
        body = body.child(group(s, Icon::Mic, in_use::MIC, "Microphone", &listening).key("mic"));
    }
    let deaf = cx.audio.hearing_nothing();
    if !deaf.is_empty() {
        any = true;
        let mark = ui::Column::DESK.slot(Some(ui::mark(s, Icon::MicOff, Well::Medium, Mark::Off)));
        body = body.child(marked_group(s, mark, "Microphone muted", &deaf).key("mic-muted"));
    }
    if !cx.screen_apps.is_empty() {
        any = true;
        body = body.child(
            group(
                s,
                Icon::ScreenShare,
                in_use::SCREEN,
                "Screen shared",
                cx.screen_apps,
            )
            .key("screen"),
        );
    }
    if cx.hypr.recording.is_some() {
        any = true;
        // The one stop mark (a square, as the bar's recording item draws it) and its verb.
        let stop = k::kind(
            ui::row(Space::Related)
                .tall(Height::Small)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Small))
                .child(ui::stop_mark())
                .child(ui::text(s, "Stop", Role::Body, Ink::Primary)),
            s,
            Kind::Tonal,
        )
        .key("stop")
        .on_press(send(crate::panels::Message::StopRecording));
        body = body.child(
            line(Height::Row)
                .child(device(s, Icon::Video, in_use::RECORDING))
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    "Screen recording",
                    Role::Body,
                    Ink::Primary,
                )))
                .child(end_slot(Height::Row2.px(), stop))
                .key("recording"),
        );
    }
    if !any {
        // Not a list that is empty but a state, said in words (a lone faint shield read as
        // broken, a screenshot 2026-11-28).
        body = body.child(
            line(Height::Row)
                .child(super::sections::lead_glyph(s, Icon::Shield, Ink::Secondary))
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    "Camera, mic and screen not in use",
                    Role::Body,
                    Ink::Secondary,
                )))
                .key("none"),
        );
    }
    if !cx.privacy_recent.is_empty() {
        let rows: Vec<View> = cx
            .privacy_recent
            .iter()
            .map(|(device, name, at)| {
                let what = if *device == Icon::Video {
                    "Camera"
                } else {
                    "Microphone"
                };
                app(s, name, Some(format!("{what} \u{b7} {}", ago(*at))))
            })
            .collect();
        body = body.child(
            ui::stack(Space::None)
                .w_full()
                .child(k::rule(s))
                .children(ui::section(s, "Recently", None, rows))
                .key("recent"),
        );
    }
    (DeskPage::Privacy.name().to_string(), None, body)
}
