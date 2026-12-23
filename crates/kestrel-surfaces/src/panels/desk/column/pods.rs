//! The Desk's AirPods page (what the AirPods panel was, at parity: docs/qa/B-panels.md),
//! reached from their row on the Bluetooth page or `kestrel toggle airpods`: whether they are
//! connected (or why a disconnect failed), each bud's and the case's charge (or the headset's)
//! as a level in its colour (charging good, low warn, almost empty bad) with its percent, and
//! Disconnect. Their charge comes from Apple's own channel (`services::airpods`).

#![deny(clippy::disallowed_methods)]

use super::sections::{end_slot, line};
use super::*;
use crate::services::airpods::Charge;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::{Lit, View, send};
use crate::ui::{Kit, Shape, Well, fmt};

/// A part's name.
const NAME_W: f32 = 80.0;
/// Its percent (and the bolt while charging).
const VALUE_W: f32 = 56.0;
/// Its level: the column less the row's sides, the glyph, the name, the percent and the gaps.
const LEVEL_W: f32 = INNER
    - 2.0 * super::sections::SIDE
    - Height::Control.px()
    - NAME_W
    - VALUE_W
    - 3.0 * Space::Inset.px();

/// The connected AirPods, if any.
pub fn device(
    bt: &crate::services::bluetooth::State,
) -> Option<&crate::services::bluetooth::Device> {
    bt.connected()
        .find(|d| crate::services::airpods::is_airpods(&d.modalias, &d.icon))
}

/// The colour for a charge: the accent; good charging, warn then bad when low, at the device
/// thresholds its banner uses (`modules::battery::DEVICE_*`: they were 30 and 15 here).
pub fn tint(s: Scheme, c: Charge) -> crate::theme::Color {
    if c.charging {
        Mark::Good
    } else if c.level <= crate::modules::battery::DEVICE_CRITICAL {
        Mark::Bad
    } else if c.level <= crate::modules::battery::DEVICE_LOW {
        Mark::Warn
    } else {
        Mark::On
    }
    .color(s)
}

/// `e` in a slot `w` wide (a part's name), so the levels line up.
#[expect(
    clippy::disallowed_methods,
    reason = "a table's column: the parts' levels line up"
)]
fn name_slot(w: f32, e: View) -> View {
    ui::row(Space::None).w(w).center_cross().child(e)
}

pub(in crate::panels::desk) fn page(cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let Some(d) = device(cx.bt) else {
        // Gone (disconnected elsewhere, out of range): said, with the way to them.
        return (
            "AirPods".to_string(),
            None,
            k::hairline(
                s,
                line(Height::Row)
                    .child(ui::mark(s, Icon::Earbuds, Well::Medium, Mark::Off))
                    .child(ui::row(Space::None).grow().child(ui::text(
                        s,
                        "Not connected",
                        Role::Body,
                        Ink::Primary,
                    )))
                    .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary)),
                Lit::Rest,
            )
            .key("gone")
            .on_press(send(wrap(Message::Page(DeskPage::Bluetooth)))),
        );
    };
    let status = match cx.device_error.filter(|(p, _)| *p == d.path) {
        // Why a disconnect failed, when it did (said, not left to guess), in ink.
        Some((_, why)) => ui::text_cut(s, why.clone(), Role::Caption, Ink::Primary),
        None => ui::text_cut(
            s,
            if cx.in_progress(&d.path) == Some(false) {
                "Disconnecting…"
            } else {
                "Connected"
            },
            Role::Caption,
            Ink::Secondary,
        ),
    };
    let disconnect = k::kind(
        ui::row(Space::None)
            .tall(Height::Small)
            .inset(Space::Related, Space::None)
            .center_cross()
            .shaped(Shape::Sized(Height::Small))
            .child(ui::text(s, "Disconnect", Role::Body, Ink::Primary)),
        s,
        Kind::Tonal,
    )
    .key("disconnect")
    .on_press(send(wrap(Message::Device(d.path.clone(), true))));
    let head = line(Height::Row2)
        .child(ui::mark(s, Icon::Earbuds, Well::Medium, Mark::On))
        .child(
            ui::stack(Space::None)
                .grow()
                .child(ui::text_cut(s, d.name.clone(), Role::Body, Ink::Primary))
                .child(status),
        )
        .child(disconnect)
        .key("head");
    let p = cx.pods.cloned().unwrap_or_default();
    let mut body = ui::stack(Space::None).w_full().child(head);
    if p.headset.is_none() && p.left.is_none() && p.right.is_none() && p.case.is_none() {
        // No battery heard yet: said (why, not what to do).
        body = body.child(
            line(Height::Row)
                .child(super::sections::lead_slot())
                .child(ui::text(
                    s,
                    "Battery not reported yet",
                    Role::Body,
                    Ink::Secondary,
                ))
                .key("waiting"),
        );
    } else if let Some(h) = p.headset {
        body = body.child(part(s, Icon::Headphones, "Headphones", Some(h)).key("headset"));
    } else {
        body = body
            .child(part(s, Icon::EarbudLeft, "Left", p.left).key("left"))
            .child(part(s, Icon::EarbudRight, "Right", p.right).key("right"));
        if p.case.is_some() {
            body = body.child(part(s, Icon::EarbudCase, "Case", p.case).key("case"));
        }
    }
    (DeskPage::AirPods.name().to_string(), None, body)
}

/// One part: its glyph, its name, its charge as a level in its colour and its percent (with
/// the bolt while charging); "–" when it is not heard (in the case, out of range).
fn part(s: Scheme, glyph: Icon, name: &str, charge: Option<Charge>) -> View {
    let on = charge.is_some();
    let (share, fill) = match charge {
        Some(c) => (f32::from(c.level) / 100.0, tint(s, c)),
        None => (0.0, Ink::Tertiary.color(s)),
    };
    let value = match charge {
        Some(c) => ui::row(Space::Tight)
            .center_cross()
            .child(ui::figures(
                s,
                &fmt::percent(f32::from(c.level)),
                Role::Body,
                Ink::Primary,
            ))
            .children(
                c.charging
                    .then(|| ui::mark(s, Icon::Zap, Well::Small, Mark::Good)),
            ),
        None => ui::row(Space::None).child(ui::text(s, "–", Role::Body, Ink::Tertiary)),
    };
    let ink = if on { Ink::Primary } else { Ink::Tertiary };
    line(Height::Row)
        .child(super::sections::square(Height::Control).child(ui::icon(s, glyph, Role::Title, ink)))
        .child(name_slot(
            NAME_W,
            ui::text(
                s,
                name,
                Role::Body,
                if on { Ink::Primary } else { Ink::Secondary },
            ),
        ))
        .child(k::level_line(s, share, LEVEL_W, fill, false))
        .child(end_slot(VALUE_W, value))
}
