//! The Night light tile's page (DESIGN-SYSTEM §11: the tile and its page are its home): its
//! switch, its warmth (the one warmth slider: Settings › Displays keeps only the schedule, S12)
//! and the schedule as Settings sets it, its door there.

#![deny(clippy::disallowed_methods)]

use super::column::{end_slot, line, words};
use super::*;
use crate::theme::{Color, Height, Ink, Mark, Role, Space};
use crate::ui::core::{self as k, Lit, View, send};
use crate::ui::{Well, fmt};

/// The warmth's figure ("4500 K") and the room it keeps.
const VALUE_W: f32 = 56.0;
/// The warmth's track: the row less its sides, the mark, the figure and the gaps.
const LEVEL_W: f32 = column::INNER
    - 2.0 * Space::Inset.px()
    - Height::Control.px()
    - VALUE_W
    - 2.0 * Space::Inset.px();

/// The page: the switch at its head, the warmth from candle to daylight (dragged, stepped by
/// the keys, kept when let go), the schedule's row.
pub(super) fn night_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let head = wifi::switch(s, cx.night_light, "night", wrap(Message::NightLight));
    let kelvin = st.kelvin.unwrap_or(cx.config.night_light_temperature);
    let v = ((kelvin as f32 - WARMEST) / (COOLEST - WARMEST)).clamp(0.0, 1.0);
    // A picture of the colour it sets: the warm fill.
    let warm = |f| wrap(Message::Warmth(f));
    let level = k::slider(
        s,
        v,
        1.0,
        LEVEL_W,
        Color::WARM,
        warm,
        Some(wrap(Message::WarmthDone)),
    )
    .key("warmth");
    let warmth = line(Height::Row)
        .key("warmth-row")
        .child(ui::mark(
            s,
            Icon::Sunset,
            Well::Medium,
            Mark::on(cx.night_light),
        ))
        .child(level)
        .child(end_slot(
            VALUE_W,
            ui::figures(s, &fmt::kelvin(kelvin), Role::Body, Ink::Primary),
        ));
    // The schedule is a preference: Settings › Displays sets it; here, what it is and its door.
    let auto = cx.config.night_light_schedule;
    let said = match cx.weather.filter(|w| auto && !w.sunset.is_empty()) {
        Some(w) => {
            let at = |hm: &str| {
                chrono::NaiveTime::parse_from_str(hm, "%H:%M").map_or_else(
                    |_| hm.to_string(),
                    |t| fmt::time(&t, cx.config.clock.format).as_str().to_string(),
                )
            };
            format!("Sunset to sunrise, {} – {}", at(&w.sunset), at(&w.sunrise))
        }
        None if auto => "Sunset to sunrise".to_string(),
        None => "Off".to_string(),
    };
    let schedule = k::hairline(
        s,
        line(Height::Row2)
            .child(ui::mark(s, Icon::Alarm, Well::Medium, Mark::Off))
            .child(words(s, "Schedule", said, Ink::Secondary))
            .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary)),
        Lit::Rest,
    )
    .key("schedule")
    .on_press(send(wrap(Message::Open(crate::api::Command::Settings(
        Some(crate::panels::settings::Page::Displays),
    )))));
    let body = ui::stack(Space::None)
        .w_full()
        .child(warmth)
        .child(schedule);
    (DeskPage::NightLight.name().into(), Some(head), body)
}
