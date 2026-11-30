//! The control centre's sound page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// A mode's name as people say it (Bluetooth's long profile names made short).
pub fn mode_name(description: &str) -> String {
    // The codec, when the server names one ("..., codec AAC)"): a headset offers each mode
    // with several, which read as the same line three times without it.
    let codec = description
        .split_once("codec ")
        .map(|(_, c)| {
            let c = c.trim_end_matches(')').trim();
            // A sample rate after the name ("LC3-24kHz") is dropped; "SBC-XQ" stays whole.
            match c.rsplit_once('-') {
                Some((name, rate)) if rate.ends_with("Hz") => name.to_string(),
                _ => c.to_string(),
            }
        })
        .filter(|c| !c.is_empty());
    let base = if description.contains("A2DP") {
        "High quality"
    } else if description.contains("HSP") || description.contains("HFP") {
        "Calls"
    } else {
        return description.to_string();
    };
    match codec {
        Some(c) => format!("{base} · {c}"),
        None if base == "Calls" => "Calls (with microphone)".into(),
        None => base.into(),
    }
}

/// Drops the words every name starts with, when there are several names that share them.
/// A device's name without its sound card's ("Alder Lake PCH-P High Definition Audio
/// Controller Speaker" is "Speaker").
pub fn device_name(description: &str) -> &str {
    description
        .split_once("Audio Controller ")
        .map_or(description, |(_, rest)| rest)
}

/// A microphone's name as people say it: the laptop's own is "Built-in microphone".
pub fn mic_name(description: &str) -> &str {
    if description.contains("Digital Microphone") || description.ends_with("Microphone Array") {
        "Built-in microphone"
    } else {
        description
    }
}

pub fn short_names<'a>(names: impl Iterator<Item = &'a str>) -> Vec<String> {
    let all: Vec<Vec<&str>> = names.map(|n| n.split_whitespace().collect()).collect();
    // Only names that share their first word with another name are shortened.
    all.iter()
        .map(|w| {
            let peers: Vec<&Vec<&str>> = all
                .iter()
                .filter(|o| !std::ptr::eq(*o, w) && o.first() == w.first())
                .collect();
            if peers.is_empty() {
                return w.join(" ");
            }
            let mut common = 0;
            while common < w.len() && peers.iter().all(|o| o.get(common) == w.get(common)) {
                common += 1;
            }
            let rest = w[common..].join(" ");
            if rest.is_empty() { w.join(" ") } else { rest }
        })
        .collect()
}

// --- On kestrel's own core ---------------------------------------------------------------------

fn to_app(m: Message) -> crate::app::Message {
    crate::app::Message::Panel(crate::panels::Message::Control(m))
}

/// `meter` on the core: a 3 px level, live.
fn meter_core(s: Scheme, value: f32) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    kestrel_ui::row()
        .w_full()
        .h(3.0)
        .padding(tok::L, tok::NONE)
        .child(
            kestrel_ui::el()
                .w_frac(value.clamp(0.0, 1.0))
                .h(3.0)
                .radius(tok::FULL)
                .fill(rgba(s.accent.scale_alpha(0.85 * s.opacity))),
        )
}

/// A plain slider on the core (`ui::slider`): pill track and fill, `inner` over it.
fn slider_core(
    s: Scheme,
    v: f32,
    w: f32,
    h: f32,
    fill: crate::theme::Color,
    inner: crate::ui::core::View,
    change: impl Fn(f32) -> Message + 'static,
) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::el;
    let v = v.clamp(0.0, 1.0);
    // One change, shared by the pointer's and the keys' handlers.
    let change = std::rc::Rc::new(change);
    let keys = change.clone();
    el().size(w, h)
        .radius(h / 2.0)
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
        .child(
            el().size(h + (w - h) * v, h)
                .radius(h / 2.0)
                .fill(rgba(fill)),
        )
        .child(inner.layer())
        .on_drag(move |o: &mut k::Outbox, f| {
            // The fill's end under the pointer, exactly (as the levels' sliders).
            let at = ((f * w - h) / (w - h).max(1.0)).clamp(0.0, 1.0);
            o.messages.push(to_app(change(at)));
        })
        // The keys step it from where it is; the keyboard on it lightens the track.
        .focus_fill(rgba(s.ink.scale_alpha(2.0 * tok::TONAL * s.opacity)))
        .on_adjust(move |o: &mut k::Outbox, step| {
            o.messages.push(to_app(keys((v + step).clamp(0.0, 1.0))));
        })
}

/// The output's level (its slider and mute, and the `meter` if asked; not at all without
/// `level`) and the outputs to choose from: one view, the Sound page's and the volume pop-up's
/// card's (whose own top row is the level).
pub fn output_core(cx: &Cx<'_>, width: f32, level: bool, meter: bool) -> crate::ui::core::View {
    use crate::ui::core::{self as k};
    use kestrel_ui::{col, el};
    let s = cx.scheme;
    let check = |on: bool| {
        if on {
            k::icon(Icon::Check, tok::ICON, s.accent)
        } else {
            el()
        }
    };
    let mut out = col().w_full().gap(tok::S);
    let sink = cx.audio.sink();
    if let Some(d) = sink.filter(|_| level) {
        let top = cx.boost_top();
        out = out.child(main::level_core(
            s,
            level_icon(Some(d)),
            if d.muted { 0.0 } else { d.volume.min(top) },
            top,
            width,
            Message::SinkVolume,
            Message::SinkMute,
            Trail::Bare,
        ));
        if meter {
            out = out.child(meter_core(s, if d.muted { 0.0 } else { cx.meters.output }));
        }
    }
    let sinks: Vec<&audio::Device> = cx
        .audio
        .sinks
        .iter()
        .filter(|d| d.plugged || d.name == cx.audio.default_sink)
        .collect();
    let names = short_names(sinks.iter().map(|d| device_name(&d.description)));
    let mut list = col().w_full().gap(tok::XXS);
    for (d, name) in sinks.into_iter().zip(names) {
        let active = d.name == cx.audio.default_sink;
        let i = if d.bluetooth || d.headphones {
            Icon::Headphones
        } else {
            Icon::Speaker
        };
        list = list.child(
            k::list_row(
                s,
                k::icon(i, tok::ICON, if active { s.accent } else { s.ink }),
                ui::fit(
                    &name.replace(" (Stereo)", ""),
                    text::BODY,
                    (width - 90.0).max(60.0),
                ),
                None,
                check(active),
                active,
                Some(to_app(Message::Sink(d.name.clone()))),
            )
            .key(format!("sink-{}", d.name)),
        );
    }
    out.child(list)
}

/// The Sound page on kestrel's own core, `width` wide.
pub(super) fn sound_core(
    st: &State,
    cx: &Cx<'_>,
    width: f32,
) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let heading = |t: &str| {
        el().padding(tok::S, tok::XS).child(k::label_w(
            t.to_string(),
            text::SMALL,
            s.ink_dim,
            theme::SEMIBOLD,
        ))
    };
    let check = |on: bool| {
        if on {
            k::icon(Icon::Check, tok::ICON, s.accent)
        } else {
            el()
        }
    };
    let mut parts = vec![(
        "header".to_string(),
        k::subpage_header(s, "Sound", to_app(Message::Page(Page::Main)), el()),
    )];
    let mut out = col().w_full().gap(tok::S).child(heading("Output"));
    out = out.child(output_core(cx, width, true, true));
    let sink = cx.audio.sink();
    if let Some(card) = sink
        .filter(|d| d.bluetooth)
        .and_then(|d| d.card)
        .and_then(|c| cx.audio.cards.iter().find(|kc| kc.index == c))
        .filter(|kc| kc.profiles.len() > 1)
    {
        let mut modes = col().w_full().gap(tok::XXS).child(heading("Mode"));
        for (name, description) in &card.profiles {
            let active = *name == card.active;
            modes = modes.child(
                k::list_row(
                    s,
                    k::icon(
                        Icon::AudioLines,
                        tok::ICON,
                        if active { s.accent } else { s.ink },
                    ),
                    ui::fit(&mode_name(description), text::BODY, 250.0),
                    None,
                    check(active),
                    active,
                    Some(to_app(Message::CardMode(card.index, name.clone()))),
                )
                .key(format!("mode-{name}")),
            );
        }
        out = out.child(modes);
    }
    if let Some(d) = sink.filter(|d| d.channels == 2) {
        let v = (d.balance + 1.0) / 2.0;
        let even = d.balance.abs() < 0.03;
        let inner = row()
            .center_cross()
            .child(el().padding(tok::L, tok::NONE).child(k::label(
                "Left",
                text::CAPTION,
                s.ink_dim,
            )))
            .child(el().grow())
            .child(k::label(
                if even {
                    "Even".to_string()
                } else {
                    format!("{:+.0}", d.balance * 100.0)
                },
                text::CAPTION,
                s.ink_dim,
            ))
            .child(el().grow())
            .child(el().padding(tok::L, tok::NONE).child(k::label(
                "Right",
                text::CAPTION,
                s.ink_dim,
            )));
        out = out.child(
            col()
                .w_full()
                .gap(tok::S)
                .child(heading("Balance"))
                .child(slider_core(
                    s,
                    v,
                    width,
                    28.0,
                    s.accent.scale_alpha(0.35 * s.opacity),
                    inner,
                    |v| Message::Balance(((v * 2.0 - 1.0) * 20.0).round() / 20.0),
                )),
        );
    }
    parts.push(("output".into(), out));
    if let Some(d) = cx.audio.source() {
        let mut input = col()
            .w_full()
            .gap(tok::S)
            .child(heading("Input"))
            .child(main::level_core(
                s,
                if d.muted { Icon::MicOff } else { Icon::Mic },
                if d.muted { 0.0 } else { d.volume.min(1.0) },
                1.0,
                width,
                Message::SourceVolume,
                Message::SourceMute,
                Trail::Bare,
            ))
            .child(meter_core(s, if d.muted { 0.0 } else { cx.meters.input }));
        let sources: Vec<&audio::Device> = cx
            .audio
            .sources
            .iter()
            .filter(|d| d.plugged || d.name == cx.audio.default_source)
            .collect();
        if sources.len() > 1 {
            let names = short_names(
                sources
                    .iter()
                    .map(|d| mic_name(device_name(&d.description))),
            );
            let mut mics = col().w_full().gap(tok::XXS);
            for (d, name) in sources.into_iter().zip(names) {
                let active = d.name == cx.audio.default_source;
                mics = mics.child(
                    k::list_row(
                        s,
                        k::icon(Icon::Mic, tok::ICON, if active { s.accent } else { s.ink }),
                        ui::fit(&name, text::BODY, 250.0),
                        None,
                        check(active),
                        active,
                        Some(to_app(Message::Source(d.name.clone()))),
                    )
                    .key(format!("src-{}", d.name)),
                );
            }
            input = input.child(mics);
        }
        parts.push(("input".into(), input));
    }
    if !cx.audio.apps.is_empty() {
        let mut apps = col().w_full().gap(tok::L).child(heading("Apps"));
        for a in &cx.audio.apps {
            let level = cx
                .meters
                .apps
                .iter()
                .filter(|(i, _)| a.streams.contains(i))
                .map(|(_, v)| *v)
                .fold(0.0, f32::max);
            apps = apps.child(app_core(
                cx,
                a,
                level,
                st.sound_open.as_deref(),
                false,
                width,
            ));
        }
        parts.push(("apps".into(), apps));
    }
    if !cx.audio.recorders.is_empty() {
        let mut rec = col().w_full().gap(tok::L).child(heading("Recording"));
        for a in &cx.audio.recorders {
            rec = rec.child(app_core(cx, a, 0.0, st.sound_open.as_deref(), true, width));
        }
        parts.push(("recording".into(), rec));
    }
    parts
}

/// `app_row` on the core.
fn app_core(
    cx: &Cx<'_>,
    a: &audio::App,
    level: f32,
    open: Option<&str>,
    recording: bool,
    width: f32,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let ids = a.streams.clone();
    let lead = a
        .icon_path()
        .and_then(|p| ui::sharp_file(&p, super::AUDIO_APP_ICON))
        .map_or_else(
            || {
                k::icon(
                    if a.muted {
                        Icon::VolumeX
                    } else if recording {
                        Icon::Mic
                    } else {
                        Icon::Music
                    },
                    tok::ICON_M,
                    if a.muted { s.ink_faint } else { s.ink },
                )
            },
            |p| {
                kestrel_ui::image(p)
                    .size(super::AUDIO_APP_ICON, super::AUDIO_APP_ICON)
                    .opacity(if a.muted { 0.4 } else { 1.0 } * s.opacity)
            },
        );
    let mute = k::kind(
        el().size(32.0, 32.0).center().radius(tok::FULL).child(lead),
        s,
        Kind::Ghost,
    )
    .on_press(send(to_app(if recording {
        Message::RecMute(ids.clone())
    } else {
        Message::AppMute(ids.clone())
    })));
    let (devices, default) = if recording {
        (&cx.audio.sources, cx.audio.default_source.as_str())
    } else {
        (&cx.audio.sinks, cx.audio.default_sink.as_str())
    };
    let usable: Vec<&audio::Device> = devices
        .iter()
        .filter(|d| d.plugged || d.name == default)
        .collect();
    let on = if a.sink.is_empty() {
        default
    } else {
        a.sink.as_str()
    };
    let names: Vec<String> = short_names(usable.iter().map(|d| device_name(&d.description)))
        .into_iter()
        .map(|n| mic_name(&n).replace(" (Stereo)", ""))
        .collect();
    let key = format!("{}{}", if recording { "rec:" } else { "" }, a.name);
    let expanded = open == Some(key.as_str());
    let mut title = row()
        .w_full()
        .center_cross()
        .child(el().grow().child(k::label_w(
            ui::fit(&a.name, text::BODY, 170.0),
            text::BODY,
            if a.muted { s.ink_dim } else { s.ink },
            theme::MEDIUM,
        )));
    if usable.len() > 1 {
        let current = usable
            .iter()
            .zip(&names)
            .find(|(d, _)| d.name == on)
            .map_or(String::new(), |(_, n)| n.clone());
        title = title.child(
            k::pill(
                s,
                row()
                    .gap(tok::XS)
                    .center_cross()
                    .child(k::label(
                        ui::fit(&current, text::CAPTION, 120.0),
                        text::CAPTION,
                        s.ink_dim,
                    ))
                    .child(k::icon(
                        if expanded {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        },
                        tok::ICON_XS,
                        s.ink_dim,
                    )),
                Kind::Ghost,
            )
            .on_press(send(to_app(Message::AppPick(if expanded {
                None
            } else {
                Some(key.clone())
            })))),
        );
    }
    let most = if recording { 1.0 } else { cx.boost_top() };
    let value = if a.muted { 0.0 } else { a.volume.min(most) };
    // One scale whatever the value: the track is 100 %, a boost past it turns the fill red
    // (`modules::kit::level_bar`); nothing jumps at 100 %.
    let on_track = value.min(1.0);
    let body_w = width - 32.0 - tok::M;
    let boosted = value > 1.0 + 1e-4;
    let ids2 = ids.clone();
    let bar = slider_core(
        s,
        on_track,
        body_w,
        22.0,
        if boosted { s.bad } else { s.accent },
        row()
            .center_cross()
            .child(el().grow())
            .child(k::figures(
                format!("{:.0}%", value * 100.0),
                text::CAPTION,
                if on_track > 0.86 {
                    s.on_accent
                } else {
                    s.ink_dim
                },
                crate::theme::MEDIUM,
            ))
            .child(el().w(tok::L)),
        move |v| {
            if recording {
                Message::RecVolume(ids2.clone(), v)
            } else {
                Message::AppVolume(ids2.clone(), v)
            }
        },
    );
    let mut body = col().grow().gap(tok::XS).child(title).child(bar);
    if !recording {
        body = body.child(meter_core(s, if a.muted { 0.0 } else { level }));
    }
    if expanded {
        let mut list = col().w_full().gap(tok::XXS);
        for (d, name) in usable.iter().zip(&names) {
            let active = d.name == on;
            list = list.child(
                k::list_row(
                    s,
                    k::icon(
                        if recording { Icon::Mic } else { Icon::Speaker },
                        tok::ICON,
                        if active { s.accent } else { s.ink },
                    ),
                    ui::fit(name, text::BODY, 220.0),
                    None,
                    if active {
                        k::icon(Icon::Check, tok::ICON, s.accent)
                    } else {
                        el()
                    },
                    active,
                    Some(to_app(if recording {
                        Message::RecTo(ids.clone(), d.name.clone())
                    } else {
                        Message::AppTo(ids.clone(), d.name.clone())
                    })),
                )
                .key(format!("to-{}", d.name)),
            );
        }
        body = body.child(list);
    }
    row().key(key).w_full().gap(tok::M).child(mute).child(body)
}
