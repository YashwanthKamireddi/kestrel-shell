//! The shortcuts on screen: the last shortcut pressed as its keys' names joined by a faint "+",
//! in one frosted pill at the bottom centre, as the island's pop-ups say things (a grey key cap
//! boxed inside the rimmed pill read as two outlines around one word: "sloppy", a screenshot
//! 2026-12-01; an earlier pick A, 2026-11-27, had the caps) (KeyCastr's and Show Me The Key's
//! job, in kestrel's look). Turned on from the capture panel while recording (as macOS's
//! screenshot options offer "Show mouse clicks"), or `kestrel keys`. The keys come from
//! `services::keys` (shortcuts only: plain typing never leaves its helper).
//!
//! The pill is one element on its own clear strip, built as the bar's bubbles are: as wide as
//! what it holds, which it clips.

// The strip is on the design kit (DESIGN-SYSTEM §16): text by role, room and height by the
// kit's types (clippy.toml).
#![deny(clippy::disallowed_methods)]

use crate::theme::{Height, Ink, Role, Space};
use crate::ui::core::View;
use crate::ui::{self, Kit, Shape};
use kestrel_ui::el;

/// The pill's height: a two-line row's, as tall as the island's pop-ups.
const HEIGHT: Height = Height::Row2;
/// How far the pill's centre sits above the screen's bottom edge.
pub const BOTTOM: f32 = 96.0;

/// How long a shortcut stays on screen after it was pressed (KeyCastr's default, about a
/// second and a half).
pub const HOLD: std::time::Duration = std::time::Duration::from_millis(1500);

/// The strip the pill sits in: clear, the screen's width, a surface's inset above and below
/// the pill.
pub const STRIP_H: f32 = HEIGHT.px() + 2.0 * Space::Inset.px();

/// The strip's view: the pill while a shortcut shows, nothing once it has gone. The keys'
/// names in `body-strong` (one chord's keys `Tight` apart), joined by a faint "+".
#[expect(
    clippy::disallowed_methods,
    reason = "the strip is the pill and its room above and below it"
)]
pub fn view(shown: Option<&str>, sc: crate::theme::Scheme) -> View {
    let strip = el().w_full().h(STRIP_H).center();
    let Some(s) = shown else {
        return strip;
    };
    let mut caps = ui::row(Space::Tight)
        .key(format!("keys-{s}"))
        .center_cross();
    for (i, k) in s.split('+').filter(|k| !k.is_empty()).enumerate() {
        if i > 0 {
            caps = caps.child(ui::text(sc, "+", Role::Body, Ink::Tertiary));
        }
        caps = caps.child(ui::text(sc, k, Role::BodyStrong, Ink::Primary));
    }
    let pill = crate::modules::kit::frost(
        sc,
        ui::row(Space::None)
            .key("pill")
            .tall(HEIGHT)
            .inset(Space::Group, Space::None)
            .center()
            .clip()
            .child(caps),
        Shape::Pill.radius(),
    );
    strip.child(pill)
}
