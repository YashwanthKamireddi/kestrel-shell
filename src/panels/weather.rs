//! Weather, opened from the weather circle: now on a sky that matches it, the details (feels
//! like, humidity, wind, sun), the next hours and the coming days. Only the weather.

use crate::services::web::Weather;
use crate::theme::Color;
use crate::theme::tok;
use crate::theme::{self, Scheme, text};
use crate::ui::{self, Icon};

pub const WIDTH: f32 = crate::theme::tok::PANEL_M;

/// Where every section's content starts and ends inside the panel: the sky card's text, the
/// headings, the hours and the days all line up on it (they sat at four different insets).
const INSET: f32 = tok::L;

/// `now` on kestrel's own core: on the panel's own glass, like the rest of it, with no card
/// or sky of its own (the owner's call 2026-11-25/26: a blue gradient, then a card, read as another
/// design inside the panel).
pub fn now_core(app: &crate::app::App, w: &Weather, s: Scheme) -> crate::ui::core::View {
    use crate::ui::core as k;
    use kestrel_ui::{col, row};
    let white = s.ink;
    let soft = s.ink_dim;
    let left = col()
        .grow()
        .child(k::label_w(
            ui::fit(&w.place, text::BODY, 220.0),
            text::BODY,
            white,
            theme::SEMIBOLD,
        ))
        .child(k::label_w(
            app.temp(w.temp),
            text::LARGE,
            white,
            theme::MEDIUM,
        ))
        .child(k::label(
            format!("H {}  L {}", app.temp(w.high), app.temp(w.low)),
            text::SMALL,
            soft,
        ));
    let right = col()
        .gap(tok::S)
        .end_cross()
        .child(weather_icon(w.code, w.is_day, tok::WEATHER_HERO, s))
        .child(k::label_w(w.describe(), text::BODY, white, theme::MEDIUM));
    row()
        .w_full()
        .padding(INSET, tok::XL)
        .center_cross()
        .child(left)
        .child(right)
}

/// The condition's illustrated icon at `size` (`ui::weather_picture`), its glyph if it cannot
/// be drawn.
fn weather_icon(code: u32, day: bool, size: f32, s: Scheme) -> crate::ui::core::View {
    match ui::weather_picture(code, day, size) {
        Some(p) => kestrel_ui::image(p).size(size, size).opacity(s.opacity),
        None => crate::ui::core::icon(
            ui::weather_icon_for(code, day),
            size,
            s.fade(ui::weather_tint_for(code, day)),
        ),
    }
}

/// The next sunrise or sunset.
fn sun_next(w: &Weather) -> (Icon, String, &'static str) {
    let now = chrono::Local::now().format("%H:%M").to_string();
    if !w.sunrise.is_empty() && now < w.sunrise {
        (Icon::Sunset, w.sunrise.clone(), "Sunrise")
    } else if !w.sunset.is_empty() && now < w.sunset {
        (Icon::Sunset, w.sunset.clone(), "Sunset")
    } else {
        (Icon::Sunset, w.sunrise.clone(), "Sunrise")
    }
}

/// The weather panel on kestrel's own core: the same sections as `view`, arriving in turn.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::ui::core::{self as k, section};
    use kestrel_ui::{col, el};
    let s = app.scheme;
    let Some(w) = &app.weather else {
        // No forecast yet: its icon only (`ui::empty`).
        return el()
            .w_full()
            .padding(tok::NONE, tok::XXL)
            .center()
            .child(k::icon(Icon::Cloud, tok::ICON_XL, s.ink_faint));
    };
    let mut parts = vec![
        ("now", now_core(app, w, s)),
        ("details", details_core(app, w, s)),
    ];
    if w.hours.len() > 1 {
        parts.push(("hours", hours_core(app, w, s)));
    }
    if w.days.len() > 1 {
        parts.push(("days", days_core(app, w, s)));
    }
    col()
        .w_full()
        .padding(tok::L, tok::L)
        .gap(tok::L)
        .children(parts.into_iter().map(|(key, e)| section(e, key)))
}

/// `details` on the core.
fn details_core(app: &crate::app::App, w: &Weather, s: Scheme) -> crate::ui::core::View {
    use crate::ui::core as k;
    use kestrel_ui::{col, row};
    let cell = |i: Icon, tint: Color, value: String, name: &'static str| {
        col()
            .grow()
            .gap(tok::XS)
            .center_cross()
            .child(k::icon(i, tok::ICON_M, s.fade(tint)))
            .child(k::label_w(value, text::BODY, s.ink, theme::SEMIBOLD))
            .child(k::label(name, text::CAPTION, s.ink_dim))
    };
    let rgb = Color::from_rgb8;
    let (sun_icon, sun_time, sun_name) = sun_next(w);
    row()
        .w_full()
        .padding(INSET - tok::M, tok::NONE)
        .child(cell(
            Icon::Thermometer,
            ui::temperature_tint(w.feels),
            app.temp(w.feels),
            "Feels like",
        ))
        .child(cell(
            Icon::Humidity,
            rgb(0x7C, 0xB8, 0xFF),
            format!("{:.0}%", w.humidity),
            "Humidity",
        ))
        .child(cell(
            Icon::Air,
            rgb(0xB8, 0xE0, 0xD2),
            match app.config.weather_units {
                crate::config::Units::Celsius => format!("{:.0} km/h", w.wind),
                crate::config::Units::Fahrenheit => format!("{:.0} mph", w.wind * 0.621_371),
            },
            "Wind",
        ))
        .child(cell(sun_icon, rgb(0xFF, 0xB0, 0x6B), sun_time, sun_name))
}

/// `heading` on the core.
fn heading_core(s: Scheme, title: &str) -> crate::ui::core::View {
    kestrel_ui::el()
        .padding(INSET, tok::NONE)
        .child(crate::ui::core::label_w(
            title.to_string(),
            text::SMALL,
            s.ink_dim,
            theme::SEMIBOLD,
        ))
}

/// `hours` on the core.
fn hours_core(app: &crate::app::App, w: &Weather, s: Scheme) -> crate::ui::core::View {
    use crate::ui::core as k;
    use kestrel_ui::{col, row};
    let cells = w
        .hours
        .iter()
        .take(8)
        .enumerate()
        .map(|(i, &(h, t, c, day))| {
            let when = if i == 0 {
                "Now".to_string()
            } else {
                match app.config.clock.format {
                    crate::config::ClockFormat::H24 => format!("{h:02}"),
                    crate::config::ClockFormat::H12 => {
                        format!("{} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" })
                    }
                }
            };
            col()
                .grow()
                .gap(tok::S)
                .center_cross()
                .child(k::label(
                    when,
                    text::CAPTION,
                    if i == 0 { s.ink } else { s.ink_dim },
                ))
                .child(weather_icon(c, day, tok::WEATHER_ICON, s))
                .child(k::label_w(app.temp(t), text::SMALL, s.ink, theme::MEDIUM))
        });
    col()
        .w_full()
        .gap(tok::M)
        .child(heading_core(s, "Next hours"))
        .child(
            row()
                .w_full()
                .padding(INSET - tok::M, tok::NONE)
                .children(cells),
        )
}

/// `days` on the core: each day's range a bar on the week's scale, coloured from its low to
/// its high.
fn days_core(app: &crate::app::App, w: &Weather, s: Scheme) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::{col, el, row};
    let lo = w.days.iter().map(|d| d.3).fold(f32::INFINITY, f32::min);
    let hi = w.days.iter().map(|d| d.2).fold(f32::NEG_INFINITY, f32::max);
    let span = (hi - lo).max(1.0);
    // The columns, which add up (with the gaps) to less than the row: name, icon, low, range,
    // high; a spacer takes what is left.
    const NAME: f32 = 56.0;
    const ICON: f32 = tok::WEATHER_ICON;
    const TEMP: f32 = 34.0;
    const TRACK: f32 = 140.0;
    const BAR: f32 = 5.0;
    let rows = w
        .days
        .iter()
        .enumerate()
        .map(|(i, (date, code, max, min))| {
            let name = if i == 0 {
                "Today".to_string()
            } else {
                chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d")
                    .map(|d| d.format("%a").to_string())
                    .unwrap_or_default()
            };
            let from = (min - lo) / span * TRACK;
            let width = ((max - min) / span * TRACK).max(6.0);
            let (c1, c2) = (ui::temperature_tint(*min), ui::temperature_tint(*max));
            let track = el()
                .w(TRACK)
                .h(BAR)
                .radius(tok::FULL)
                .fill(rgba(s.ink.scale_alpha(tok::FILL * s.opacity)))
                .child(
                    el().w(width)
                        .h(BAR)
                        .at(from, 0.0)
                        .radius(tok::FULL)
                        .fill(rgba(s.fade(c1)))
                        .gradient_across(rgba(s.fade(c2))),
                );
            row()
                .w_full()
                .padding(INSET, tok::S)
                .gap(tok::M)
                .center_cross()
                .child(
                    el().w(NAME)
                        .child(k::label_w(name, text::BODY, s.ink, theme::MEDIUM)),
                )
                .child(
                    el().w(ICON)
                        .center()
                        .child(weather_icon(*code, true, tok::WEATHER_ICON, s)),
                )
                .child(el().grow())
                .child(
                    row()
                        .w(TEMP)
                        .end()
                        .child(k::label(app.temp(*min), text::BODY, s.ink_dim)),
                )
                .child(track)
                .child(row().w(TEMP).end().child(k::label_w(
                    app.temp(*max),
                    text::BODY,
                    s.ink,
                    theme::MEDIUM,
                )))
        });
    col()
        .w_full()
        .gap(tok::XXS)
        .child(heading_core(s, "This week"))
        .children(rows)
}
