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
    /// No fill ever, not even pressed (a mark inside another control: the island's count);
    /// pair with `press_scale` for a tactile press.
    Still,
    /// A clear button on an accent fill (the icon at the start of a filled slider).
    OnAccent,
}

/// The small pill button's padding (sideways, up and down) and corners (`Control::pill`,
/// `ui::core::pill`): 26 px high with a caption.
pub const PILL_PAD_X: f32 = 12.0;
pub const PILL_PAD_Y: f32 = 5.0;
pub const PILL_ROUND: f32 = 13.0;

impl Kind {
    /// Its fill at rest, under the pointer and held: the one state layer every control uses
    /// (`ui::core`).
    pub fn tones(self, s: crate::theme::Scheme) -> (Color, Color, Color) {
        use crate::theme::tok::{HOVER, PRESS, SELECTED, TONAL};
        let ink = |x: f32| s.ink.scale_alpha(x * s.opacity);
        let over = |base: Color, x: f32| mix(base, s.on_accent, x);
        match self {
            Kind::Ghost => (Color::TRANSPARENT, ink(HOVER), ink(PRESS)),
            Kind::Tonal => (ink(TONAL), ink(TONAL + HOVER), ink(TONAL + PRESS)),
            Kind::Chosen => (
                ink(SELECTED),
                ink(SELECTED + HOVER / 2.0),
                ink(SELECTED + PRESS / 2.0),
            ),
            Kind::Primary => (s.accent, over(s.accent, HOVER), over(s.accent, PRESS)),
            Kind::Danger => (s.bad, over(s.bad, HOVER), over(s.bad, PRESS)),
            Kind::Bare => (Color::TRANSPARENT, Color::TRANSPARENT, ink(PRESS)),
            Kind::Still => (Color::TRANSPARENT, Color::TRANSPARENT, Color::TRANSPARENT),
            Kind::OnAccent => (
                Color::TRANSPARENT,
                s.on_accent.scale_alpha(1.5 * HOVER),
                s.on_accent.scale_alpha(1.5 * PRESS),
            ),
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
