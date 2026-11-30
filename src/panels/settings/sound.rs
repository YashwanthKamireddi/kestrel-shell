//! Settings › sound: its page.

use super::*;
use crate::app::Change;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

// --- On kestrel's own core ------------------------------------------------------------------

/// A level on the core (`level`): mute button, a 220 px slider, its percentage.
fn level_core(
    s: Scheme,
    value: f32,
    muted: bool,
    on_change: impl Fn(f32) -> Message + 'static,
    on_mute: Message,
    mute_icon: (Icon, Icon),
) -> crate::ui::core::View {
    use super::kit::{app, send};
    use crate::ui::core::{icon, kind};
    use kestrel_ui::{el, row};
    let v = if muted { 0.0 } else { value.clamp(0.0, 1.0) };
    row()
        .gap(tok::M)
        .center_cross()
        .child(
            kind(
                el().padding(tok::S, tok::S).radius(tok::FULL).child(icon(
                    if muted { mute_icon.1 } else { mute_icon.0 },
                    tok::ICON,
                    if muted { s.bad } else { s.ink_dim },
                )),
                s,
                crate::ui::control::Kind::Ghost,
            )
            .on_press(send(on_mute)),
        )
        .child(crate::ui::core::slider(
            v,
            220.0,
            22.0,
            (s.ink.scale_alpha(tok::FILL * s.opacity), s.accent),
            move |o, t| o.messages.push(app(on_change(t))),
        ))
        .child(el().w(44.0).end().child(crate::ui::core::figures(
            format!("{:.0}%", value * 100.0),
            text::SMALL,
            s.ink,
            crate::theme::MEDIUM,
        )))
}

/// A thin live level under the slider (`level_meter`).
fn meter_core(s: Scheme, value: f32) -> crate::ui::core::View {
    kestrel_ui::el()
        .w(220.0 + tok::M + 44.0)
        .pad(0.0, 0.0, tok::M + 44.0, 0.0)
        .child(super::kit::share_bar(
            value,
            4.0,
            s.accent,
            s.ink.scale_alpha(tok::FILL * s.opacity),
        ))
}

fn chooser_core(s: Scheme, now: String, key: &str, open: bool) -> crate::ui::core::View {
    super::kit::dropdown_text(
        s,
        now,
        open,
        Message::SoundPick((!open).then(|| key.to_string())),
    )
}

fn choice_core(s: Scheme, name: String, on: bool, m: Message) -> Option<crate::ui::core::View> {
    Some(
        super::kit::choice_text(
            s,
            name.clone(),
            on,
            Message::Batch(vec![m, Message::SoundPick(None)]),
        )
        .key(format!("choice-{name}")),
    )
}

/// The page on kestrel's own core.
#[allow(clippy::too_many_lines)]
pub(super) fn sound_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{app, button_ink, group, row_of, segments, switch};
    use crate::panels::control::{device_name, mic_name, mode_name, short_names};
    use crate::ui::core::{icon, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let au = &cx.audio;
    let pick = st.sound_pick.as_deref();
    let mut out = Vec::new();
    let sinks: Vec<&crate::services::audio::Device> = au
        .sinks
        .iter()
        .filter(|d| d.plugged || d.name == au.default_sink)
        .collect();
    let sink_names = short_names(sinks.iter().map(|d| device_name(&d.description)));
    let mut rows = Vec::new();
    if let Some(d) = au.sink() {
        let now = sinks
            .iter()
            .zip(&sink_names)
            .find(|(x, _)| x.name == d.name)
            .map_or_else(
                || device_name(&d.description).to_string(),
                |(_, n)| n.clone(),
            );
        let open = pick == Some("out");
        rows.push(row_of(
            s,
            "Output device",
            None,
            chooser_core(s, now, "out", open),
        ));
        if open {
            for (x, n) in sinks.iter().zip(&sink_names) {
                rows.push(choice_core(
                    s,
                    n.clone(),
                    x.name == d.name,
                    chg(Change::Sink(x.name.clone())),
                ));
            }
        }
        rows.push(row_of(
            s,
            "Volume",
            None,
            level_core(
                s,
                d.volume,
                d.muted,
                |v| chg(Change::SinkVolume(v)),
                chg(Change::SinkMute),
                (Icon::Volume2, Icon::VolumeX),
            ),
        ));
        rows.push(row_of(
            s,
            "Level",
            None,
            meter_core(s, if d.muted { 0.0 } else { cx.meters.output }),
        ));
        if let Some(card) = Some(d)
            .filter(|d| d.bluetooth)
            .and_then(|d| d.card)
            .and_then(|c| au.cards.iter().find(|k| k.index == c))
            .filter(|k| k.profiles.len() > 1)
        {
            let now = card
                .profiles
                .iter()
                .find(|(n, _)| *n == card.active)
                .map_or_else(String::new, |(_, desc)| mode_name(desc));
            let open = pick == Some("mode");
            rows.push(row_of(
                s,
                "Quality",
                None,
                chooser_core(s, now, "mode", open),
            ));
            if open {
                for (name, desc) in &card.profiles {
                    rows.push(choice_core(
                        s,
                        mode_name(desc),
                        *name == card.active,
                        chg(Change::CardMode(card.index, name.clone())),
                    ));
                }
            }
        }
        let cfg = cx.config.sound;
        let steps: Vec<(&str, bool, Message)> = [("2%", 2u32), ("5%", 5), ("10%", 10)]
            .into_iter()
            .map(|(l, v)| (l, cfg.step == v, Message::SoundStep(v)))
            .collect();
        rows.push(row_of(s, "Volume keys step", None, segments(s, &steps)));
        rows.push(row_of(
            s,
            "Allow above 100%",
            None,
            switch(
                s,
                cfg.max > 100,
                "boost",
                Message::SoundMax(if cfg.max > 100 { 100 } else { 150 }),
            ),
        ));
        if d.channels == 2 {
            let v = ((d.balance + 1.0) / 2.0).clamp(0.0, 1.0);
            let bar = crate::ui::core::slider(
                v,
                220.0,
                22.0,
                (
                    s.ink.scale_alpha(tok::FILL * s.opacity),
                    s.accent.scale_alpha(0.35 * s.opacity),
                ),
                |o, t| {
                    o.messages.push(app(chg(Change::Balance(
                        ((t * 2.0 - 1.0) * 20.0).round() / 20.0,
                    ))));
                },
            )
            .child(
                row()
                    .layer()
                    .padding(tok::M, tok::NONE)
                    .center_cross()
                    .child(label("L", text::CAPTION, s.ink_dim))
                    .child(el().grow())
                    .child(label("R", text::CAPTION, s.ink_dim)),
            );
            let even = d.balance.abs() < 0.03;
            rows.push(row_of(
                s,
                "Balance",
                None,
                row()
                    .gap(tok::M)
                    .center_cross()
                    .child(bar)
                    .child(el().w(44.0).end().child(label(
                        if even {
                            "Even".to_string()
                        } else {
                            format!("{:+.0}", d.balance * 100.0)
                        },
                        text::SMALL,
                        s.ink_dim,
                    ))),
            ));
        }
    }
    let busy = st.speaker_test;
    rows.push(row_of(
        s,
        "Test speakers, left then right",
        None,
        if busy {
            crate::ui::core::pill(
                s,
                label("Playing…", text::SMALL, s.ink),
                crate::ui::control::Kind::Tonal,
            )
        } else {
            button_ink(s, "Play", s.ink, Message::SpeakerTest)
        },
    ));
    out.extend(group(s, Some("Output"), rows));
    let mut rows = Vec::new();
    if let Some(d) = au.source() {
        let sources: Vec<&crate::services::audio::Device> = au
            .sources
            .iter()
            .filter(|d| d.plugged || d.name == au.default_source)
            .collect();
        let names = short_names(
            sources
                .iter()
                .map(|d| mic_name(device_name(&d.description))),
        );
        let now = sources
            .iter()
            .zip(&names)
            .find(|(x, _)| x.name == d.name)
            .map_or_else(
                || mic_name(device_name(&d.description)).to_string(),
                |(_, n)| n.clone(),
            );
        let open = pick == Some("in");
        rows.push(row_of(
            s,
            "Input device",
            None,
            chooser_core(s, now, "in", open),
        ));
        if open {
            for (x, n) in sources.iter().zip(&names) {
                rows.push(choice_core(
                    s,
                    n.clone(),
                    x.name == d.name,
                    chg(Change::Source(x.name.clone())),
                ));
            }
        }
        rows.push(row_of(
            s,
            "Volume",
            None,
            level_core(
                s,
                d.volume,
                d.muted,
                |v| chg(Change::SourceVolume(v)),
                chg(Change::SourceMute),
                (Icon::Mic, Icon::MicOff),
            ),
        ));
        rows.push(row_of(
            s,
            "Level",
            None,
            meter_core(s, if d.muted { 0.0 } else { cx.meters.input }),
        ));
        let step = st.mic_test;
        let words = match step {
            1 => "Recording… speak now",
            2 => "Playing back…",
            _ => "Record 3 s",
        };
        rows.push(row_of(
            s,
            "Test your microphone",
            None,
            if step == 0 {
                button_ink(s, words, s.ink, Message::MicTest)
            } else {
                crate::ui::core::pill(
                    s,
                    label(words, text::SMALL, if step == 1 { s.bad } else { s.ink }),
                    crate::ui::control::Kind::Tonal,
                )
            },
        ));
    }
    out.extend(group(s, Some("Input"), rows));
    let app_rows = |list: &[crate::services::audio::App], recording: bool| {
        let mut rows = Vec::new();
        for a in list {
            let ic = a
                .icon_path()
                .and_then(|p| crate::ui::sharp_file(&p, super::AUDIO_APP_ICON))
                .map_or_else(
                    || icon(Icon::AppWindow, tok::ICON_M, s.ink_dim),
                    |p| {
                        kestrel_ui::image(p)
                            .size(super::AUDIO_APP_ICON, super::AUDIO_APP_ICON)
                            .opacity(s.opacity)
                    },
                );
            let key = format!("{}{}", if recording { "rec:" } else { "app:" }, a.name);
            let open = pick == Some(key.as_str());
            let devices: Vec<&crate::services::audio::Device> = if recording {
                au.sources.iter().filter(|d| d.plugged).collect()
            } else {
                au.sinks.iter().filter(|d| d.plugged).collect()
            };
            let names = short_names(devices.iter().map(|d| {
                if recording {
                    mic_name(device_name(&d.description))
                } else {
                    device_name(&d.description)
                }
            }));
            let current = if a.sink.is_empty() {
                if recording {
                    au.default_source.clone()
                } else {
                    au.default_sink.clone()
                }
            } else {
                a.sink.clone()
            };
            let now = devices
                .iter()
                .zip(&names)
                .find(|(d, _)| d.name == current)
                .map_or_else(String::new, |(_, n)| n.clone());
            let ids = a.streams.clone();
            let ids2 = a.streams.clone();
            let lvl = if recording {
                level_core(
                    s,
                    a.volume,
                    a.muted,
                    move |v| chg(Change::RecVolume(ids.clone(), v)),
                    chg(Change::RecMute(ids2)),
                    (Icon::Mic, Icon::MicOff),
                )
            } else {
                level_core(
                    s,
                    a.volume,
                    a.muted,
                    move |v| chg(Change::AppVolume(ids.clone(), v)),
                    chg(Change::AppMute(ids2)),
                    (Icon::Volume2, Icon::VolumeX),
                )
            };
            rows.push(Some(
                col()
                    .key(key.clone())
                    .w_full()
                    .padding(tok::XL, tok::L)
                    .gap(tok::S)
                    .child(
                        row()
                            .w_full()
                            .gap(tok::L)
                            .center_cross()
                            .child(ic)
                            .child(el().grow().child(label(a.name.clone(), text::BODY, s.ink)))
                            .child(chooser_core(s, now, &key, open)),
                    )
                    .child(row().w_full().end().center_cross().child(lvl)),
            ));
            if open {
                for (d, n) in devices.iter().zip(&names) {
                    let ids = a.streams.clone();
                    rows.push(choice_core(
                        s,
                        n.clone(),
                        d.name == current,
                        if recording {
                            chg(Change::RecTo(ids, d.name.clone()))
                        } else {
                            chg(Change::AppTo(ids, d.name.clone()))
                        },
                    ));
                }
            }
        }
        rows
    };
    out.extend(group(s, Some("Apps"), app_rows(&au.apps, false)));
    out.extend(group(
        s,
        Some("Using the microphone"),
        app_rows(&au.recorders, true),
    ));
    let cfg = cx.config.sound;
    let loud: Vec<(&str, bool, Message)> = [("Quiet", 40i64), ("Normal", 70), ("Loud", 100)]
        .into_iter()
        .map(|(l, v)| {
            (
                l,
                i64::from(cfg.alerts) == v,
                Message::SoundOpt("alerts", v.into()),
            )
        })
        .collect();
    out.extend(group(
        s,
        Some("System sounds"),
        vec![
            row_of(
                s,
                "Alert volume",
                None,
                row()
                    .gap(tok::M)
                    .center_cross()
                    .child(segments(s, &loud))
                    .child(button_ink(s, "Play", s.ink, Message::AlertPlay)),
            ),
            row_of(
                s,
                "Click on volume change",
                None,
                switch(
                    s,
                    cfg.feedback,
                    "feedback",
                    Message::SoundOpt("feedback", (!cfg.feedback).into()),
                ),
            ),
            row_of(
                s,
                "Screenshot sound",
                None,
                switch(
                    s,
                    cfg.screenshot,
                    "shutter",
                    Message::SoundOpt("screenshot", (!cfg.screenshot).into()),
                ),
            ),
        ],
    ));
    out
}
