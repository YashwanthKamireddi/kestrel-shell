//! The states every pressable thing is drawn in (`Kind`: its fill at rest, under the pointer
//! and held) and the small pill button's measures, shared by every view on the core
//! (`ui::core`).

use crate::theme::Color;

/// The state-layer styles every control is drawn in (docs/DESIGN.md): the container at rest,
/// with the same ink laid over it on hover and press everywhere.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// Clear at rest (text and icon buttons, rows, chips that are off).
    Ghost,
    /// A faint ink fill at rest (secondary buttons, cards that click).
    Tonal,
    /// Chosen: the selected row, the chip that is on, the open place.
    Chosen,
    /// The accent fill (the main action, a choice that is on).
    Primary,
    /// The danger fill (a destructive action asked to confirm).
    Danger,
    /// No fill of its own: something else shows the selection (the launcher's highlight that
    /// moves under the rows, a picture that is its own button). Press still answers.
    Bare,
    /// No fill ever, not even pressed (a mark inside another control: the island's count).
    Still,
}

/// The small pill button's padding at its sides, height and corners (`ui::core::pill`): 24 px
/// high, on the grid and as tall as the small round buttons beside it (`small_button`; it was
/// 25: a 15 px line in 5 px of padding, precision audit 2026-12-03).
pub const PILL_PAD_X: f32 = 12.0;
pub const PILL_H: f32 = crate::theme::Height::Small.px();
pub const PILL_ROUND: f32 = PILL_H / 2.0;

/// A kind's look in each state (DESIGN-SYSTEM §6), drawn at once: hover and press are the same
/// step over every kind's rest; the keyboard's place is the hover fill plus a `KEY_EDGE` edge,
/// so keyboard ≠ pressed ≠ chosen (DESIGN-v2 §11 B2).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tones {
    pub rest: Color,
    pub hover: Color,
    pub press: Color,
    /// The keyboard's place: its fill, and its 1 px edge inside (none for a kind with no
    /// states of its own: `Bare`, `Still`).
    pub key: Color,
    pub edge: Option<Color>,
}

impl Kind {
    /// Its look in every state, the keyboard's included. On the neutral kinds hover and press
    /// are the ink's veil at `HOVER` and `PRESS`; on an accent fill they are `on_accent` mixed
    /// in until the fill's lightness moves as far as that veil moves the dark surface's
    /// (`step`), so every kind's hover is seen alike.
    pub fn states(self, s: crate::theme::Scheme) -> Tones {
        use crate::theme::tok::{CHOSEN, HOVER, KEY_EDGE, PRESS, TONAL};
        let ink = |x: f32| s.ink.scale_alpha(x);
        let over =
            |fill: Color, x: f32| mix(fill, s.on_accent, share(fill, s.on_accent, step(s, x)));
        let (rest, hover, press) = match self {
            Kind::Ghost => (Color::TRANSPARENT, ink(HOVER), ink(PRESS)),
            Kind::Tonal => (ink(TONAL), ink(TONAL + HOVER), ink(TONAL + PRESS)),
            Kind::Chosen => (ink(CHOSEN), ink(CHOSEN + HOVER), ink(CHOSEN + PRESS)),
            Kind::Primary => (s.accent, over(s.accent, HOVER), over(s.accent, PRESS)),
            Kind::Danger => (s.bad, over(s.bad, HOVER), over(s.bad, PRESS)),
            Kind::Bare => (Color::TRANSPARENT, Color::TRANSPARENT, ink(PRESS)),
            Kind::Still => (Color::TRANSPARENT, Color::TRANSPARENT, Color::TRANSPARENT),
        };
        // On an accent fill the edge is the ink that reads on it; a kind with no states of its
        // own has none.
        let edge = match self {
            Kind::Bare | Kind::Still => None,
            Kind::Primary | Kind::Danger => Some(s.on_accent.scale_alpha(KEY_EDGE)),
            _ => Some(ink(KEY_EDGE)),
        };
        Tones {
            rest,
            hover,
            press,
            key: hover,
            edge,
        }
    }
}

fn mix(a: Color, b: Color, t: f32) -> Color {
    Color {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
}

/// Perceived lightness (OKLab L) of `c` laid over the opaque `under`.
fn lightness(c: Color, under: Color) -> f32 {
    let m = crate::theme::color::mix(under, c, c.a);
    crate::theme::color::Oklch::from_srgb(m.r, m.g, m.b).l
}

/// How far the ink's veil at `alpha` moves the dark surface's lightness: the one step a state
/// takes, whatever the kind.
fn step(s: crate::theme::Scheme, alpha: f32) -> f32 {
    lightness(s.ink.scale_alpha(alpha), s.base) - lightness(s.base, s.base)
}

/// The share of `toward` mixed into the opaque `fill` that moves its lightness by `by`: all of
/// it when even that moves it less. The lightness moves one way as the share grows, so it is
/// found by halving.
fn share(fill: Color, toward: Color, by: f32) -> f32 {
    let from = lightness(fill, fill);
    let moved = |t: f32| (lightness(mix(fill, toward, t), fill) - from).abs();
    if moved(1.0) <= by {
        return 1.0;
    }
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..16 {
        let mid = (lo + hi) / 2.0;
        if moved(mid) < by {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    hi
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::Scheme;

    #[test]
    fn states_keep_keyboard_pressed_and_chosen_apart() {
        let s = Scheme::default();
        for k in [Kind::Ghost, Kind::Tonal, Kind::Chosen, Kind::Primary] {
            let t = k.states(s);
            assert_ne!(t.key, t.press, "{k:?}");
            assert!(t.edge.is_some_and(|e| e.a > 0.0), "{k:?}");
        }
        assert_eq!(Kind::Bare.states(s).edge, None);
        assert_eq!(Kind::Still.states(s).edge, None);
        assert_ne!(Kind::Chosen.states(s).rest, Kind::Ghost.states(s).key);
        // One hover strength: the same step over every ink kind's rest.
        for k in [Kind::Ghost, Kind::Tonal, Kind::Chosen] {
            let t = k.states(s);
            assert!((t.hover.a - t.rest.a - crate::theme::tok::HOVER).abs() < 1e-4);
        }
    }

    /// Every kind's hover is seen (a lightness step at least the smallest a neutral kind takes,
    /// on the default scheme and wallpapers' accents from dark to pale), and its press is a
    /// further step.
    #[test]
    fn every_kind_s_hover_and_press_are_seen() {
        use crate::theme::Seed;
        let schemes = [0xff_3355, 0x33_cc66, 0x2266ff, 0xffcc00, 0xe991b0, 0x5a3a20].map(|src| {
            Scheme::dark(Seed {
                source: Some(src),
                chroma: 0.1,
                coverage: 0.05,
                ..Seed::default()
            })
        });
        for s in std::iter::once(Scheme::default()).chain(schemes) {
            let l = |c: Color, _: Kind| lightness(c, s.base);
            let neutral = [Kind::Ghost, Kind::Tonal, Kind::Chosen];
            let least = neutral
                .iter()
                .map(|&k| {
                    let t = k.states(s);
                    l(t.hover, k) - l(t.rest, k)
                })
                .fold(f32::MAX, f32::min);
            assert!(least > 0.02, "a neutral hover is seen: {least}");
            for k in [
                Kind::Ghost,
                Kind::Tonal,
                Kind::Chosen,
                Kind::Primary,
                Kind::Danger,
            ] {
                let t = k.states(s);
                let hover = (l(t.hover, k) - l(t.rest, k)).abs();
                let press = (l(t.press, k) - l(t.hover, k)).abs();
                assert!(hover >= least - 1e-3, "{k:?}: hover {hover} < {least}");
                assert!(press > 0.01, "{k:?}: press {press}");
            }
        }
    }
}
