//! CPU, memory and temperature as a car's cluster reads (the direction 2026-11-28: a real
//! car's instruments, each its own kind, so one glance tells them apart): the CPU a
//! tachometer (a dial, the needle in the accent, a redline at its end), memory a fuel gauge (a
//! row of segments filling, lit in ink), the temperature a coolant gauge (a short stack of
//! segments, warming to kestrel's red near the top). Each figure sits in a slot sized for its
//! widest value ("100%", "100°"), in tabular figures, so the pill never changes width as
//! readings change. A new CPU reading swings the needle on a spring; the gauges' segments light
//! at once. Before: three identical dials, too wide and changing width (a report).

use super::kit::*;

/// The tachometer's size and track.
const DIAL: f32 = 18.0;
const TRACK_W: f32 = 1.8;
/// CPU's redline: from 80 %.
const RED: f32 = 0.8;
/// The fuel gauge: segments, each this wide and tall, this far apart.
const FUEL: usize = 6;
const FUEL_W: f32 = 3.0;
const FUEL_H: f32 = 12.0;
/// The coolant gauge: segments stacked, each this tall and wide.
const HEAT: usize = 4;
const HEAT_W: f32 = 9.0;
const HEAT_H: f32 = 2.5;
/// The temperature's range: 30 °C at rest, 100 °C full; from 85 °C its segments are red.
const TEMP_MIN: f32 = 30.0;
const TEMP_SPAN: f32 = 70.0;
const TEMP_RED: f32 = 85.0;
/// A figure's slot: wide enough for "100%" at the bar's small size.
const SLOT: f32 = 30.0;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    let sys = app.system;
    let slot = |words: String| {
        row()
            .w(SLOT)
            .child(figures(words, text::SMALL, s.ink, theme::SEMIBOLD))
    };
    let lit = |on: bool, hot: bool| {
        rgba(if hot && on {
            s.bad
        } else if on {
            s.ink
        } else {
            s.ink.scale_alpha(tok::TRACK * s.opacity)
        })
    };
    // CPU: the tachometer.
    let cpu = f32::from(sys.cpu) / 100.0;
    let mut tach = kestrel_ui::dial(
        cpu.clamp(0.0, 1.0),
        DIAL,
        TRACK_W,
        [0.0; 4],
        rgba(s.ink.scale_alpha(tok::TRACK * s.opacity)),
        kestrel_scene::Dial {
            sweep: 0.75,
            major: 1,
            minor: 1,
            tick: [0.0; 4],
            minor_tick: [0.0; 4],
            redline: Some(RED),
            redline_color: rgba(s.bad),
            needle: rgba(s.accent),
        },
    )
    .key("tach");
    if let Some(m) = spring(tok::SPRING_SNAP) {
        tach = tach.motion(m);
    }
    // Memory: the fuel gauge, its segments lit from the left.
    let mem = f32::from(sys.mem) / 100.0;
    let lit_fuel = (mem * FUEL as f32).ceil() as usize;
    let fuel = row()
        .key("fuel")
        .gap(tok::XXS)
        .center_cross()
        .children((0..FUEL).map(|i| {
            el().size(FUEL_W, FUEL_H)
                .radius(FUEL_W / 2.0)
                .fill(lit(i < lit_fuel, false))
        }));
    let mut r = row()
        .h(tok::BAR_ITEM)
        .padding(tok::M, tok::NONE)
        .gap(tok::XS)
        .center_cross()
        .child(tach)
        .child(slot(format!("{}%", sys.cpu)).key("cpu"))
        .child(el().w(tok::S))
        .child(fuel)
        .child(slot(format!("{}%", sys.mem)).key("mem"));
    // Temperature: the coolant gauge, its segments stacked from the bottom, red when hot.
    if let Some(t) = sys.temp {
        let heat = ((f32::from(t) - TEMP_MIN) / TEMP_SPAN).clamp(0.0, 1.0);
        let n = (heat * HEAT as f32).ceil() as usize;
        let hot = f32::from(t) >= TEMP_RED;
        let stack = kestrel_ui::col()
            .key("heat")
            .gap(tok::XXS)
            .children((0..HEAT).rev().map(|i| {
                el().size(HEAT_W, HEAT_H)
                    .radius(HEAT_H / 2.0)
                    .fill(lit(i < n, hot))
            }));
        r = r
            .child(el().w(tok::S))
            .child(stack)
            .child(slot(format!("{t}°")).key("temp"));
    }
    let active = open == Some(PanelKind::Monitor);
    vec![
        states(s, r.radius(tok::BAR_ITEM / 2.0), active)
            .on_press(toggle(PanelKind::Monitor, o.id))
            // Aimed at: the panel's first reading starts, so a click opens it at once.
            .on_hover(send(Message::Panel(crate::panels::Message::Monitor(
                crate::panels::monitor::Message::Prime,
            )))),
    ]
}
