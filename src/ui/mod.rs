//! kestrel's component kit. Screens are assembled only from these.

pub mod control;
pub mod core;
pub mod icon;
mod pictures;
pub mod shape;
mod weather;

use crate::theme::Color;

pub use icon::Icon;
pub use pictures::*;
pub use weather::*;

/// Shortens `s` to fit `width` px at `size` px text (Rubik averages about 0.56 em per character),
/// ending with an ellipsis.
pub fn fit(s: &str, size: f32, width: f32) -> String {
    let chars = (width / (size * 0.56)).floor().max(4.0) as usize;
    ellipsize(s, chars)
}

/// `s` on up to two lines of `width` px at `size` px text, broken between words; "…" only
/// if even two lines are not enough. For titles, which should be read, not cut.
pub fn two_lines(s: &str, size: f32, width: f32) -> String {
    let per = (width / (size * 0.56)).floor().max(4.0) as usize;
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut first = String::new();
    let mut i = 0;
    while i < words.len() {
        let next = if first.is_empty() {
            words[i].chars().count()
        } else {
            first.chars().count() + 1 + words[i].chars().count()
        };
        if next > per && !first.is_empty() {
            break;
        }
        if !first.is_empty() {
            first.push(' ');
        }
        first.push_str(words[i]);
        i += 1;
    }
    if i >= words.len() {
        return fit(&first, size, width);
    }
    let rest = words[i..].join(" ");
    format!("{}\n{}", fit(&first, size, width), fit(&rest, size, width))
}

/// Shortens `s` to at most `max` characters, ending with an ellipsis.
pub fn ellipsize(s: &str, max: usize) -> String {
    if s.chars().count() <= max {
        s.to_string()
    } else {
        let mut out: String = s.chars().take(max.saturating_sub(1)).collect();
        out = out.trim_end().to_string();
        out.push('…');
        out
    }
}

/// A disabled filled button's fill (Material 3: 12 % of the ink).
pub(crate) const DISABLED_FILL: f32 = 0.12;

/// A quick-settings tile: icon, title and status. Accent-filled when on. An optional chevron
/// opens the tile's details.
/// Width of a quick-settings tile (two per row in the 368 px control centre).
pub const TILE_W: f32 = 180.0;

/// A quick-settings tile.
pub struct Tile<M> {
    pub icon: Icon,
    pub title: String,
    pub status: String,
    pub on: bool,
    /// Turns it on or off (its icon circle; the whole tile when it has no page).
    pub press: M,
    /// Its page, if it has one: a click anywhere on the tile but the icon opens it.
    pub details: Option<M>,
}

pub const TILE_H: f32 = 60.0;

/// A tile: a calm rounded card, an icon in a circle that fills with the accent when the thing
/// is on, its name and state. No chevron to aim for: the circle switches it, the rest of the
/// card opens its page.
/// Where a tile's icon circle starts, from the tile's left edge (what lines up with it).
pub const TILE_INSET: f32 = 11.0;

#[cfg(test)]
mod text_tests {
    #[test]
    fn titles_break_between_words() {
        let t = super::two_lines(
            "Warriors vs. Rockets Reaction Houston rolling with",
            13.0,
            160.0,
        );
        let lines: Vec<&str> = t.lines().collect();
        assert_eq!(lines.len(), 2);
        assert!(!lines[0].ends_with(' '));
        assert_eq!(super::two_lines("Short", 13.0, 160.0), "Short");
    }
}
