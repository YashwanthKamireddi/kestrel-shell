//! The inks text and icons are drawn in, and the marks that carry state (DESIGN-SYSTEM §3,
//! §16). Text has no accent ink: the accent means "on" (DESIGN-v2 §11 B1) and is reached only
//! through `Mark::On`.

use super::{Color, Scheme};

/// Text's and icons' ink: at most three on a surface (§1.9).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    /// Anything (APCA Lc ≥ 90).
    Primary,
    /// Second lines, values, section labels (Lc ≥ 75); never the only statement of a fact.
    Secondary,
    /// Words that can be inferred: counts beside chips, units, separators (Lc ≥ 45); never a
    /// section's name.
    Tertiary,
    /// A control that cannot be pressed: the ink at `DISABLED`.
    Disabled,
    /// On an accent fill (a primary button's words, an "on" mark's glyph).
    OnAccent,
}

impl Ink {
    pub fn color(self, s: Scheme) -> Color {
        match self {
            Ink::Primary => s.ink,
            Ink::Secondary => s.ink_dim,
            Ink::Tertiary => s.ink_faint,
            Ink::Disabled => s.ink.scale_alpha(super::tok::DISABLED),
            Ink::OnAccent => s.on_accent,
        }
    }
}

/// What a mark (a well, a dot, a level's fill, a switch) says. The accent is `On` and nothing
/// else; the state colours colour marks only, never the words beside them (§3.4), so meaning
/// never rests on colour alone.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mark {
    /// Nothing to say: the quiet fill.
    Off,
    /// On: a switch, a tile, a playing state, the current workspace, a level's fill.
    On,
    Good,
    Warn,
    /// An error's mark (its words stay `Ink::Primary`, saying why).
    Bad,
    Info,
}

impl Mark {
    /// The mark's colour: `Off`'s quiet ink fill, the accent, or a state's colour.
    pub fn color(self, s: Scheme) -> Color {
        match self {
            Mark::Off => s.ink.scale_alpha(super::tok::FILL),
            Mark::On => s.accent,
            Mark::Good => s.good,
            Mark::Warn => s.warn,
            Mark::Bad => s.bad,
            Mark::Info => s.info,
        }
    }

    /// How full a level is (0 to 1), when it says so: the warning from 80 %, the error from
    /// 95 %; none below (the level keeps its own fill). One rule for every level that fills
    /// (the system monitor, Storage, the plan's limits, an agent's context; the memory pop-up
    /// comes at its error): they were red over 85 %, red over 90 %, warn at 80 and red at 95,
    /// warn at 80 (CONSISTENCY-2026-12-16 B8).
    pub fn fullness(share: f32) -> Option<Mark> {
        if share >= 0.95 {
            Some(Mark::Bad)
        } else if share >= 0.80 {
            Some(Mark::Warn)
        } else {
            None
        }
    }

    pub fn on(on: bool) -> Mark {
        if on { Mark::On } else { Mark::Off }
    }
}
