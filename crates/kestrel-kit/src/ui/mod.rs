//! kestrel's component kit. Screens are assembled only from these.

pub mod control;
mod controls;
pub mod core;
pub mod fmt;
pub use kestrel_icons as icon;
mod kit;
pub mod nav;
mod pictures;
pub mod shape;
mod weather;

use crate::theme::Color;

// The typed kit (DESIGN-SYSTEM §16), in use as surfaces move onto it (waves 2-4).
#[allow(unused_imports)]
pub use crate::theme::{Height, Ink, Machine, Mark, Role, Space, Surface, Width};
pub use controls::{Seg, button, button_at, cancel, foot, glyph_button, primary, segments};
pub use icon::Icon;
#[allow(unused_imports)]
pub use kit::{
    Column, Figure, Kit, Lead, Shape, Well, chip, cover, dot, empty, field_box, figures,
    figures_held, icon, machine, machine_cut, machine_paragraph, mark, paragraph, row, section,
    sections, stack, stop_mark, text, text_cut, waiting, width_of,
};
pub use pictures::*;
pub use weather::*;

/// `p` as shown to the user: the home folder at its start as `~` (only at its start: a `replace`
/// made `/home/u/backup/home/u/x` into `~/backup~/x`, and with HOME unset put `~` between
/// every character, QA 2026-12-05); without HOME, the path as it is.
pub fn home_path(p: &std::path::Path) -> String {
    let Some(home) = std::env::var_os("HOME").filter(|h| !h.is_empty()) else {
        return p.display().to_string();
    };
    match p.strip_prefix(&home) {
        Ok(rest) if rest.as_os_str().is_empty() => "~".into(),
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

/// Shortens `s` to fit `width` px at `size` px text, ending with an ellipsis: measured with the
/// shell's fonts (at semibold, the widest weight a caller sets, so it never runs over), cut at a
/// glyph boundary (`text::cut`). Before the fonts are read, an estimate (about 0.56 em a
/// character). The estimate alone cut ~56 labels short with room to spare (precision
/// audit 2026-12-03: a media title 47 px early).
pub fn fit(s: &str, size: f32, width: f32) -> String {
    let run = crate::theme::text::run(s, size, crate::theme::SEMIBOLD);
    if kestrel_scene::text::measure(&run).0 <= 0.0 && !s.is_empty() {
        let chars = (width / (size * 0.56)).floor().max(4.0) as usize;
        return ellipsize(s, chars);
    }
    kestrel_scene::text::cut(&run, width).map_or_else(|| s.to_string(), |c| c.text)
}

/// `words` as they fit `width` px in `role`: whole, else cut after the last whole word that
/// fits, with "…" ("Did OpenAI Just…", never "Did OpenAI Just Build J…"), else, when even the
/// first word does not fit, cut inside it (`fit`). A title read at a glance: the island's
/// song, a window's name under its picture.
pub fn cut_words(words: &str, role: crate::theme::Role, width: f32) -> String {
    let cut = fit(words, role.size(), width);
    if cut == words {
        return cut;
    }
    // `fit` cut at a glyph, after the longest start that fits: back to the end of the last
    // word in it (all of it when the cut fell where a word ended).
    let kept = cut.trim_end_matches('\u{2026}');
    let ended = words
        .get(kept.len()..)
        .is_some_and(|rest| rest.starts_with(char::is_whitespace));
    let end = if ended {
        Some(kept.len())
    } else {
        kept.rfind(char::is_whitespace)
    };
    let head = end.map_or("", |i| {
        words[..i].trim_end_matches(|c: char| !c.is_alphanumeric())
    });
    if head.is_empty() {
        cut
    } else {
        format!("{head}\u{2026}")
    }
}

/// Whether `s` fits `width` px at `size` px (semibold, as `fit` measures).
fn fits(s: &str, size: f32, width: f32) -> bool {
    let w =
        kestrel_scene::text::measure(&crate::theme::text::run(s, size, crate::theme::SEMIBOLD)).0;
    if w <= 0.0 && !s.is_empty() {
        return s.chars().count() as f32 * size * 0.56 <= width;
    }
    w <= width + 0.5
}

/// `s` on up to two lines of `width` px at `size` px text, broken between words (measured);
/// "…" only if even two lines are not enough. For titles, which should be read, not cut.
pub fn two_lines(s: &str, size: f32, width: f32) -> String {
    let words: Vec<&str> = s.split_whitespace().collect();
    let mut first = String::new();
    let mut i = 0;
    while i < words.len() {
        let next = if first.is_empty() {
            words[i].to_string()
        } else {
            format!("{first} {}", words[i])
        };
        if !first.is_empty() && !fits(&next, size, width) {
            break;
        }
        first = next;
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

/// Where `needle` first shows in `hay` at or after byte `from`, letters matched whatever their
/// case (each character folded to its first lower-case one, so the byte range found is the
/// original's): a search typed in lower case finds "Firefox". None for an empty needle. No
/// allocation: a list filtered as each key is typed folds its texts in place.
pub fn find_folded(hay: &str, needle: &str, from: usize) -> Option<std::ops::Range<usize>> {
    let fold = |c: char| c.to_lowercase().next().unwrap_or(c);
    let first = fold(needle.chars().next()?);
    // From the next whole character: `from` can fall inside one (a match's start plus one byte,
    // to look past it, lands inside an accented letter).
    let from = (from..=hay.len()).find(|&i| hay.is_char_boundary(i))?;
    let tail = &hay[from..];
    for (i, c) in tail.char_indices() {
        if fold(c) != first {
            continue;
        }
        let mut h = tail[i..].char_indices();
        let mut end = None;
        let mut all = true;
        for n in needle.chars() {
            match h.next() {
                Some((j, c)) if fold(c) == fold(n) => end = Some(i + j + c.len_utf8()),
                _ => {
                    all = false;
                    break;
                }
            }
        }
        if all && let Some(e) = end {
            return Some(from + i..from + e);
        }
    }
    None
}

/// `text` from a word shortly before byte `at` on, after an ellipsis, so what is found there
/// shows near a cut line's start (as Mail's and Spotlight's results show the words around a
/// match); `text` whole when `at` is near its start already.
pub fn excerpt(text: &str, at: usize, lead: usize) -> String {
    if text[..at.min(text.len())].chars().count() <= lead {
        return text.to_string();
    }
    let before: Vec<(usize, char)> = text[..at].char_indices().collect();
    let mut start = before[before.len() - lead].0;
    // From the word's start: back to the space before it, if one is near.
    if let Some(sp) = text[..start].rfind(char::is_whitespace)
        && start - sp <= lead
    {
        start = sp + 1;
    }
    format!("…{}", text[start..].trim_start())
}

/// A disabled filled button's fill (Material 3: 12 % of the ink).
pub const DISABLED_FILL: f32 = 0.12;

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

    #[test]
    fn finds_whatever_the_case() {
        use super::find_folded;
        assert_eq!(find_folded("Mozilla Firefox", "firefox", 0), Some(8..15));
        assert_eq!(find_folded("ÉCOLE école", "école", 1), Some(7..13));
        assert_eq!(find_folded("abc", "", 0), None);
        assert_eq!(find_folded("abc", "abcd", 0), None);
        assert_eq!(find_folded("aab", "ab", 0), Some(1..3));
    }

    #[test]
    fn an_excerpt_starts_at_a_word_before_the_match() {
        let t = "one two three four five six seven eight nine ten";
        assert_eq!(super::excerpt(t, 4, 12), t);
        let at = t.find("nine").unwrap();
        let e = super::excerpt(t, at, 12);
        assert!(e.starts_with('…') && e.contains("nine"), "{e}");
        assert!(!e[3..].starts_with(' '));
    }
}
