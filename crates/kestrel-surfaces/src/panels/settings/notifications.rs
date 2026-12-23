//! Settings › Notifications: quiet hours, how alerts come, and each app's
//! notifications. Do not disturb itself is live state: its switch is the Desk's Quick tile
//! (DESIGN-SYSTEM §10 #8); its schedule is set here. How a coding agent is told is set on its
//! subject's page, Agents.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, View};
use crate::ui::{Kit, Shape, fmt};

/// Quiet hours' times a line, in their open list.
const TIMES_A_LINE: usize = 6;

/// A quiet-hours time as config.toml keeps it ("22:00"), read as the user reads clocks.
fn clock_words(t: &str, format: crate::ui::fmt::ClockFormat) -> String {
    chrono::NaiveTime::parse_from_str(t, "%H:%M").map_or_else(
        |_| t.to_string(),
        |n| fmt::time(&n, format).as_str().to_string(),
    )
}

/// The page: Do not disturb (its schedule), Alerts, Apps.
pub(super) fn notifications_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::group;
    let s = cx.scheme;
    // No pop-up kinds to choose: only keys whose result shows nowhere else pop up (DESIGN-v2
    // §12 rule 3).
    let alerts = super::schema::rows(st, cx, super::NOTIFY);
    [
        quiet_hours(st, cx),
        group(s, Some("Alerts"), alerts),
        apps(cx),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// Do not disturb by the clock (`quiet_from`, `quiet_to`): on, and from when until when, each
/// chosen from the day's half hours under its row.
fn quiet_hours(st: &State, cx: &Cx<'_>) -> Option<View> {
    use super::kit::{dropdown_text, group, row_of, send, switch};
    let s = cx.scheme;
    let c = &cx.config;
    let format = c.clock.format;
    let quiet = c
        .quiet_from
        .clone()
        .filter(|t| !t.is_empty())
        .zip(c.quiet_to.clone().filter(|t| !t.is_empty()));
    let mut rows = vec![row_of(
        s,
        "Quiet hours",
        None,
        switch(
            s,
            quiet.is_some(),
            "quiet",
            Message::Quiet(if quiet.is_some() {
                None
            } else {
                Some(("22:00".into(), "07:00".into()))
            }),
        ),
    )];
    if let Some((from, to)) = &quiet {
        for (which, name, now) in [(0u8, "From", from), (1u8, "Until", to)] {
            let open = st.chosen(&Choice::Quiet(which));
            rows.push(row_of(
                s,
                name,
                None,
                dropdown_text(
                    s,
                    clock_words(now, format),
                    open,
                    Message::QuietOpen((!open).then_some(which)),
                ),
            ));
            if !open {
                continue;
            }
            // Every half hour of the day, a few a line: the one in use chosen's fill.
            let times: Vec<String> = (0..48)
                .map(|h| format!("{:02}:{:02}", h / 2, (h % 2) * 30))
                .collect();
            let lines = times.chunks(TIMES_A_LINE).map(|chunk| {
                ui::row(Space::Tight)
                    .w_full()
                    .children(chunk.iter().map(|t| {
                        let on = t == now;
                        let pick = if which == 0 {
                            (t.clone(), to.clone())
                        } else {
                            (from.clone(), t.clone())
                        };
                        k::kind(
                            ui::row(Space::None)
                                .key(t.clone())
                                .grow()
                                .tall(Height::Small)
                                .center()
                                .shaped(Shape::Sized(Height::Small))
                                .child(super::kit::number(
                                    s,
                                    clock_words(t, format),
                                    Role::Body,
                                    if on { Ink::Primary } else { Ink::Secondary },
                                )),
                            s,
                            if on { Kind::Chosen } else { Kind::Ghost },
                        )
                        .on_press(send(Message::Quiet(Some(pick))))
                    }))
            });
            rows.push(Some(
                ui::stack(Space::Tight)
                    .w_full()
                    .inset(Space::Inset, Space::Related)
                    .children(lines),
            ));
        }
    }
    group(s, Some("Do not disturb"), rows)
}

/// Each app that has sent a notification: its banners shown, quiet (kept in the list) or off;
/// for one whose banners show, whether they come through Do not disturb and whether they
/// sound.
fn apps(cx: &Cx<'_>) -> Option<View> {
    use super::kit::{chips, glyph_button, group, line, segments};
    let s = cx.scheme;
    let rules = &cx.config.notifications;
    let rows = crate::state::get(|st| st.notifiers.clone())
        .into_iter()
        .filter(|name| matches(name) || matches("notifications"))
        .map(|name| {
            let now = if rules.muted.contains(&name) {
                2
            } else if rules.quiet.contains(&name) {
                1
            } else {
                0
            };
            let opts: Vec<(&str, bool, Message)> = [("Show", 0u8), ("Quiet", 1), ("Off", 2)]
                .into_iter()
                .map(|(l, r)| (l, now == r, Message::NotifyRule(name.clone(), r)))
                .collect();
            // Its sound on or off; drawn unavailable while its banners don't show or sounds
            // are off for all, so the rows' controls stay in line.
            let sound = if now != 0 || !rules.sound {
                glyph_button(s, Icon::VolumeX, None)
            } else {
                let on = !rules.silent.contains(&name);
                glyph_button(
                    s,
                    if on { Icon::Volume2 } else { Icon::VolumeX },
                    Some(Message::NotifySilent(name.clone(), !on)),
                )
            };
            // Its banners through Do not disturb and a focus session (`[notifications]
            // through`, U5: kestrel decides, never the sender's urgency); only for an app
            // whose banners show.
            let through = (now == 0).then(|| {
                let on = rules.through.contains(&name);
                chips(
                    s,
                    vec![(
                        "Through Do not disturb".into(),
                        on,
                        super::update::in_list(
                            "through",
                            super::update::toggled(name.clone(), !on),
                        ),
                    )],
                )
            });
            Some(
                line(Height::Row)
                    .key(name.clone())
                    .child(k::app_icon(s, &name, super::NOTIFIER_ICON, Icon::Bell))
                    .child(kestrel_ui::el().grow().child(ui::text_cut(
                        s,
                        name.clone(),
                        Role::Body,
                        Ink::Primary,
                    )))
                    .children(through)
                    .child(sound)
                    .child(segments(s, &opts)),
            )
        })
        .collect();
    group(s, Some("Apps"), rows)
}
