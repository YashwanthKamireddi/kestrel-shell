//! The Emoji scope (Super+., `.` typed first): every emoji the installed emoji font can draw,
//! as a grid (macOS's Character Viewer, Raycast's Search Emoji, Windows' Win+.): the ones used
//! lately first, then by Unicode group under its heading. Type to filter by name (every word
//! typed, a word also without its last letter: "smile" finds "smiling"); the arrows move in
//! the grid as it is drawn (Up and Down to the cell above and below, across a heading);
//! Page Up and Page Down go to the previous and next group, as the old picker's category
//! buttons did (they are in the detail too); Enter pastes the emoji into the app in front,
//! Shift+Enter only copies it.

use super::*;
use crate::theme::{Height, Space};

/// Cells to a line of the grid: the results' column (`view::LIST_W`) less its padding, in
/// cells of `CELL` with `CELL_GAP` between (9 × 48 + 8 × 4 = 464, the rows' width).
pub(super) const COLUMNS: usize = 9;
/// A cell: square, a two-line row's height, the emoji `GLYPH` big in it.
pub(super) const CELL: f32 = Height::Row2.px();
pub(super) const CELL_GAP: f32 = Space::Tight.px();
/// The emoji's size in a cell, and as the detail's mark (in its 40 px well): pictures, sized as
/// pictures (DESIGN-SYSTEM §5).
pub(super) const GLYPH: f32 = 28.0;
pub(super) const GLYPH_L: f32 = Height::Control.px();

/// Emoji `e` drawn from the emoji font `px` tall, centred in a square `side` across.
#[expect(
    clippy::disallowed_methods,
    reason = "an emoji is a picture drawn from the emoji font at a picture's size, not text in a role"
)]
pub(super) fn picture(
    s: crate::theme::Scheme,
    e: &str,
    px: f32,
    side: f32,
) -> crate::ui::core::View {
    let mut run = kestrel_ui::TextRun::new(e.to_string(), px, 400);
    run.family = Some("Twemoji".into());
    kestrel_ui::el()
        .size(side, side)
        .center()
        .child(kestrel_ui::text(run, crate::ui::core::rgba(s.ink)))
}
/// The most kept as used lately (the old picker's 30).
const RECENT_MAX: usize = 30;

/// The Unicode groups, in the list's order: (the group's first emoji, its button, its name).
pub(super) const GROUPS: [(&str, &str, &str); 9] = [
    ("😀", "😀", "Smileys"),
    ("👋", "👋", "People"),
    ("🐵", "🐶", "Animals and nature"),
    ("🍇", "🍔", "Food and drink"),
    ("🌍", "✈️", "Travel and places"),
    ("🎃", "⚽", "Activities"),
    ("👓", "💡", "Objects"),
    ("🏧", "🔣", "Symbols"),
    ("🏁", "🏁", "Flags"),
];

/// Which group `e` is in (by its place in the list).
pub(super) fn group_of(e: &str) -> usize {
    type At = (std::collections::HashMap<&'static str, usize>, [usize; 9]);
    static AT: std::sync::LazyLock<At> = std::sync::LazyLock::new(|| {
        let line: std::collections::HashMap<&'static str, usize> = EMOJI
            .lines()
            .enumerate()
            .filter_map(|(i, l)| l.split_once(' ').map(|(e, _)| (e, i)))
            .collect();
        let starts = GROUPS.map(|(first, _, _)| line.get(first).copied().unwrap_or(0));
        (line, starts)
    });
    let (line, starts) = &*AT;
    let at = line.get(e).copied().unwrap_or(0);
    starts.iter().rposition(|&s| s <= at).unwrap_or(0)
}

/// Reads the emoji font in the background (done at start: the first opening read it on the UI
/// thread, ~40 ms).
pub fn warm<M: Send + 'static>() -> Task<M> {
    Task::future(async {
        let _ = tokio::task::spawn_blocking(drawable).await;
    })
    .discard()
}

/// The emoji (from the list) the installed emoji font can draw. Newer ones than the font
/// (Twemoji lags Unicode) drew as empty cells; they are left out. Read once. Without the font
/// (not installed, unreadable, not a font) it says which: every emoji was listed, and the
/// picker filled with empty boxes, unsaid (QA 2026-12-05).
pub(super) fn drawable() -> Result<&'static [(&'static str, &'static str)], &'static str> {
    type List = Result<Vec<(&'static str, &'static str)>, String>;
    static LIST: std::sync::LazyLock<List> = std::sync::LazyLock::new(|| {
        let all = EMOJI.lines().filter_map(|l| l.split_once(' '));
        // fontconfig's match (another font comes back when Twemoji is not installed).
        let file = fontconfig::Fontconfig::new()
            .ok_or("Fontconfig can't be read, so the emoji font can't be found")?
            .find("Twemoji", None)
            .ok()
            .map(|f| f.path)
            .filter(|f| f.to_string_lossy().to_lowercase().contains("twemoji"))
            .ok_or("Twemoji isn't installed, so no emoji can be drawn")?;
        let data = std::fs::read(&file)
            .map_err(|e| format!("Twemoji ({}) can't be read: {e}", file.display()))?;
        let face = ttf_parser::Face::parse(&data, 0).map_err(|e| {
            format!(
                "Twemoji ({}) isn't a font kestrel reads: {e}",
                file.display()
            )
        })?;
        // Every codepoint but joiners, variation selectors and tags must have a glyph.
        Ok(all
            .filter(|(e, _)| {
                e.chars()
                    .filter(|c| !matches!(*c as u32, 0x200D | 0xFE0E | 0xFE0F | 0xE0020..=0xE007F))
                    .all(|c| face.glyph_index(c).is_some())
            })
            .collect())
    });
    match &*LIST {
        Ok(v) => Ok(v),
        Err(why) => {
            static TOLD: std::sync::Once = std::sync::Once::new();
            TOLD.call_once(|| log::error!("emoji: {why}"));
            Err(why)
        }
    }
}

/// The emoji listed, `drawable` in tests (the font is not there to ask, and every one in the
/// list is shown).
fn listed() -> Result<&'static [(&'static str, &'static str)], &'static str> {
    if cfg!(any(test, feature = "testing")) {
        static ALL: std::sync::LazyLock<Vec<(&str, &str)>> =
            std::sync::LazyLock::new(|| EMOJI.lines().filter_map(|l| l.split_once(' ')).collect());
        return Ok(&ALL);
    }
    drawable()
}

/// `e` as the list has it (with its name), for what outlives a search (the action menu's
/// target).
pub(super) fn find(e: &str) -> Option<(&'static str, &'static str)> {
    listed().ok()?.iter().copied().find(|(x, _)| *x == e)
}

/// Whether `name` has every word of `q` (lowercased): a word also without its last letter
/// ("smile" finds "smiling"), cut at a character, not a byte ("café" panicked the shell).
fn named(name: &str, q: &str) -> bool {
    q.split_whitespace().all(|w| {
        name.contains(w)
            || (w.chars().count() > 3
                && w.char_indices()
                    .next_back()
                    .is_some_and(|(i, _)| name.contains(&w[..i])))
    })
}

/// The Emoji scope's rows for `q`: with nothing typed, the ones used lately (`State::emoji`)
/// then every one by group; else every one whose name has the words. Or why none can be
/// drawn.
pub(super) fn found<'a>(st: &'a State, q: &str) -> Vec<Entry<'a>> {
    let all = match listed() {
        Ok(v) => v,
        Err(why) => return vec![Entry::Failed(why)],
    };
    let q = q.trim().to_lowercase();
    if !q.is_empty() {
        return all
            .iter()
            .filter(|(_, n)| named(n, &q))
            .map(|(e, n)| Entry::Emoji(e, n, false))
            .collect();
    }
    let recent = st.emoji.iter().filter_map(|r| {
        all.iter()
            .find(|(e, _)| *e == r.as_str())
            .map(|(e, n)| Entry::Emoji(e, n, true))
    });
    recent
        .chain(all.iter().map(|(e, n)| Entry::Emoji(e, n, false)))
        .collect()
}

/// The emoji used lately, newest first (kept in the state, as the old picker kept them).
pub(super) fn recent() -> Vec<String> {
    crate::state::get(|s| s.emoji.recent.clone())
}

/// `e` used: first among those used lately, kept.
pub(super) fn used(st: &mut State, e: &str) {
    st.emoji.retain(|r| r != e);
    st.emoji.insert(0, e.to_string());
    st.emoji.truncate(RECENT_MAX);
    let recent = st.emoji.clone();
    crate::state::update(|s| s.emoji.recent = recent);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_typed_lists_the_recent_ones_first_then_every_group() {
        let st = State {
            emoji: vec!["🐶".into(), "nope".into()],
            ..State::default()
        };
        let rows = found(&st, "");
        assert!(matches!(rows[0], Entry::Emoji("🐶", _, true)));
        assert!(matches!(rows[1], Entry::Emoji(_, _, false)));
        assert!(rows.len() > 1000, "every emoji: {}", rows.len());
        assert_eq!(group_of("😀"), 0);
        assert_eq!(group_of("🏁"), 8);
    }

    #[test]
    fn a_word_finds_its_emoji_and_its_stem() {
        let st = State::default();
        let names: Vec<&str> = found(&st, "smile")
            .iter()
            .filter_map(|e| match e {
                Entry::Emoji(e, _, _) => Some(*e),
                _ => None,
            })
            .collect();
        assert!(names.contains(&"🙂"), "{names:?}");
        assert!(found(&st, "zzqqxx").is_empty());
        let _ = found(&st, "café");
        let _ = found(&st, "日本語");
    }
}
