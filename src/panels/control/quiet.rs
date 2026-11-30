//! The control centre's quiet page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// A time when Do not disturb ends, as people say it ("14:30", "tomorrow 07:00").
pub fn until_text(t: u64) -> String {
    use chrono::TimeZone;
    let Some(when) = chrono::Local.timestamp_opt(t as i64, 0).single() else {
        return String::new();
    };
    let today = chrono::Local::now().date_naive();
    if when.date_naive() == today {
        when.format("%H:%M").to_string()
    } else {
        when.format("tomorrow %H:%M").to_string()
    }
}

/// Caffeine's page: how long the computer stays awake (PowerToys Awake's and the GNOME
/// Caffeine extension's timed modes), then it sleeps by its idle times again.
pub(super) fn awake_core(cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    let s = cx.scheme;
    let to_app = |m: Message| crate::app::Message::Panel(crate::panels::Message::Control(m));
    let header = k::subpage_header(
        s,
        "Caffeine",
        to_app(Message::Page(Page::Main)),
        k::switch(s, cx.caffeine, "caffeine", send(to_app(Message::Caffeine))),
    );
    let until = crate::state::get(|st| st.toggles.caffeine_until);
    let mut list = kestrel_ui::col().w_full().gap(tok::XXS).children(
        [
            ("For 30 minutes", 30u64),
            ("For 1 hour", 60),
            ("For 2 hours", 120),
            ("Until I turn it off", 0),
        ]
        .map(|(name, minutes)| {
            let on = cx.caffeine && minutes == 0 && until.is_none();
            k::list_row(
                s,
                k::icon(
                    Icon::Coffee,
                    tok::ICON,
                    if on { s.accent } else { s.ink_dim },
                ),
                name,
                None,
                if on {
                    k::icon(Icon::Check, tok::ICON, s.accent)
                } else {
                    kestrel_ui::el()
                },
                on,
                Some(to_app(Message::CaffeineFor(minutes))),
            )
        }),
    );
    if cx.caffeine
        && let Some(t) = until
    {
        list = list.child(kestrel_ui::el().padding(tok::L, tok::S).child(k::label(
            format!("Awake until {}", until_text(t)),
            text::SMALL,
            s.ink_dim,
        )));
    }
    vec![("header".into(), header), ("list".into(), list)]
}

/// `quiet_page` on the core.
pub(super) fn quiet_core(cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    let s = cx.scheme;
    let to_app = |m: Message| crate::app::Message::Panel(crate::panels::Message::Control(m));
    let header = k::subpage_header(
        s,
        "Do not disturb",
        to_app(Message::Page(Page::Main)),
        k::switch(s, cx.dnd, "dnd", send(to_app(Message::Dnd))),
    );
    let until = crate::state::get(|st| st.toggles.dnd_until);
    let mut list = kestrel_ui::col().w_full().gap(tok::XXS).children(
        [
            ("For 1 hour", 60u64),
            ("For 3 hours", 180),
            ("Until tomorrow morning", u64::MAX),
            ("Until I turn it off", 0),
        ]
        .map(|(name, minutes)| {
            let on = cx.dnd && minutes == 0 && until.is_none();
            k::list_row(
                s,
                k::icon(
                    Icon::BellOff,
                    tok::ICON,
                    if on { s.accent } else { s.ink_dim },
                ),
                name,
                None,
                if on {
                    k::icon(Icon::Check, tok::ICON, s.accent)
                } else {
                    kestrel_ui::el()
                },
                on,
                Some(to_app(Message::DndFor(minutes))),
            )
        }),
    );
    if cx.dnd
        && let Some(t) = until
    {
        list = list.child(kestrel_ui::el().padding(tok::L, tok::S).child(k::label(
            format!("On until {}", until_text(t)),
            text::SMALL,
            s.ink_dim,
        )));
    }
    vec![("header".into(), header), ("list".into(), list)]
}
