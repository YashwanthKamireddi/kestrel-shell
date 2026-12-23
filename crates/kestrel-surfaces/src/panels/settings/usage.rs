//! Settings › Screen time: how long each app was in front today, by hour, and the week
//! (iOS's and Android's screen time, p3dro's usage app), from `crate::screentime`.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space, tok};
use crate::ui::core::{self as k, View, rgba};
use crate::ui::{Kit, Shape, fmt};

/// The day's chart: its tallest hour.
const HOURS_H: f32 = 72.0;
/// The week's chart: its tallest day, and a day's bar.
const WEEK_H: f32 = 64.0;
const DAY_W: f32 = 18.0;
/// The least a bar with any time is drawn, so a minute still shows.
const BAR_MIN: f32 = 2.0;

/// Seconds as a span ("3 h 12 min").
fn spent(secs: u32) -> crate::ui::Figure {
    fmt::span(std::time::Duration::from_secs(u64::from(secs)))
}

/// The page: Today (its total and its hours), Apps, This week, Breaks.
pub(super) fn usage_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{empty, group, value_row};
    let s = cx.scheme;
    let today = cx.screentime.today();
    let total = crate::screentime::total(&today);
    let mut out = Vec::new();
    // Nothing counted yet (a new day, or kept off): only a faint glyph, no zero total or empty
    // chart (DESIGN rules 3 and 4); the reminders still under it.
    if total == 0 && st.usage_week.iter().all(|(_, secs)| *secs == 0) {
        if !super::view::searching() {
            out.push(empty(s, Icon::Hourglass));
        }
        out.extend(breaks(st, cx));
        return out;
    }
    if !super::view::searching() {
        out.extend(group(
            s,
            Some("Today"),
            vec![Some(hours(cx, &today, total))],
        ));
        out.extend(group(s, Some("Apps"), apps(cx, &today)));
    }
    // The week: one bar a day, today last, and the day's average.
    if !st.usage_week.is_empty() {
        let mut days = st.usage_week.clone();
        days.push((chrono::Local::now().date_naive(), total));
        let average = days.iter().map(|d| d.1).sum::<u32>() / days.len().max(1) as u32;
        let mut rows = vec![value_row(
            s,
            "Daily average",
            spent(average).as_str().to_string(),
        )];
        if !super::view::searching() {
            rows.push(Some(week_chart(cx, &days)));
        }
        out.extend(group(s, Some("This week"), rows));
    }
    out.extend(breaks(st, cx));
    out
}

/// Today's total, then its 24 hours as bars (the busiest one full, the hour now in ink).
#[expect(
    clippy::disallowed_methods,
    reason = "a chart's bars are as tall as their share of HOURS_H"
)]
fn hours(
    cx: &Cx<'_>,
    today: &std::collections::BTreeMap<String, crate::screentime::Hours>,
    total: u32,
) -> View {
    let s = cx.scheme;
    let mut hours = [0u32; 24];
    for h in today.values() {
        for (i, v) in h.iter().enumerate() {
            hours[i] += v;
        }
    }
    let top = hours.iter().copied().max().unwrap_or(0).max(1);
    let now = chrono::Timelike::hour(&chrono::Local::now()) as usize;
    let bars = ui::row(Space::Tight)
        .w_full()
        .h(HOURS_H)
        .end_cross()
        .children(hours.iter().enumerate().map(|(i, v)| {
            let h = (HOURS_H * *v as f32 / top as f32).max(BAR_MIN);
            kestrel_ui::el()
                .key(format!("h{i}"))
                .grow()
                .h(h)
                .shaped(Shape::Sized(Height::Key))
                .fill(rgba(if *v == 0 {
                    s.ink.scale_alpha(tok::TONAL)
                } else if i == now {
                    s.ink
                } else {
                    s.ink_dim.scale_alpha(tok::CHART)
                }))
        }));
    // The day's quarters, as the user reads clocks.
    let ticks = ui::row(Space::None)
        .w_full()
        .children([0u32, 6, 12, 18].map(|h| {
            let t = chrono::NaiveTime::from_hms_opt(h, 0, 0).unwrap_or_default();
            kestrel_ui::el().grow().child(ui::figures(
                s,
                &fmt::time(&t, cx.config.clock.format),
                Role::Caption,
                Ink::Tertiary,
            ))
        }));
    ui::stack(Space::Related)
        .w_full()
        .inset(Space::Inset, Space::Inset)
        .child(ui::figures(s, &spent(total), Role::TitleL, Ink::Primary))
        .child(bars)
        .child(ticks)
}

/// Each app with a minute or more today, most used first: its icon, its name over its share of
/// the most used one, its time.
fn apps(
    cx: &Cx<'_>,
    today: &std::collections::BTreeMap<String, crate::screentime::Hours>,
) -> Vec<Option<View>> {
    use super::kit::{empty, line, share_bar};
    let s = cx.scheme;
    let mut apps: Vec<(String, u32)> = today
        .iter()
        .map(|(c, h)| (c.clone(), h.iter().sum::<u32>()))
        .filter(|(_, t)| *t >= 60)
        .collect();
    apps.sort_by_key(|a| std::cmp::Reverse(a.1));
    if apps.is_empty() {
        // Plainly empty: only a faint glyph (DESIGN rule 4).
        return vec![Some(empty(s, Icon::Hourglass))];
    }
    let most = apps.first().map_or(1, |a| a.1).max(1);
    apps.iter()
        .take(12)
        .map(|(class, secs)| {
            let name = crate::services::apps::name_for_class(class);
            Some(
                line(Height::Row2)
                    .key(class.clone())
                    .child(k::app_icon(s, class, super::APP_CHIP_ICON, Icon::AppWindow))
                    .child(
                        ui::stack(Space::Tight)
                            .grow()
                            .child(ui::text_cut(s, name, Role::Body, Ink::Primary))
                            .child(share_bar(s, *secs as f32 / most as f32, s.ink_dim)),
                    )
                    .child(ui::figures(s, &spent(*secs), Role::Body, Ink::Secondary)),
            )
        })
        .collect()
}

/// The week as bars, one a day, today last and in ink, each over its day's name.
#[expect(
    clippy::disallowed_methods,
    reason = "a chart's bars are DAY_W wide and as tall as their share of WEEK_H"
)]
fn week_chart(cx: &Cx<'_>, days: &[(chrono::NaiveDate, u32)]) -> View {
    let s = cx.scheme;
    let top = days.iter().map(|d| d.1).max().unwrap_or(0).max(1);
    ui::row(Space::Related)
        .w_full()
        .inset(Space::Inset, Space::Inset)
        .children(days.iter().enumerate().map(|(i, (day, secs))| {
            let last = i + 1 == days.len();
            ui::stack(Space::Tight)
                .key(day.to_string())
                .grow()
                .center_cross()
                .child(
                    kestrel_ui::el()
                        .h(WEEK_H)
                        .w_full()
                        .end()
                        .center_cross()
                        .child(
                            kestrel_ui::el()
                                .w(DAY_W)
                                .h((WEEK_H * *secs as f32 / top as f32).max(BAR_MIN))
                                .shaped(Shape::Sized(Height::Key))
                                .fill(rgba(if last {
                                    s.ink
                                } else {
                                    s.ink_dim.scale_alpha(tok::CHART)
                                })),
                        ),
                )
                .child(ui::text(
                    s,
                    day.format("%a").to_string(),
                    Role::Caption,
                    if last { Ink::Primary } else { Ink::Secondary },
                ))
        }))
}

/// Break reminders (`[screentime]`), from the schema.
fn breaks(st: &State, cx: &Cx<'_>) -> Option<View> {
    super::schema::section(st, cx, Some("Breaks"), super::BREAKS)
}

/// The six days before today, oldest first: their totals. Blocking: for a background thread.
pub(super) fn week() -> Vec<(chrono::NaiveDate, u32)> {
    let today = chrono::Local::now().date_naive();
    (1..=6)
        .rev()
        .filter_map(|d| today.checked_sub_days(chrono::Days::new(d)))
        .map(|day| (day, crate::screentime::total(&crate::screentime::read(day))))
        .collect()
}
