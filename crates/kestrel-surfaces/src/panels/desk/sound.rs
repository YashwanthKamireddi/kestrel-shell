//! The Desk's Sound page, the volume row's door (DESIGN-SYSTEM §10 #2): the outputs and the
//! microphones to choose from (the one list of each, which Settings › Sound embeds: S11), the
//! levels with their "62%" (decision D4), a Bluetooth output's modes (the calls mode naming the
//! apps that hold the microphone: L4), the balance (its one home), and the apps; and
//! EasyEffects' page.

use super::column::{
    LEVEL_W, VALUE_W, choice, end_slot, lead_slot, level_mark, level_row, line, square, words,
};
use super::*;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, Lit, View, send};
use crate::ui::{Kit, Shape, Well, fmt};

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

// --- The Desk's Sound page, on the kit --------------------------------------------------------

/// A sound output's glyph, one rule for the Sound page and Command's outputs: headphones for
/// Bluetooth and headphone outputs, else a speaker (Command drew a speaker for every one).
pub fn output_icon(d: &audio::Device) -> Icon {
    if d.bluetooth || d.headphones {
        Icon::Headphones
    } else {
        Icon::Speaker
    }
}

fn wrap(m: Message) -> crate::panels::Message {
    crate::panels::Message::Desk(m)
}

/// The ports another of their card's profiles brings, in direction `output`: chosen, the card
/// switches and what they bring becomes the default (`audio::Port`; a laptop's speakers while
/// a plug in its jack holds the headphones' profile).
fn other_ports(s: Scheme, cx: &Cx<'_>, output: bool) -> Vec<View> {
    cx.audio
        .ports
        .iter()
        .filter(|p| p.output == output)
        .map(|p| {
            let icon = if !output {
                Icon::Mic
            } else if p.headphones {
                Icon::Headphones
            } else {
                Icon::Speaker
            };
            choice(
                s,
                icon,
                p.description.clone(),
                None,
                false,
                Some(wrap(Message::Port(p.clone()))),
            )
            .key(format!("port-{}-{}", p.card, p.name))
        })
        .collect()
}

/// The outputs to choose from (each plugged one, the one in use, and those another profile of
/// their card brings): the one list of them, which Settings › Sound embeds (S11).
pub fn outputs(s: Scheme, cx: &Cx<'_>) -> Vec<View> {
    let sinks: Vec<&audio::Device> = cx
        .audio
        .sinks
        .iter()
        .filter(|d| d.plugged || d.name == cx.audio.default_sink)
        .collect();
    let names = short_names(sinks.iter().map(|d| device_name(&d.description)));
    sinks
        .into_iter()
        .zip(names)
        .map(|(d, name)| {
            let i = output_icon(d);
            choice(
                s,
                i,
                name.replace(" (Stereo)", ""),
                None,
                d.name == cx.audio.default_sink,
                Some(wrap(Message::Sink(d.name.clone()))),
            )
            .key(format!("sink-{}", d.name))
        })
        .chain(other_ports(s, cx, true))
        .collect()
}

/// The microphones to choose from: the one list of them, which Settings › Sound embeds (S11).
pub fn inputs(s: Scheme, cx: &Cx<'_>) -> Vec<View> {
    let sources: Vec<&audio::Device> = cx
        .audio
        .sources
        .iter()
        .filter(|d| d.plugged || d.name == cx.audio.default_source)
        .collect();
    let names = short_names(
        sources
            .iter()
            .map(|d| mic_name(device_name(&d.description))),
    );
    sources
        .into_iter()
        .zip(names)
        .map(|(d, name)| {
            choice(
                s,
                Icon::Mic,
                name,
                None,
                d.name == cx.audio.default_source,
                Some(wrap(Message::Source(d.name.clone()))),
            )
            .key(format!("src-{}", d.name))
        })
        .chain(other_ports(s, cx, false))
        .collect()
}

/// A Bluetooth output's modes (its quality), when it has more than one; while it is in its
/// calls mode, the mode says which apps hold the microphone (what keeps it there: L4).
pub fn modes(s: Scheme, cx: &Cx<'_>) -> Vec<View> {
    let Some(card) = cx
        .audio
        .sink()
        .filter(|d| d.bluetooth)
        .and_then(|d| d.card)
        .and_then(|c| cx.audio.cards.iter().find(|kc| kc.index == c))
        .filter(|kc| kc.profiles.len() > 1)
    else {
        return Vec::new();
    };
    let holding: Vec<&str> = cx.audio.recorders.iter().map(|a| a.name.as_str()).collect();
    card.profiles
        .iter()
        .map(|(name, description)| {
            let on = *name == card.active;
            let calls = description.contains("HSP") || description.contains("HFP");
            let note = (on && calls && !holding.is_empty())
                .then(|| format!("Microphone used by {}", holding.join(", ")));
            choice(
                s,
                Icon::AudioLines,
                mode_name(description),
                note,
                on,
                Some(wrap(Message::CardMode(card.index, name.clone()))),
            )
            .key(format!("mode-{name}"))
        })
        .collect()
}

/// What is heard now, a thin live level under its level's track (`value` 0 to 1).
fn meter(s: Scheme, value: f32) -> View {
    line(Height::Small).child(lead_slot()).child(k::level_line(
        s,
        value.clamp(0.0, 1.0),
        LEVEL_W,
        Ink::Secondary.color(s),
        false,
    ))
}

/// The balance, left to right (its one home: DESIGN-SYSTEM §10 #2), "Even" in the middle.
fn balance(s: Scheme, d: &audio::Device) -> View {
    let v = (d.balance + 1.0) / 2.0;
    let even = d.balance.abs() < 0.03;
    let shown = if even {
        ui::text(s, "Even", Role::Body, Ink::Primary)
    } else {
        ui::figures(
            s,
            &fmt::signed(d.balance * 100.0, 0),
            Role::Body,
            Ink::Primary,
        )
    };
    let balance = |f: f32| wrap(Message::Balance(((f * 2.0 - 1.0) * 20.0).round() / 20.0));
    let track = k::slider(s, v, 1.0, LEVEL_W, Ink::Tertiary.color(s), balance, None).key("balance");
    line(Height::Row)
        .child(lead_slot())
        .child(track)
        .child(end_slot(VALUE_W, shown))
}

/// The Sound page: the outputs, the volume and what is heard, a Bluetooth output's modes, the
/// balance; the microphones, their level and what they hear; the apps playing, and those using
/// the microphone. Every level with its "62%", as on the Desk (decision D4).
pub(super) fn sound_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let mut body = ui::stack(Space::None).w_full();
    // No output at all (PipeWire not answering, nothing plugged): its faint glyph under the
    // heading, as every empty list (a heading over nothing read as broken: shot sweep
    // 2026-12-17).
    let outs = outputs(s, cx);
    let none = outs.is_empty().then(|| crate::ui::empty(s, Icon::Speaker));
    body = body
        .child(crate::ui::Column::DESK.heading(s, "Output", None))
        .children(outs)
        .children(none);
    if let Some(d) = cx.audio.sink() {
        let top = cx.boost_top();
        body = body
            .child(level_row(
                s,
                "volume",
                level_mark(s, level_icon(Some(d)), Some(wrap(Message::SinkMute))),
                if d.muted { 0.0 } else { d.volume.min(top) },
                top,
                Message::SinkVolume,
                None,
                None,
            ))
            .child(meter(s, if d.muted { 0.0 } else { cx.meters.output }).key("heard"));
        let modes = modes(s, cx);
        if !modes.is_empty() {
            body = body
                .child(crate::ui::Column::DESK.heading(s, "Quality", None))
                .children(modes);
        }
        if d.channels == 2 {
            body = body
                .child(crate::ui::Column::DESK.heading(s, "Balance", None))
                .child(balance(s, d));
        }
    }
    if let Some(d) = cx.audio.source() {
        body = body
            .child(crate::ui::Column::DESK.heading(s, "Input", None))
            .children(inputs(s, cx))
            .child(level_row(
                s,
                "microphone",
                level_mark(
                    s,
                    if d.muted { Icon::MicOff } else { Icon::Mic },
                    Some(wrap(Message::SourceMute)),
                ),
                if d.muted { 0.0 } else { d.volume.min(1.0) },
                1.0,
                Message::SourceVolume,
                None,
                None,
            ))
            .child(meter(s, if d.muted { 0.0 } else { cx.meters.input }).key("hears"));
    }
    if !cx.audio.apps.is_empty() {
        body = body.child(crate::ui::Column::DESK.heading(s, "Apps", None));
        for a in &cx.audio.apps {
            let level = cx
                .meters
                .apps
                .iter()
                .filter(|(i, _)| a.streams.contains(i))
                .map(|(_, v)| *v)
                .fold(0.0, f32::max);
            body = body.children(app_rows(cx, a, level, st.sound_open.as_deref(), false));
        }
    }
    if !cx.audio.recorders.is_empty() {
        body = body.child(crate::ui::Column::DESK.heading(s, "Using the microphone", None));
        for a in &cx.audio.recorders {
            body = body.children(app_rows(cx, a, 0.0, st.sound_open.as_deref(), true));
        }
    }
    (DeskPage::Sound.name().into(), None, body)
}

/// An app's picture, a body icon's size (its glyph when it has none), faint while muted.
fn app_icon(s: Scheme, a: &audio::App, recording: bool) -> View {
    let px = super::AUDIO_APP_ICON;
    // Without a picture, the kit's one look for an app with no icon (`app_picture`), its glyph
    // saying what it does: muted, recording, playing.
    let glyph = if a.muted {
        Icon::VolumeX
    } else if recording {
        Icon::Mic
    } else {
        Icon::Music
    };
    k::app_picture(
        s,
        a.icon_path().and_then(|p| ui::sharp_file(&p, px)),
        px,
        glyph,
    )
    .opacity(if a.muted { 0.4 } else { 1.0 })
}

/// An app playing (or, `recording`, using the microphone): its picture (pressed, it mutes), its
/// name and the device it goes to (pressed, the devices to choose from under it), its own level
/// with its "62%" (red past 100 %), what it plays now; the devices under it while open.
fn app_rows(
    cx: &Cx<'_>,
    a: &audio::App,
    heard: f32,
    open: Option<&str>,
    recording: bool,
) -> Vec<View> {
    let s = cx.scheme;
    let ids = a.streams.clone();
    let mute = k::kind(
        square(Height::Control)
            .shaped(Shape::Sized(Height::Control))
            .child(app_icon(s, a, recording)),
        s,
        Kind::Ghost,
    )
    .key("mute")
    .on_press(send(wrap(if recording {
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
    let current = usable
        .iter()
        .zip(&names)
        .find(|(d, _)| d.name == on)
        .map_or(String::new(), |(_, n)| n.clone());
    let pick = (usable.len() > 1).then(|| {
        k::kind(
            ui::row(Space::Tight)
                .tall(Height::Small)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Small))
                .child(ui::text_cut(
                    s,
                    current.clone(),
                    Role::Caption,
                    Ink::Secondary,
                ))
                .child(ui::icon(
                    s,
                    if expanded {
                        Icon::ChevronUp
                    } else {
                        Icon::ChevronDown
                    },
                    Role::Caption,
                    Ink::Tertiary,
                )),
            s,
            Kind::Ghost,
        )
        .key("pick")
        .on_press(send(wrap(Message::AppPick(
            (!expanded).then(|| key.clone()),
        ))))
    });
    let most = if recording { 1.0 } else { cx.boost_top() };
    let value = if a.muted { 0.0 } else { a.volume.min(most) };
    let ids2 = ids.clone();
    let fill = if value > 1.0 {
        Mark::Bad.color(s)
    } else {
        Mark::On.color(s)
    };
    let set = move |x| {
        wrap(if recording {
            Message::RecVolume(ids2.clone(), x)
        } else {
            Message::AppVolume(ids2.clone(), x)
        })
    };
    let level = k::slider(s, value, most, LEVEL_W, fill, set, None).key("level");
    let mut out = vec![
        line(Height::Row)
            .key(format!("{key}-name"))
            .child(mute)
            .child(ui::row(Space::None).grow().child(ui::text_cut(
                s,
                a.name.clone(),
                Role::Body,
                Ink::Primary,
            )))
            .children(pick),
        line(Height::Small)
            .key(format!("{key}-level"))
            .child(lead_slot())
            .child(level)
            .child(end_slot(
                VALUE_W,
                ui::figures(s, &fmt::level(value), Role::Caption, Ink::Secondary),
            )),
    ];
    if !recording {
        out.push(meter(s, if a.muted { 0.0 } else { heard }).key(format!("{key}-heard")));
    }
    if expanded {
        for (d, name) in usable.iter().zip(&names) {
            out.push(
                choice(
                    s,
                    if recording { Icon::Mic } else { Icon::Speaker },
                    name.clone(),
                    None,
                    d.name == on,
                    Some(wrap(if recording {
                        Message::RecTo(ids.clone(), d.name.clone())
                    } else {
                        Message::AppTo(ids.clone(), d.name.clone())
                    })),
                )
                .key(format!("{key}-to-{}", d.name)),
            );
        }
    }
    out
}

/// EasyEffects' page: on or off at its head (started and quit here: never at login, the user's
/// choice), its effects on or bypassed, the microphone's preset and the sound's, each a press to
/// load; its own window for the rest.
pub(super) fn effects_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    use crate::services::easyeffects::Side;
    let s = cx.scheme;
    let running = cx.effects.is_some() || crate::services::easyeffects::starting();
    let head = super::wifi::switch(s, running, "effects", wrap(Message::Effects));
    let name = "EasyEffects".to_string();
    let mut body = ui::stack(Space::None).w_full();
    let Some(e) = cx.effects else {
        // Off (or starting): its presets load when it runs. Said, not a blank page.
        let (state, sub) = if running {
            ("Starting…", "Loading its last presets")
        } else {
            ("Off", "Sound and the microphone go through unchanged")
        };
        return (
            name,
            Some(head),
            body.child(
                line(Height::Row2)
                    .key("summary")
                    .child(ui::mark(s, Icon::AudioLines, Well::Medium, Mark::on(false)))
                    .child(words(s, state, sub, Ink::Secondary)),
            ),
        );
    };
    body = body.child(
        line(Height::Row2)
            .key("bypass")
            .child(super::column::lead_glyph(
                s,
                Icon::AudioLines,
                Ink::Secondary,
            ))
            .child(words(
                s,
                "Effects",
                if e.bypassed { "Bypassed" } else { "On" },
                Ink::Secondary,
            ))
            .child(super::wifi::switch(
                s,
                !e.bypassed,
                "effects-on",
                wrap(Message::EffectsOn(e.bypassed)),
            )),
    );
    let (inputs, outputs) = &st.presets;
    for (title, side, names, loaded, icon) in [
        ("Microphone", Side::Input, inputs, &e.input, Icon::Mic),
        ("Sound", Side::Output, outputs, &e.output, Icon::Speaker),
    ] {
        if names.is_empty() {
            continue;
        }
        body = body.child(crate::ui::Column::DESK.heading(s, title, None));
        for n in names {
            body = body.child(
                choice(
                    s,
                    icon,
                    n.clone(),
                    None,
                    n == loaded,
                    Some(wrap(Message::EffectsPreset(side, n.clone()))),
                )
                .key(format!("{title}-{n}")),
            );
        }
    }
    body = body.child(
        k::hairline(
            s,
            line(Height::Row)
                .child(super::column::lead_glyph(
                    s,
                    Icon::AppWindow,
                    Ink::Secondary,
                ))
                .child(ui::row(Space::None).grow().child(ui::text(
                    s,
                    "Open EasyEffects",
                    Role::Body,
                    Ink::Primary,
                )))
                .child(ui::icon(s, Icon::ArrowOutward, Role::Body, Ink::Tertiary)),
            Lit::Rest,
        )
        .key("window")
        .on_press(send(wrap(Message::EffectsWindow))),
    );
    (name, Some(head), body)
}
