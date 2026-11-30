//! Settings › Screen time: how long each app was in front today, by hour, and the week
//! (iOS's and Android's screen time, p3dro's usage app), from `crate::screentime`.

use super::*;

/// The page on kestrel's own core.
pub(super) fn usage_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::group;
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let today = cx.screentime.today();
    let total = crate::screentime::total(&today);
    let mut out = Vec::new();
    // Nothing counted yet (a new day, or kept off): only a faint glyph, no zero total or empty
    // chart (DESIGN rules 3 and 4).
    if total == 0 && st.usage_week.iter().all(|(_, secs)| *secs == 0) {
        out.push(
            row()
                .w_full()
                .padding(tok::XXL, tok::XXL)
                .center()
                .child(k::icon(Icon::Hourglass, tok::ICON_HERO, s.ink_faint)),
        );
        return out;
    }
    // Today: the total, large.
    out.push(
        col()
            .w_full()
            .padding(tok::XS, tok::XS)
            .gap(tok::XXS)
            .child(k::label("Today", text::SMALL, s.ink_dim))
            .child(k::label_w(
                crate::screentime::spoken(total),
                text::HEADING,
                s.ink,
                theme::SEMIBOLD,
            )),
    );
    // By hour: 24 bars, the busiest one full.
    let mut hours = [0u32; 24];
    for h in today.values() {
        for (i, v) in h.iter().enumerate() {
            hours[i] += v;
        }
    }
    let top = hours.iter().copied().max().unwrap_or(0).max(1);
    let now = chrono::Timelike::hour(&chrono::Local::now()) as usize;
    const CHART: f32 = 72.0;
    let bars =
        row()
            .w_full()
            .h(CHART)
            .gap(tok::XXS)
            .end_cross()
            .children(hours.iter().enumerate().map(|(i, v)| {
                let h = (CHART * *v as f32 / top as f32).max(if *v > 0 { 2.0 } else { 0.0 });
                el().key(format!("h{i}"))
                    .grow()
                    .h(h.max(2.0))
                    .radius(tok::XXS)
                    .fill(rgba(if *v == 0 {
                        s.ink.scale_alpha(tok::TONAL * s.opacity)
                    } else if i == now {
                        s.accent
                    } else {
                        s.accent.scale_alpha(tok::CHART)
                    }))
            }));
    let ticks = row().w_full().children(
        ["0", "6", "12", "18"].map(|t| el().grow().child(k::label(t, text::CAPTION, s.ink_faint))),
    );
    out.push(
        col()
            .w_full()
            .padding(tok::L, tok::L)
            .gap(tok::S)
            .radius(tok::R_CARD())
            .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
            .child(bars)
            .child(ticks),
    );
    // Each app, most used first, with its share as a bar.
    let mut apps: Vec<(String, u32)> = today
        .iter()
        .map(|(c, h)| (c.clone(), h.iter().sum::<u32>()))
        .filter(|(_, t)| *t >= 60)
        .collect();
    apps.sort_by_key(|a| std::cmp::Reverse(a.1));
    let most = apps.first().map_or(1, |a| a.1).max(1);
    let rows: Vec<Option<crate::ui::core::View>> = apps
        .iter()
        .take(12)
        .map(|(class, secs)| {
            let name = crate::services::apps::name_for_class(class);
            Some(
                row()
                    .key(class.clone())
                    .w_full()
                    .padding(tok::L, tok::M)
                    .gap(tok::L)
                    .center_cross()
                    .child(k::app_icon(s, class, 24.0, Icon::AppWindow))
                    .child(
                        col()
                            .grow()
                            .gap(tok::XS)
                            .child(
                                row()
                                    .w_full()
                                    .child(el().grow().child(k::label_w(
                                        name,
                                        text::BODY,
                                        s.ink,
                                        theme::MEDIUM,
                                    )))
                                    .child(k::label(
                                        crate::screentime::spoken(*secs),
                                        text::SMALL,
                                        s.ink_dim,
                                    )),
                            )
                            .child(
                                el().w_frac(*secs as f32 / most as f32)
                                    .h(tok::XS)
                                    .radius(tok::FULL)
                                    .fill(rgba(s.accent.scale_alpha(tok::CHART))),
                            ),
                    ),
            )
        })
        .collect();
    if rows.is_empty() {
        out.push(
            row()
                .w_full()
                .padding(tok::L, tok::L)
                .center()
                // Plainly empty: only a faint glyph (DESIGN rule 4).
                .child(k::icon(Icon::Hourglass, tok::ICON_HERO, s.ink_faint)),
        );
    } else {
        out.extend(group(s, Some("Apps"), rows));
    }
    // The week: one bar a day, today last.
    if !st.usage_week.is_empty() {
        let mut days = st.usage_week.clone();
        days.push((chrono::Local::now().date_naive(), total));
        let top = days.iter().map(|d| d.1).max().unwrap_or(0).max(1);
        const WEEK: f32 = 64.0;
        let cols = days.iter().enumerate().map(|(i, (day, secs))| {
            let last = i + 1 == days.len();
            col()
                .key(day.to_string())
                .grow()
                .gap(tok::XS)
                .center_cross()
                .child(
                    el().h(WEEK).w_full().end().center_cross().child(
                        el().w(18.0)
                            .h((WEEK * *secs as f32 / top as f32).max(2.0))
                            .radius(tok::XXS)
                            .fill(rgba(if last {
                                s.accent
                            } else {
                                s.accent.scale_alpha(tok::CHART)
                            })),
                    ),
                )
                .child(k::label(
                    day.format("%a").to_string(),
                    text::CAPTION,
                    if last { s.ink } else { s.ink_dim },
                ))
        });
        let average = days.iter().map(|d| d.1).sum::<u32>() / days.len().max(1) as u32;
        out.push(
            col()
                .w_full()
                .padding(tok::L, tok::L)
                .gap(tok::M)
                .radius(tok::R_CARD())
                .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
                .child(k::label(
                    format!("This week · {} a day", crate::screentime::spoken(average)),
                    text::SMALL,
                    s.ink_dim,
                ))
                .child(row().w_full().gap(tok::S).children(cols)),
        );
    }
    out
}

/// The six days before today, oldest first: their totals (read off the UI thread).
pub(super) async fn week() -> Vec<(chrono::NaiveDate, u32)> {
    tokio::task::spawn_blocking(|| {
        let today = chrono::Local::now().date_naive();
        (1..=6)
            .rev()
            .filter_map(|d| today.checked_sub_days(chrono::Days::new(d)))
            .map(|day| (day, crate::screentime::total(&crate::screentime::read(day))))
            .collect()
    })
    .await
    .unwrap_or_default()
}
