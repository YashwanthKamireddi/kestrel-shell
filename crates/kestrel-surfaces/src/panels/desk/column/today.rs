//! The Desk's Today page (what the calendar and weather panels were, at parity:
//! docs/qa/B-panels.md): the day, the month (back and forth with its arrows, Page Up and
//! Down, the wheel; its title or Home goes back to this one), and the weather: now, feels
//! like, humidity, wind, the next sunrise or sunset, the next hours and the week. The island's
//! dashboard was the month and the weather's head again (DESIGN-v2 §11 B7): its names open
//! this page, and the day's high and low are the column's Today section's.

#![deny(clippy::disallowed_methods)]

use super::sections::{end_slot, line, reading, square};
use super::*;
use crate::panels::Message as Msg;
use crate::services::web::Weather;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::{View, send};
use crate::ui::{Kit, Shape, fmt};
use chrono::{Datelike, Duration, NaiveDate};

/// The month shown: months away from this one, and the touchpad's steps not yet worth one.
#[derive(Default)]
pub struct Month {
    offset: i32,
    scroll: f32,
}

#[derive(Clone, Debug)]
pub enum MonthMessage {
    Shift(i32),
    Today,
    /// The wheel or touchpad over the month, in lines (up: positive).
    Scroll(f32),
}

impl Month {
    pub fn update(&mut self, m: MonthMessage) {
        match m {
            MonthMessage::Shift(d) => self.offset += d,
            MonthMessage::Today => self.offset = 0,
            // As in GNOME's calendar: down is the next month. A wheel notch is a month; small
            // touchpad steps add up to one.
            MonthMessage::Scroll(lines) => {
                self.scroll += lines;
                while self.scroll >= 1.0 {
                    self.scroll -= 1.0;
                    self.offset -= 1;
                }
                while self.scroll <= -1.0 {
                    self.scroll += 1.0;
                    self.offset += 1;
                }
            }
        }
    }
}

fn first_of_month(today: NaiveDate, offset: i32) -> NaiveDate {
    let months = today.year() * 12 + today.month0() as i32 + offset;
    NaiveDate::from_ymd_opt(months.div_euclid(12), months.rem_euclid(12) as u32 + 1, 1)
        .unwrap_or(today)
}

fn cal(m: MonthMessage) -> Msg {
    crate::panels::Message::Calendar(m)
}

/// A touchpad's pixels worth a month (a wheel's notch is one).
const PIXELS_A_MONTH: f32 = 60.0;
/// A week's row: a day's name, its sky, its low, its range, its high.
const DAY_W: f32 = 48.0;
const TEMP_W: f32 = 40.0;
const RANGE_W: f32 = INNER
    - 2.0 * super::sections::SIDE
    - DAY_W
    - Height::Small.px()
    - 2.0 * TEMP_W
    - 4.0 * Space::Inset.px();

/// A quiet square button with one glyph (the month's arrows).
fn arrow(s: Scheme, i: Icon, d: i32, key: &str) -> View {
    k::kind(
        square(Height::Control)
            .shaped(Shape::Sized(Height::Control))
            .child(ui::icon(s, i, Role::Body, Ink::Secondary)),
        s,
        Kind::Ghost,
    )
    .key(key.to_string())
    .on_press(send(cal(MonthMessage::Shift(d))))
}

/// The month: its name (pressed, back to this one) and its arrows; the weekdays' names; six
/// weeks of days, today on the accent's disc (DESIGN.md principle 2: today's date), the weekend
/// dimmer, other months' days left blank; the wheel over it changes month.
fn month(st: &Month, model: &Model<'_>) -> View {
    let s = model.cx.scheme;
    let today = model.now.date_naive();
    let first = first_of_month(today, st.offset);
    let title = k::kind(
        ui::row(Space::None)
            .tall(Height::Small)
            .center_cross()
            .shaped(Shape::Sized(Height::Small))
            .child(ui::text(
                s,
                first.format("%B %Y").to_string(),
                Role::BodyStrong,
                Ink::Primary,
            )),
        s,
        Kind::Ghost,
    )
    .key("month-title")
    .on_press(send(cal(MonthMessage::Today)));
    let nav = ui::row(Space::None)
        .w_full()
        .tall(Height::Control)
        .center_cross()
        .child(title)
        .child(ui::row(Space::None).grow())
        .child(arrow(s, Icon::ChevronLeft, -1, "month-back"))
        .child(arrow(s, Icon::ChevronRight, 1, "month-next"));
    let sunday = model.cx.config.clock.week_starts_sunday;
    let names = if sunday {
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    } else {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    };
    let weekdays = ui::row(Space::None)
        .w_full()
        .tall(Height::Small)
        .children(names.map(|d| {
            ui::row(Space::None)
                .grow()
                .center()
                .child(ui::text(s, d, Role::Label, Ink::Secondary))
        }));
    let back = if sunday {
        first.weekday().num_days_from_sunday()
    } else {
        first.weekday().num_days_from_monday()
    };
    let start = first - Duration::days(i64::from(back));
    let weeks = ui::stack(Space::None)
        .w_full()
        .children((0..6).map(|w| {
            ui::row(Space::None).w_full().children((0..7).map(|d| {
                let date = start + Duration::days(w * 7 + d);
                let cell = ui::row(Space::None).grow().tall(Height::Control).center();
                // Other months' days are left blank: the month stands on its own.
                if date.month() != first.month() {
                    return cell;
                }
                let is_today = date == today;
                let weekend = date.weekday().number_from_monday() >= 6;
                let (role, ink) = if is_today {
                    (Role::BodyStrong, Ink::OnAccent)
                } else if weekend {
                    (Role::Body, Ink::Secondary)
                } else {
                    (Role::Body, Ink::Primary)
                };
                let disc = square(Height::Control).shaped(Shape::Pill).child(ui::text(
                    s,
                    date.day().to_string(),
                    role,
                    ink,
                ));
                cell.child(if is_today {
                    disc.fill(rgba(Mark::On.color(s)))
                } else {
                    disc
                })
            }))
        }))
        .on_scroll(move |o: &mut k::Outbox, w| {
            let lines = match w {
                kestrel_ui::Wheel::Lines(y) => y.signum(),
                kestrel_ui::Wheel::Pixels(y) => y / PIXELS_A_MONTH,
            };
            o.messages.push(cal(MonthMessage::Scroll(lines)));
        });
    ui::stack(Space::None)
        .w_full()
        .child(nav)
        .child(weekdays)
        .child(weeks)
}

/// The condition's glyph `size` across, in ink: the bar's own (`ui::weather_icon_for`), so
/// the bar and the Desk show one weather alike (the Desk drew Meteocons' illustrations, the bar
/// a glyph: two pictures of the same sky, and the illustrations' different sizes made the
/// hourly row uneven; the user's report 2026-12-16).
fn sky(s: crate::theme::Scheme, code: u32, day: bool, size: f32) -> View {
    k::icon(crate::ui::weather_icon_for(code, day), size, s.ink)
}

/// A "HH:MM" the weather gives (a sunrise), as the user's clock reads times.
fn clock(hm: &str, format: crate::ui::fmt::ClockFormat) -> String {
    chrono::NaiveTime::parse_from_str(hm, "%H:%M").map_or_else(
        |_| hm.to_string(),
        |t| fmt::time(&t, format).as_str().to_string(),
    )
}

/// The next sunrise or sunset: its name and time ("HH:MM").
fn sun_next(w: &Weather) -> (&'static str, String) {
    let now = chrono::Local::now().format("%H:%M").to_string();
    if !w.sunrise.is_empty() && now < w.sunrise {
        ("Sunrise", w.sunrise.clone())
    } else if !w.sunset.is_empty() && now < w.sunset {
        ("Sunset", w.sunset.clone())
    } else {
        ("Sunrise", w.sunrise.clone())
    }
}

/// The Calendar page (the time's and the date's home): the month, named by today's date, the
/// week beside it.
pub(in crate::panels::desk) fn calendar_page(model: &Model<'_>) -> (String, Option<View>, View) {
    let cx = &model.cx;
    let s = cx.scheme;
    let body = ui::stack(Space::None)
        .w_full()
        .inset(Space::Inset, Space::Related)
        .child(month(model.calendar, model))
        .key("month");
    let aside = ui::text(
        s,
        format!("Week {}", model.now.iso_week().week()),
        Role::Caption,
        Ink::Secondary,
    );
    (fmt::date_long(&model.now), Some(aside), body)
}

/// Why there is no weather: the Desk's Today and its Weather page say it in these words
/// (CONSISTENCY-2026-12-16 C4: they said it two ways).
pub(super) const NO_PLACE: &str = "No place set";

/// The Weather page (the weather's home): now, the details, the next hours, the week; before
/// the first forecast, why there is none (no place set: the row that sets one).
pub(in crate::panels::desk) fn weather_page(model: &Model<'_>) -> (String, Option<View>, View) {
    let cx = &model.cx;
    let s = cx.scheme;
    let body = match cx.weather {
        Some(w) => weather(model, w).key("weather"),
        None => crate::panels::desk::wifi::waiting(
            s,
            Icon::Cloud,
            if cx.config.weather_city.is_none() && cx.config.weather_latitude.is_none() {
                NO_PLACE
            } else {
                "The forecast has not come yet"
            },
        )
        .key("no-weather"),
    };
    ("Weather".to_string(), None, body)
}

/// The weather as readings and tables: the place and the sky, then feels like, humidity, wind
/// and the sun; the next hours; the week, each day's range on the week's scale.
fn weather(model: &Model<'_>, w: &Weather) -> View {
    let cx = &model.cx;
    let s = cx.scheme;
    let units = model.cx.config.weather_units;
    let format = model.cx.config.clock.format;
    let value = |f: crate::ui::Figure| ui::figures(s, &f, Role::Body, Ink::Primary);
    let place = line(Height::Row2)
        // In the column's mark slot, so the place starts at the lead with the page's name
        // (a 40 px picture put it 8 px right of every other row's words).
        .child(ui::Column::DESK.slot(Some(sky(s, w.code, w.is_day, crate::ui::Well::Medium.px()))))
        .child(
            ui::stack(Space::None)
                .grow()
                .child(ui::text_cut(s, w.place.clone(), Role::Body, Ink::Primary))
                .child(ui::text_cut(
                    s,
                    w.describe().to_string(),
                    Role::Caption,
                    Ink::Secondary,
                )),
        )
        .child(ui::figures(
            s,
            &fmt::temperature(w.temp, units),
            Role::TitleL,
            Ink::Primary,
        ));
    let wind = match units {
        crate::ui::fmt::Units::Celsius => fmt::amount(w.wind, 0, "km/h"),
        crate::ui::fmt::Units::Fahrenheit => fmt::amount(w.wind * 0.621_371, 0, "mph"),
    };
    let (sun, sun_at) = sun_next(w);
    let readings = ui::row(Space::Group)
        .w_full()
        .tall(Height::Row2)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .child(reading(
            s,
            "Feels like",
            value(fmt::temperature(w.feels, units)),
        ))
        .child(reading(s, "Humidity", value(fmt::percent(w.humidity))))
        .child(reading(s, "Wind", value(wind)))
        .child(reading(
            s,
            sun,
            ui::text(s, clock(&sun_at, format), Role::Body, Ink::Primary),
        ));
    let mut out = ui::stack(Space::None).w_full().child(place).child(readings);
    let hours = w.hours_ahead(model.now.timestamp());
    if hours.len() > 1 {
        let twelve = format == crate::ui::fmt::ClockFormat::H12;
        let cells = hours
            .iter()
            .take(8)
            .enumerate()
            .map(|(i, &(h, t, c, day))| {
                let when = if i == 0 {
                    "Now".to_string()
                } else if twelve {
                    format!(
                        "{}{}{}",
                        (h + 11) % 12 + 1,
                        fmt::NNBSP,
                        if h < 12 { "AM" } else { "PM" }
                    )
                } else {
                    format!("{h:02}")
                };
                ui::stack(Space::None)
                    .grow()
                    .center_cross()
                    .child(ui::text(s, when, Role::Caption, Ink::Secondary))
                    .child(sky(s, c, day, Role::TitleL.icon()))
                    .child(ui::figures(
                        s,
                        &fmt::temperature(t, units),
                        Role::Body,
                        Ink::Primary,
                    ))
            });
        out = out
            .child(
                crate::ui::Column::DESK
                    .heading(s, "Next hours", None)
                    .key("hours-head"),
            )
            .child(
                ui::row(Space::None)
                    .w_full()
                    .tall(Height::Header)
                    .inset(Space::Inset, Space::None)
                    .center_cross()
                    .children(cells)
                    .key("hours"),
            );
    }
    if w.days.len() > 1 {
        out = out
            .child(
                crate::ui::Column::DESK
                    .heading(s, "This week", None)
                    .key("days-head"),
            )
            .child(week(model, s, w).key("days"));
    }
    out
}

/// A day's range on the week's scale: from its low's colour to its high's, at its place.
#[expect(
    clippy::disallowed_methods,
    reason = "a range bar is its share of the week's scale, at its place on it"
)]
fn range(s: Scheme, from: f32, width: f32, low: f32, high: f32) -> View {
    let (c1, c2) = (
        crate::ui::temperature_tint(low),
        crate::ui::temperature_tint(high),
    );
    kestrel_ui::el()
        .w(RANGE_W)
        .h(tok::TRACK_H)
        .shaped(Shape::Pill)
        .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG)))
        .child(
            kestrel_ui::el()
                .w(width)
                .h(tok::TRACK_H)
                .at(from, 0.0)
                .shaped(Shape::Pill)
                .fill(rgba(c1))
                .gradient_across(rgba(c2)),
        )
}

/// `e` in a slot `w` wide at its start (a day's name), so the week's columns line up.
#[expect(
    clippy::disallowed_methods,
    reason = "a table's column: the week's days line up"
)]
fn start_slot(w: f32, e: View) -> View {
    ui::row(Space::None).w(w).center_cross().child(e)
}

/// The week: each day's name, its sky, its low, its range as a bar on the week's scale (its
/// low's colour to its high's), its high.
fn week(model: &Model<'_>, s: Scheme, w: &Weather) -> View {
    let units = model.cx.config.weather_units;
    let lo = w.days.iter().map(|d| d.3).fold(f32::INFINITY, f32::min);
    let hi = w.days.iter().map(|d| d.2).fold(f32::NEG_INFINITY, f32::max);
    let span = (hi - lo).max(1.0);
    ui::stack(Space::None)
        .w_full()
        .children(
            w.days
                .iter()
                .enumerate()
                .map(|(i, (date, code, max, min))| {
                    let name = if i == 0 {
                        "Today".to_string()
                    } else {
                        NaiveDate::parse_from_str(date, "%Y-%m-%d")
                            .map(|d| d.format("%a").to_string())
                            .unwrap_or_default()
                    };
                    let from = (min - lo) / span * RANGE_W;
                    let width = ((max - min) / span * RANGE_W).max(tok::TRACK_H);
                    line(Height::Control)
                        .key(format!("day-{date}"))
                        .child(start_slot(
                            DAY_W,
                            ui::text(s, name, Role::Body, Ink::Primary),
                        ))
                        .child(square(Height::Small).child(sky(s, *code, true, Height::Small.px())))
                        .child(end_slot(
                            TEMP_W,
                            ui::figures(
                                s,
                                &fmt::temperature(*min, units),
                                Role::Caption,
                                Ink::Secondary,
                            ),
                        ))
                        .child(range(s, from, width, *min, *max))
                        .child(end_slot(
                            TEMP_W,
                            ui::figures(
                                s,
                                &fmt::temperature(*max, units),
                                Role::Caption,
                                Ink::Primary,
                            ),
                        ))
                }),
        )
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The wheel: a notch is a month, down the next; touchpad steps add up to one.
    #[test]
    fn the_wheel_moves_a_month_at_a_notch() {
        let mut m = Month::default();
        m.update(MonthMessage::Scroll(-1.0));
        assert_eq!(m.offset, 1);
        m.update(MonthMessage::Scroll(0.4));
        m.update(MonthMessage::Scroll(0.4));
        assert_eq!(m.offset, 1);
        m.update(MonthMessage::Scroll(0.4));
        assert_eq!(m.offset, 0);
        m.update(MonthMessage::Shift(-14));
        m.update(MonthMessage::Today);
        assert_eq!(m.offset, 0);
        let d = NaiveDate::from_ymd_opt(2026, 1, 31).unwrap();
        assert_eq!(
            first_of_month(d, -1),
            NaiveDate::from_ymd_opt(2025, 12, 1).unwrap()
        );
    }
}
