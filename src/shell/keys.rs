//! The shortcuts on screen (the pick A, 2026-11-27): the last shortcut pressed as key caps
//! joined by "+" in one frosted pill at the bottom centre (KeyCastr's and Show Me The Key's
//! job, in kestrel's look). Turned on from the capture panel while recording (as macOS's
//! screenshot options offer "Show mouse clicks"), or `kestrel keys`. The keys come from
//! `services::keys` (shortcuts only: plain typing never leaves its helper).
//!
//! The pill is one element on its own clear strip, built as the bar's bubbles are: it grows in
//! whole and shrinks out, springs to the width of what it holds, and clips it; a new shortcut's
//! caps fade in once the pill is under way while the old ones fade out quickly (the island's
//! two tracks). A first version moved a card and its content separately: a new shortcut was
//! cut off by the old card's edge until it caught up (a report 2026-11-27).

use crate::app::App;
use crate::theme::{self, text, tok};
use crate::ui::core::{View, label_w, rgba};
use kestrel_ui::{Motion, el, row};

/// The pill's height, and how far its centre sits above the screen's bottom edge.
pub const HEIGHT: f32 = 48.0;
pub const BOTTOM: f32 = 96.0;

/// How long a shortcut stays on screen after it was pressed (KeyCastr's default, about a
/// second and a half).
pub const HOLD: std::time::Duration = std::time::Duration::from_millis(1500);

/// A cap's height (a single letter's cap is square) and the text in it.
const CAP_H: f32 = HEIGHT - 2.0 * tok::S;
const SIZE: f32 = text::BODY;

/// The strip the pill sits in: clear, the screen's width, a little taller than the pill so
/// its growing in is not cut.
pub const STRIP_H: f32 = HEIGHT + 2.0 * tok::L;

/// The strip's view: the pill while a shortcut shows, nothing once it has gone.
pub fn view(app: &App) -> View {
    let strip = el().w_full().h(STRIP_H).center();
    let Some((s, _)) = app.keys_shown.as_ref() else {
        return strip;
    };
    let sc = app.scheme;
    let cap = |k: &str| {
        el().h(CAP_H)
            .min_w(CAP_H)
            .padding(tok::M, tok::NONE)
            .center()
            .radius(tok::R_CONTROL())
            .fill(rgba(sc.ink.scale_alpha(tok::FILL_STRONG)))
            .child(label_w(k.to_string(), SIZE, sc.ink, theme::MEDIUM))
    };
    let mut caps = row().key(format!("keys-{s}")).gap(tok::S).center_cross();
    for (i, k) in s.split('+').filter(|k| !k.is_empty()).enumerate() {
        if i > 0 {
            caps = caps.child(label_w("+", SIZE, sc.ink_faint, theme::MEDIUM));
        }
        caps = caps.child(cap(k));
    }
    let morph = crate::modules::island::morph();
    let secs = |t: f32| std::time::Duration::from_secs_f32(crate::motion::secs(t));
    let caps = match morph {
        Some(m) => caps
            .motion(m)
            .tones(Motion::EaseOut(std::time::Duration::ZERO))
            .away(kestrel_ui::Away::FADE)
            .enter(Motion::EaseOut(secs(tok::MORPH_IN)).after(secs(tok::MORPH_WAIT)))
            .leave(Motion::EaseOut(secs(tok::MORPH_OUT))),
        None => caps,
    };
    let pill = crate::modules::kit::frost(
        app,
        row()
            .key("pill")
            .h(HEIGHT)
            .padding(tok::S, tok::S)
            .center()
            .clip()
            .child(caps),
        HEIGHT / 2.0,
    );
    let pill = match morph {
        Some(m) => pill
            .motion(m)
            .tones(Motion::EaseOut(std::time::Duration::ZERO)),
        None => pill,
    };
    strip.child(crate::shell::core_bar::appears(app, pill))
}
