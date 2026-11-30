//! Calendar: today at a glance, then the month.

use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::Icon;
use chrono::{Datelike, Duration, NaiveDate};

#[derive(Default)]
pub struct State {
    /// Months away from the current one.
    offset: i32,
    /// Scrolling not yet worth a month (a touchpad sends small steps).
    scroll: f32,
}

#[derive(Clone, Debug)]
pub enum Message {
    Shift(i32),
    Today,
    /// The wheel or touchpad over the month, in lines (up: positive).
    Scroll(f32),
}

impl State {
    pub fn update(&mut self, m: Message) {
        match m {
            Message::Shift(d) => self.offset += d,
            Message::Today => self.offset = 0,
            // As in GNOME's calendar: down is the next month. A wheel notch is a month; small
            // touchpad steps add up to one.
            Message::Scroll(lines) => {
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

const CELL_H: f32 = 34.0;

/// `month` on kestrel's own core: the same title, arrows, weekdays and six weeks; scrolling
/// over the weeks changes the month.
pub fn month_core(st: &State, app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let s = app.scheme;
    let cal = |m: Message| App::Panel(super::Message::Calendar(m));
    let today = app.now.date_naive();
    let first = first_of_month(today, st.offset);
    let title = k::kind(
        row()
            .padding(tok::M, tok::XS)
            .radius(tok::R_CONTROL())
            .child(k::label_w(
                first.format("%B %Y").to_string(),
                text::BODY,
                s.ink,
                theme::SEMIBOLD,
            )),
        s,
        crate::ui::control::Kind::Ghost,
    )
    .on_press(send(cal(Message::Today)));
    let nav = row()
        .w_full()
        .gap(tok::XXS)
        .center_cross()
        .child(title)
        .child(el().grow())
        .child(k::icon_button(
            s,
            Icon::ChevronLeft,
            send(cal(Message::Shift(-1))),
        ))
        .child(k::icon_button(
            s,
            Icon::ChevronRight,
            send(cal(Message::Shift(1))),
        ));
    let sunday = app.config.clock.week_starts_sunday;
    let names = if sunday {
        ["Su", "Mo", "Tu", "We", "Th", "Fr", "Sa"]
    } else {
        ["Mo", "Tu", "We", "Th", "Fr", "Sa", "Su"]
    };
    let weekdays = row().w_full().children(names.map(|d| {
        el().grow()
            .center()
            .child(k::label(d, text::CAPTION, s.ink_faint))
    }));
    let back = if sunday {
        first.weekday().num_days_from_sunday()
    } else {
        first.weekday().num_days_from_monday()
    };
    let start = first - Duration::days(i64::from(back));
    let weeks = col()
        .w_full()
        .gap(tok::XXS)
        .children((0..6).map(|w| {
            row().w_full().children((0..7).map(|d| {
                let date = start + Duration::days(w * 7 + d);
                let cell = el().grow().h(CELL_H).center();
                // Other months' days are left blank: the month stands on its own.
                if date.month() != first.month() {
                    return cell;
                }
                let is_today = date == today;
                let weekend = date.weekday().number_from_monday() >= 6;
                let color = if is_today {
                    s.on_accent
                } else if weekend {
                    s.ink_dim
                } else {
                    s.ink
                };
                let weight = if is_today {
                    theme::SEMIBOLD
                } else {
                    crate::theme::MEDIUM
                };
                let disc = el()
                    .size(30.0, 30.0)
                    .center()
                    .radius(tok::FULL)
                    .fill(k::rgba(if is_today {
                        s.accent
                    } else {
                        crate::theme::Color::TRANSPARENT
                    }))
                    .child(k::label_w(
                        date.day().to_string(),
                        text::BODY,
                        color,
                        weight,
                    ));
                cell.child(disc)
            }))
        }))
        .on_scroll(move |o: &mut k::Outbox, w| {
            // As `month`: a notch is a month; touchpad pixels add up to one.
            let lines = match w {
                kestrel_ui::Wheel::Lines(y) => y.signum(),
                kestrel_ui::Wheel::Pixels(y) => y / 60.0,
            };
            o.messages.push(cal(Message::Scroll(lines)));
        });
    col()
        .w_full()
        .child(nav)
        .child(el().h(tok::M))
        .child(weekdays)
        .child(el().h(tok::S))
        .child(weeks)
}
