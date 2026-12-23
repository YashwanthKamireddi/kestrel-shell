//! Settings › Displays: each display in a group named for it (on or off, resolution, refresh
//! rate, scale, rotation, mirroring, where the second one sits), the question that keeps a
//! change or puts it back by itself, and night light's schedule. Its switch and its warmth
//! are its Desk tile's and page's (DESIGN-SYSTEM §11; S12). A layout kept here is kept for
//! this set of screens and comes back by itself whenever they are plugged in again
//! (`services::displays::follow`, P17); Present is the Desk's tile and Command's switch.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::panels::action::Change;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::core::View;
use crate::ui::{Kit, Shape, fmt};

/// A display's size on the desktop (after scale and rotation).
pub(super) fn logical(d: &crate::services::displays::Display) -> (i32, i32) {
    let (w, h) = (
        (d.width as f32 / d.scale).round() as i32,
        (d.height as f32 / d.scale).round() as i32,
    );
    if d.transform % 2 == 1 { (h, w) } else { (w, h) }
}

/// Where the second display is now, next to the first.
pub(super) fn place_of(all: &[crate::services::displays::Display]) -> Place {
    let (Some(a), Some(b)) = (all.first(), all.get(1)) else {
        return Place::Right;
    };
    let (aw, ah) = logical(a);
    if b.x >= a.x + aw {
        Place::Right
    } else if b.y >= a.y + ah {
        Place::Below
    } else if b.y < a.y && b.x < a.x + aw && b.x + logical(b).0 > a.x {
        Place::Above
    } else {
        Place::Left
    }
}

/// Puts the second display on `place` of the first, touching, the first at the origin.
pub(super) fn arrange(all: &mut [crate::services::displays::Display], place: Place) {
    if all.len() < 2 {
        return;
    }
    let (aw, ah) = logical(&all[0]);
    let (bw, bh) = logical(&all[1]);
    let (ax, ay, bx, by) = match place {
        Place::Right => (0, 0, aw, 0),
        Place::Left => (bw, 0, 0, 0),
        Place::Below => (0, 0, 0, ah),
        Place::Above => (0, bh, 0, 0),
    };
    all[0].x = ax;
    all[0].y = ay;
    all[1].x = bx;
    all[1].y = by;
}

pub(super) fn change_display(st: &mut State, i: usize, change: DisplayChange) -> Task<Message> {
    if i >= st.displays.len() {
        return Task::none();
    }
    // The last screen that is on stays on.
    if matches!(change, DisplayChange::On(false))
        && st.displays.iter().filter(|d| d.enabled).count() <= 1
    {
        return Task::none();
    }
    let place = place_of(&st.displays);
    st.close_list(|c| matches!(c, Choice::Mode(_)));
    let d = &mut st.displays[i];
    let mut new_place = place;
    match change {
        DisplayChange::On(on) => d.enabled = on,
        DisplayChange::Mode(w, h, hz) => {
            d.width = w;
            d.height = h;
            d.refresh = hz;
        }
        DisplayChange::Scale(sc) => d.scale = sc,
        DisplayChange::Rotate(t) => d.transform = t,
        DisplayChange::Place(p) => new_place = p,
        DisplayChange::Mirror(m) => {
            if m.is_some() {
                d.enabled = true;
            } else if d.mirror.is_some() {
                // While mirrored both screens sit in one place, which says nothing about where
                // this one was: it comes back on the right, as a new screen would.
                new_place = Place::Right;
            }
            d.mirror = m;
        }
    }
    // Two screens, both on, side by side: kept touching in their order after any change of
    // size. One on (the other off), a mirror, or more than two: positions stay as they are.
    if st.displays.len() == 2 && st.displays.iter().all(|d| d.enabled && d.mirror.is_none()) {
        arrange(&mut st.displays, new_place);
    }
    // Applied now; kept only when confirmed, else it all goes back by itself.
    let n = st.pending.map_or(1, |(n, _)| n + 1);
    st.pending = Some((n, std::time::Instant::now()));
    let all = st.displays.clone();
    Task::batch([
        super::said("Screens not changed", async move {
            crate::services::displays::apply(&all).await
        }),
        Task::perform(
            tokio::time::sleep(std::time::Duration::from_secs(KEEP_SECS)),
            move |()| Message::DisplayTimeout(n),
        ),
    ])
}

pub(super) fn revert_displays(st: &mut State) -> Task<Message> {
    st.pending = None;
    st.displays = st.kept.clone();
    let all = st.kept.clone();
    super::said("Screens not put back", async move {
        crate::services::displays::apply(&all).await
    })
}

/// The page.
pub(super) fn displays_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::group;
    let s = cx.scheme;
    let mut out: Vec<Option<View>> = vec![keep_question(st, s)];
    // None to list: why (Hyprland did not answer), else being read: the glyph alone.
    if st.displays.is_empty() && !super::view::searching() {
        out.push(Some(match &st.displays_why {
            Some(why) => super::kit::waiting(s, Icon::Monitor, why.clone()),
            None => super::kit::empty(s, Icon::Monitor),
        }));
    }
    for (i, d) in st.displays.iter().enumerate() {
        out.push(group(s, Some(d.label.as_str()), display_rows(st, s, i, d)));
    }
    out.push(night_light(st, cx));
    out.into_iter().flatten().collect()
}

/// The question a change asks while it is not yet kept: keep it, or go back now; it goes back
/// by itself when the time runs out. A card in ink with a surface's outline, not the accent (it
/// means "on" only) nor the keyboard's edge; its seconds tabular, so the line does not shake.
fn keep_question(st: &State, s: Scheme) -> Option<View> {
    use super::kit::{button, number};
    use crate::ui::control::Kind;
    use crate::ui::core::rgba;
    let left = display_countdown(st)?;
    Some(
        ui::row(Space::Related)
            .key("keep")
            .w_full()
            .tall(Height::Row2)
            .inset(Space::Inset, Space::None)
            .center_cross()
            .shaped(Shape::Sized(Height::Row2))
            .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
            .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
            .child(
                kestrel_ui::el().grow().child(
                    ui::stack(Space::None)
                        .child(ui::text_cut(
                            s,
                            "Keep these display settings?",
                            Role::BodyStrong,
                            Ink::Primary,
                        ))
                        .child(number(
                            s,
                            format!(
                                "Going back in {}",
                                fmt::span(std::time::Duration::from_secs(left)).as_str()
                            ),
                            Role::Caption,
                            Ink::Secondary,
                        )),
                ),
            )
            .child(button(s, "Go back", Kind::Ghost, Message::DisplayRevert))
            .child(button(s, "Keep", Kind::Primary, Message::DisplayKeep)),
    )
}

/// Display `i`'s rows: on or off (the last one on stays on), and while on its resolution (the
/// list of sizes under it while open), refresh rate, scale, rotation, what it shows and, for
/// the second of two, where it sits.
fn display_rows(
    st: &State,
    s: Scheme,
    i: usize,
    d: &crate::services::displays::Display,
) -> Vec<Option<View>> {
    use super::kit::{choice_text, dropdown_text, row_of, segments, switch};
    let key = format!("display-{i}");
    let on_count = st.displays.iter().filter(|d| d.enabled).count();
    let mut rows = vec![row_of(
        s,
        "Use this display",
        None,
        if d.enabled && on_count <= 1 {
            // The last screen on stays on: shown on, with nothing to press.
            crate::ui::core::switch(s, true, &key, |_| {})
        } else {
            switch(
                s,
                d.enabled,
                &key,
                Message::Display(i, DisplayChange::On(!d.enabled)),
            )
        },
    )];
    if !d.enabled {
        return rows;
    }
    let open = st.chosen(&Choice::Mode(i));
    rows.push(row_of(
        s,
        "Resolution",
        None,
        dropdown_text(
            s,
            fmt::dimensions(d.width, d.height).as_str().to_string(),
            open,
            Message::ModeOpen((!open).then_some(i)),
        ),
    ));
    if open {
        for (w, h) in d.sizes() {
            let on = w == d.width && h == d.height;
            let rates = d.rates(w, h);
            let hz = rates
                .iter()
                .copied()
                .find(|r| (r - d.refresh).abs() < 0.5)
                .or_else(|| rates.first().copied())
                .unwrap_or(d.refresh);
            rows.push(Some(
                choice_text(
                    s,
                    fmt::dimensions(w, h).as_str().to_string(),
                    on,
                    Message::Display(i, DisplayChange::Mode(w, h, hz)),
                )
                .key(format!("{key}-{w}x{h}")),
            ));
        }
    }
    let rates = d.rates(d.width, d.height);
    if rates.len() > 1 {
        let opts: Vec<(&str, bool, Message)> = rates
            .iter()
            .map(|r| {
                (
                    hz_name(*r),
                    (r - d.refresh).abs() < 0.5,
                    Message::Display(i, DisplayChange::Mode(d.width, d.height, *r)),
                )
            })
            .collect();
        rows.push(row_of(s, "Refresh rate", None, segments(s, &opts)));
    }
    let scales: Vec<(&str, bool, Message)> = [1.0f32, 1.25, 1.5, 2.0]
        .into_iter()
        .map(|v| {
            (
                kept(fmt::percent(v * 100.0).as_str().to_string()),
                (d.scale - v).abs() < 0.01,
                Message::Display(i, DisplayChange::Scale(v)),
            )
        })
        .collect();
    rows.push(row_of(s, "Scale", None, segments(s, &scales)));
    let turns: Vec<(&str, bool, Message)> = [("Normal", 0u8), ("90°", 1), ("180°", 2), ("270°", 3)]
        .into_iter()
        .map(|(n, t)| {
            (
                n,
                d.transform == t,
                Message::Display(i, DisplayChange::Rotate(t)),
            )
        })
        .collect();
    rows.push(row_of(s, "Rotation", None, segments(s, &turns)));
    let others: Vec<&crate::services::displays::Display> = st
        .displays
        .iter()
        .filter(|o| o.name != d.name && o.enabled && o.mirror.is_none())
        .collect();
    if !others.is_empty() {
        let mut opts: Vec<(&str, bool, Message)> = vec![(
            "Extend",
            d.mirror.is_none(),
            Message::Display(i, DisplayChange::Mirror(None)),
        )];
        for o in others {
            opts.push((
                if st.displays.len() == 2 {
                    "Mirror"
                } else {
                    o.label.as_str()
                },
                d.mirror.as_deref() == Some(o.name.as_str()),
                Message::Display(i, DisplayChange::Mirror(Some(o.name.clone()))),
            ));
        }
        rows.push(row_of(s, "Show", None, segments(s, &opts)));
    }
    if i == 1
        && st.displays.len() == 2
        && st.displays[0].enabled
        && st.displays.iter().all(|d| d.mirror.is_none())
    {
        let now = place_of(&st.displays);
        let places: Vec<(&str, bool, Message)> = [
            ("Left", Place::Left),
            ("Right", Place::Right),
            ("Above", Place::Above),
            ("Below", Place::Below),
        ]
        .into_iter()
        .map(|(n, p)| (n, now == p, Message::Display(i, DisplayChange::Place(p))))
        .collect();
        rows.push(row_of(s, "Position", None, segments(s, &places)));
    }
    rows
}

/// Night light's schedule: on from sunset to sunrise by itself, the day's two times as the user's
/// clock writes them (only with the weather's times to follow). Its switch and its warmth are
/// its Desk tile's and page's (DESIGN-SYSTEM §11: Settings keeps the schedule only).
fn night_light(_st: &State, cx: &Cx<'_>) -> Option<View> {
    use super::kit::{group, row_of, switch};
    let s = cx.scheme;
    let mut rows = Vec::new();
    if let Some(w) = cx.weather.as_ref().filter(|w| !w.sunset.is_empty()) {
        let clock = |hm: &str| {
            chrono::NaiveTime::parse_from_str(hm, "%H:%M").map_or_else(
                |_| hm.to_string(),
                |t| fmt::time(&t, cx.config.clock.format).as_str().to_string(),
            )
        };
        // Named so a search for "night" or "light" finds it; what it follows on its line.
        let times = format!(
            "Sunset to sunrise, {} – {}",
            clock(&w.sunset),
            clock(&w.sunrise)
        );
        let auto = cx.config.night_light_schedule;
        rows.push(row_of(
            s,
            "Night light schedule",
            Some(&times),
            switch(s, auto, "night-auto", chg(Change::NightSchedule(!auto))),
        ));
    }
    group(s, Some("Night light"), rows)
}
