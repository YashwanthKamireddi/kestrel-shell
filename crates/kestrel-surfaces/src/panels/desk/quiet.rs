//! The Do not disturb and Caffeine tiles' pages: for how long each holds (as PowerToys Awake
//! and GNOME's Caffeine time it), until when it holds now in one word set ("Until 14:30",
//! "Until tomorrow morning", the tile's), Do not disturb's schedule as Settings sets it (its
//! door there), and what else keeps the screen on.

#![deny(clippy::disallowed_methods)]

use super::column::{choice, line, words};
use super::*;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::Well;
use crate::ui::core::{self as k, Lit, View, send};

/// Until when something holds (Do not disturb, Caffeine: `t` in seconds since 1970), as the user's
/// clock reads times: "Until 14:30", "Until tomorrow 07:00". One word set for the tile, its page,
/// the Notifications section's aside and Command's switch row (`command::Switch::status`).
pub fn until_words(t: u64, format: crate::ui::fmt::ClockFormat) -> String {
    use chrono::TimeZone;
    let Some(when) = chrono::Local.timestamp_opt(t as i64, 0).single() else {
        return String::new();
    };
    let time = crate::ui::fmt::time(&when, format);
    if when.date_naive() == chrono::Local::now().date_naive() {
        format!("Until {}", time.as_str())
    } else {
        format!("Until tomorrow {}", time.as_str())
    }
}

/// Until when it holds now, under the lengths: one line in the tile's words.
fn holds(
    s: Scheme,
    on: bool,
    until: Option<u64>,
    format: crate::ui::fmt::ClockFormat,
) -> Option<View> {
    let t = until.filter(|_| on)?;
    Some(
        line(Height::Row)
            .key("until")
            .child(super::column::lead_slot())
            .child(ui::text(
                s,
                until_words(t, format),
                Role::Body,
                Ink::Secondary,
            )),
    )
}

/// Do not disturb's page: for how long; until when it holds; its schedule (quiet hours, a
/// preference Settings › Notifications sets), its door there.
pub(super) fn quiet_page(cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let head = wifi::switch(s, cx.dnd, "dnd", wrap(Message::Dnd));
    let until = crate::state::get(|st| st.toggles.dnd_until);
    let mut body = ui::stack(Space::None).w_full().children(
        [
            ("For 1 hour", 60u64),
            ("For 3 hours", 180),
            ("Until tomorrow morning", u64::MAX),
            ("Until I turn it off", 0),
        ]
        .map(|(name, minutes)| {
            let on = cx.dnd && minutes == 0 && until.is_none();
            choice(
                s,
                Icon::BellOff,
                name.into(),
                None,
                on,
                Some(wrap(Message::DndFor(minutes))),
            )
        }),
    );
    body = body.children(holds(s, cx.dnd, until, cx.config.clock.format));
    let c = &cx.config;
    let schedule = match (&c.quiet_from, &c.quiet_to) {
        (Some(from), Some(to)) if !from.is_empty() && !to.is_empty() => {
            let at = |hm: &str| {
                chrono::NaiveTime::parse_from_str(hm, "%H:%M").map_or_else(
                    |_| hm.to_string(),
                    |t| {
                        crate::ui::fmt::time(&t, cx.config.clock.format)
                            .as_str()
                            .to_string()
                    },
                )
            };
            format!("{} – {}", at(from), at(to))
        }
        _ => "Off".to_string(),
    };
    body = body.child(k::rule(s)).child(
        k::hairline(
            s,
            line(Height::Row2)
                .child(ui::mark(s, Icon::Alarm, Well::Medium, Mark::Off))
                .child(words(s, "Schedule", schedule, Ink::Secondary))
                .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary)),
            Lit::Rest,
        )
        .key("schedule")
        .on_press(send(wrap(Message::Open(crate::api::Command::Settings(
            Some(crate::panels::settings::Page::Notifications),
        ))))),
    );
    (DeskPage::DoNotDisturb.name().into(), Some(head), body)
}

/// An app's picture, a body icon's size (its glyph when it has none).
#[expect(
    clippy::disallowed_methods,
    reason = "an app's icon is drawn at its own pixel size"
)]
fn holder_icon(s: Scheme, h: &Holder) -> View {
    h.icon
        .as_ref()
        .and_then(|p| crate::ui::sharp_file(p, super::AUDIO_APP_ICON))
        .map_or_else(
            || ui::icon(s, Icon::AppWindow, Role::Title, Ink::Secondary),
            |p| kestrel_ui::image(p).size(super::AUDIO_APP_ICON, super::AUDIO_APP_ICON),
        )
}

/// Caffeine's page: how long the computer stays awake, then it sleeps by its idle times
/// again; until when it holds; and what else keeps the screen on now (a video, a call), as
/// KDE's battery applet and macOS's "Preventing Sleep" show: the answer to "why didn't it
/// lock?". Nothing else: no part.
pub(super) fn awake_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let head = wifi::switch(s, cx.caffeine, "caffeine", wrap(Message::Caffeine));
    let until = crate::state::get(|st| st.toggles.caffeine_until);
    let mut body = ui::stack(Space::None).w_full().children(
        [
            ("For 30 minutes", 30u64),
            ("For 1 hour", 60),
            ("For 2 hours", 120),
            ("Until I turn it off", 0),
        ]
        .map(|(name, minutes)| {
            let on = cx.caffeine && minutes == 0 && until.is_none();
            choice(
                s,
                Icon::Coffee,
                name.into(),
                None,
                on,
                Some(wrap(Message::CaffeineFor(minutes))),
            )
        }),
    );
    body = body.children(holds(s, cx.caffeine, until, cx.config.clock.format));
    match &st.holders {
        // Why it can't be read, said in ink beside the bad mark.
        Some(Err(why)) => {
            body = body.child(k::rule(s)).child(
                line(Height::Row2)
                    .key("holders")
                    .child(ui::mark(s, Icon::Ban, Well::Medium, Mark::Bad))
                    .child(words(
                        s,
                        "What else keeps it awake can\u{2019}t be read",
                        why.clone(),
                        Ink::Primary,
                    )),
            );
        }
        Some(Ok(held)) if !held.is_empty() => {
            body = body
                .child(k::rule(s))
                .child(crate::ui::Column::DESK.heading(s, "Also keeping it awake", None))
                .children(held.iter().map(|h| {
                    let r = line(if h.why.is_empty() {
                        Height::Row
                    } else {
                        Height::Row2
                    })
                    .key(format!("holder-{}", h.name))
                    .child(holder_icon(s, h));
                    if h.why.is_empty() {
                        r.child(ui::row(Space::None).grow().child(ui::text_cut(
                            s,
                            h.name.clone(),
                            Role::Body,
                            Ink::Primary,
                        )))
                    } else {
                        r.child(words(s, h.name.clone(), h.why.clone(), Ink::Secondary))
                    }
                }));
        }
        _ => {}
    }
    (DeskPage::Caffeine.name().into(), Some(head), body)
}
