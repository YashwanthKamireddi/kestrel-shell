//! What is using the camera, microphone and screen: a small menu under the privacy indicator
//! (as GNOME and macOS show it). Each in-use device with the apps using it, by their icon and
//! name; the screen with its recording's stop. Opened by a click on any indicator.

use crate::theme::{self, text, tok};
use crate::ui::Icon;

pub const WIDTH: f32 = crate::theme::tok::PANEL_S;

/// "now", "2 min ago".
pub fn ago(t: std::time::Instant) -> String {
    match t.elapsed().as_secs() / 60 {
        0 => "Just now".into(),
        m => format!("{m} min ago"),
    }
}

/// The privacy menu on kestrel's own core: the same groups and recent use, arriving in turn.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba, section};
    use kestrel_ui::{col, el, row};
    let (_, cx) = super::cx::of(app);
    let s = cx.scheme;
    let app_row = |name: &str| {
        row()
            .w_full()
            .h(tok::H_ROW)
            .padding(tok::M, tok::NONE)
            .gap(tok::L)
            .center_cross()
            .child(el().size(24.0, 24.0).center().child(k::app_icon(
                s,
                name,
                20.0,
                Icon::AppWindow,
            )))
            .child(k::label_w(
                name.to_string(),
                text::BODY,
                s.ink,
                theme::MEDIUM,
            ))
    };
    let group = |i: Icon, what: &str, apps: &[String]| {
        col()
            .w_full()
            .gap(tok::XXS)
            .child(
                row()
                    .padding(tok::M, tok::NONE)
                    .gap(tok::M)
                    .center_cross()
                    .child(
                        el().size(20.0, 20.0)
                            .center()
                            .radius(tok::FULL)
                            .fill(rgba(s.accent))
                            .child(k::icon(i, tok::ICON_S, s.on_accent)),
                    )
                    .child(k::label_w(
                        what.to_string(),
                        text::SMALL,
                        s.ink_dim,
                        theme::SEMIBOLD,
                    )),
            )
            .children(apps.iter().map(|a| app_row(a)))
    };
    let mut parts = Vec::new();
    if !cx.camera_apps.is_empty() {
        parts.push(("camera", group(Icon::Video, "Camera", cx.camera_apps)));
    }
    if !cx.audio.recording.is_empty() {
        parts.push(("mic", group(Icon::Mic, "Microphone", &cx.audio.recording)));
    }
    if !cx.screen_apps.is_empty() {
        parts.push((
            "screen",
            group(Icon::ScreenShare, "Screen shared", cx.screen_apps),
        ));
    }
    if cx.hypr.recording.is_some() {
        parts.push((
            "recording",
            group(Icon::ScreenShare, "Screen recording", &[]),
        ));
    }
    if parts.is_empty() {
        parts.push((
            "none",
            // Not a list that is empty but a state, said in words as the panel's answer (a lone
            // faint shield in a wide panel read as broken, a screenshot 2026-11-28).
            row()
                .w_full()
                .padding(tok::L, tok::L)
                .gap(tok::L)
                .center_cross()
                .child(k::icon(Icon::Shield, tok::ICON_M, s.good))
                .child(k::label(
                    "Camera, mic and screen not in use",
                    text::BODY,
                    s.ink_dim,
                )),
        ));
    }
    if !cx.privacy_recent.is_empty() {
        let recent = col()
            .w_full()
            .padding(tok::M, tok::NONE)
            .gap(tok::XXS)
            .child(k::label_w(
                "Recently",
                text::SMALL,
                s.ink_dim,
                theme::SEMIBOLD,
            ))
            .children(cx.privacy_recent.iter().map(|(device, name, at)| {
                let what = if *device == Icon::Video {
                    "Camera"
                } else {
                    "Microphone"
                };
                row()
                    .w_full()
                    .gap(tok::L)
                    .center_cross()
                    .child(el().size(24.0, 24.0).center().child(k::app_icon(
                        s,
                        name,
                        20.0,
                        Icon::AppWindow,
                    )))
                    .child(
                        col()
                            .grow()
                            .child(k::label_w(name.clone(), text::BODY, s.ink, theme::MEDIUM))
                            .child(k::label(
                                format!("{what} · {}", ago(*at)),
                                text::CAPTION,
                                s.ink_dim,
                            )),
                    )
            }));
        parts.push(("recent", recent));
    }
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .children(parts.into_iter().map(|(key, e)| section(e, key)))
}
