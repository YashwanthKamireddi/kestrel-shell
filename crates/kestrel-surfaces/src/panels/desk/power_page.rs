//! The power mode's page, the door on the Desk's Power line (DESIGN-SYSTEM §10 #6: a choice of
//! three is no switch): each mode with what it does, the one in use chosen (a fill and a
//! check, never the accent).

#![deny(clippy::disallowed_methods)]

use super::column::{line, words};
use super::*;
use crate::theme::{Height, Ink};
use crate::ui::core::{self as k, View, send};

pub(super) fn power_page(cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let current = cx.power.profile;
    // No mode at all: power-profiles-daemon is not on the bus. Said in its place, as every
    // empty state says why (three rows none of which was chosen and that did nothing:
    // AUDIT-SURFACES §2).
    if current.is_none() {
        let why = super::wifi::waiting(
            s,
            super::profile_icon(power::Profile::Balanced),
            "power-profiles-daemon is not running",
        );
        let body = ui::sections(s, [Some(why), top_up(cx)]);
        return (super::DeskPage::Battery.name().into(), None, body);
    }
    let modes = ui::stack(crate::theme::Space::None).w_full().children(
        [
            (power::Profile::PowerSaver, "Longest battery, slower"),
            (power::Profile::Balanced, "Speed when needed"),
            (power::Profile::Performance, "Fastest, uses more power"),
        ]
        .map(|(p, note)| {
            super::column::choice(
                s,
                super::profile_icon(p),
                p.label().to_string(),
                Some(note.to_string()),
                current == Some(p),
                Some(wrap(Message::SetProfile(p))),
            )
        }),
    );
    let body = ui::sections(s, [Some(modes), top_up(cx)]);
    (super::DeskPage::Battery.name().into(), None, body)
}

/// Charging to 100% once over the charge limit (L5), while on the charger with a limit set:
/// until it is unplugged, then the limit again.
fn top_up(cx: &Cx<'_>) -> Option<View> {
    let s = cx.scheme;
    let p = cx.power;
    let limit = p.limit.filter(|_| p.has_battery && !p.on_battery)?;
    let on = p.top_up;
    let limit = crate::ui::fmt::percent(f32::from(limit));
    let state = if on {
        format!("Until unplugged, then {}", limit.as_str())
    } else {
        format!("Stops at {}", limit.as_str())
    };
    ui::section(
        s,
        "Charging",
        None,
        vec![
            line(Height::Row2)
                .child(super::column::lead_glyph(
                    s,
                    Icon::BatteryFrameFull,
                    if on { Ink::Primary } else { Ink::Secondary },
                ))
                .child(words(s, "Charge to 100% once", state, Ink::Secondary))
                .child(k::switch(s, on, "top-up", send(wrap(Message::TopUp(!on))))),
        ],
    )
}
