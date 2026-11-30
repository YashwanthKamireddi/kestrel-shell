//! Emoji picker (Super+.): a grid, recently used first. Type to filter by name; arrows move in
//! the grid; Enter (or a click) copies the emoji and types it into the window you came from.
//! Along the bottom, the categories (as on macOS and Windows): a click jumps to one, and the
//! one in view is marked as you scroll.

use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::{self};
use kestrel_runtime::Task;

const COLUMNS: usize = 10;
const ROWS: usize = 6;
const CELL: f32 = 50.0;
/// Between cells, and the panel's sides: the sizes below are made of exactly what the view
/// lays out (counted a gap after the last column and row too, so the grid sat 4 px left of
/// the panel's middle with 4 px spare under it).
const CELL_GAP: f32 = tok::XS;
const SIDE: f32 = tok::L;
pub const WIDTH: f32 = COLUMNS as f32 * CELL + (COLUMNS - 1) as f32 * CELL_GAP + 2.0 * SIDE;
/// The grid's height: `ROWS` whole rows.
const GRID_H: f32 = ROWS as f32 * CELL + (ROWS - 1) as f32 * CELL_GAP;
const RECENT_MAX: usize = 30;

const EMOJI: &str = include_str!("../../assets/emoji.txt");

/// The Unicode groups, in the list's order: (the group's first emoji, its tab, its name).
const GROUPS: [(&str, &str, &str); 9] = [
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
fn group_of(e: &str) -> usize {
    static AT: std::sync::LazyLock<(std::collections::HashMap<&'static str, usize>, [usize; 9])> =
        std::sync::LazyLock::new(|| {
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

#[derive(Default)]
pub struct State {
    /// Scrolling not yet worth a whole row.
    scroll: f32,
    query: String,
    selected: usize,
    /// First visible grid row.
    top: usize,
    recent: Vec<String>,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// The pointer came onto an emoji: it becomes the selection.
    Hover(usize),
    Query(String),
    Pick(usize),
    Scroll(f32),
    /// Go to a category (None: recently used).
    Jump(Option<usize>),
}

type Act = super::action::Action<Message>;

pub fn open(st: &mut State) -> Act {
    st.query.clear();
    st.selected = 0;
    st.top = 0;
    st.recent = crate::state::get(|s| s.emoji.recent.clone());
    Act::None
}

/// Reads the emoji font in the background (done at start: the first open read it on the UI
/// thread, ~40 ms).
pub fn warm<M: Send + 'static>() -> kestrel_runtime::Task<M> {
    Task::future(async {
        let _ = tokio::task::spawn_blocking(|| drawable().len()).await;
    })
    .discard()
}

/// The emoji (from the list) the installed emoji font can draw. Newer ones than the font
/// (Twemoji lags Unicode) drew as empty cells; they are left out. Read once.
fn drawable() -> &'static [(&'static str, &'static str)] {
    static LIST: std::sync::LazyLock<Vec<(&'static str, &'static str)>> =
        std::sync::LazyLock::new(|| {
            let all = EMOJI.lines().filter_map(|l| l.split_once(' '));
            // fontconfig's match (another font comes back when Twemoji is not installed).
            let file = fontconfig::Fontconfig::new()
                .and_then(|fc| fc.find("Twemoji", None).ok())
                .map(|f| f.path)
                .filter(|f| f.to_string_lossy().to_lowercase().contains("twemoji"));
            let Some(data) = file.and_then(|f| std::fs::read(f).ok()) else {
                return all.collect();
            };
            let Ok(face) = ttf_parser::Face::parse(&data, 0) else {
                return all.collect();
            };
            // Every codepoint but joiners, variation selectors and tags must have a glyph.
            all.filter(|(e, _)| {
                e.chars()
                    .filter(|c| !matches!(*c as u32, 0x200D | 0xFE0E | 0xFE0F | 0xE0020..=0xE007F))
                    .all(|c| face.glyph_index(c).is_some())
            })
            .collect()
        });
    &LIST
}

/// (emoji, name) pairs to show: recent ones first when nothing is typed.
fn shown(st: &State) -> Vec<(&str, &str)> {
    let all = drawable().iter().copied();
    let q = st.query.trim().to_lowercase();
    if q.is_empty() {
        let name_of = |e: &str| {
            drawable()
                .iter()
                .find(|(x, _)| *x == e)
                .map_or("", |(_, n)| n)
        };
        let recent: Vec<(&str, &str)> =
            st.recent.iter().map(|e| (e.as_str(), name_of(e))).collect();
        recent
            .iter()
            .copied()
            .chain(all.filter(|(e, _)| !st.recent.iter().any(|r| r == e)))
            .collect()
    } else {
        all.filter(|(_, name)| q.split_whitespace().all(|w| name.contains(w)))
            .collect()
    }
}

/// How many of the shown emoji are the recently used ones at the top.
fn recent_count(st: &State) -> usize {
    if st.query.trim().is_empty() {
        st.recent.len()
    } else {
        0
    }
}

fn settle(st: &mut State, n: usize) {
    st.selected = st.selected.min(n.saturating_sub(1));
    let row = st.selected / COLUMNS;
    if row < st.top {
        st.top = row;
    } else if row >= st.top + ROWS {
        st.top = row + 1 - ROWS;
    }
}

pub fn update(st: &mut State, m: Message) -> Act {
    match m {
        Message::Query(q) => {
            st.query = q;
            st.selected = 0;
            st.top = 0;
        }
        Message::Scroll(lines) => {
            let rows = shown(st).len().div_ceil(COLUMNS);
            // Small touchpad steps add up to whole rows.
            st.scroll += lines;
            let whole = st.scroll.trunc();
            st.scroll -= whole;
            let top = (st.top as f32 - whole).max(0.0) as usize;
            st.top = top.min(rows.saturating_sub(ROWS));
            let first = st.top * COLUMNS;
            st.selected = st.selected.clamp(first, first + ROWS * COLUMNS - 1);
        }
        Message::Hover(i) => st.selected = i,
        Message::Jump(g) => {
            let list = shown(st);
            let recents = recent_count(st);
            let at = match g {
                None => Some(0),
                Some(g) => list
                    .iter()
                    .enumerate()
                    .skip(recents)
                    .find(|(_, (e, _))| group_of(e) == g)
                    .map(|(i, _)| i),
            };
            if let Some(i) = at {
                let rows = list.len().div_ceil(COLUMNS);
                st.top = (i / COLUMNS).min(rows.saturating_sub(ROWS));
                st.selected = i;
                st.scroll = 0.0;
            }
            // The keyboard stays in the search (a click elsewhere never takes it).
            return Act::None;
        }
        Message::Pick(i) => {
            let Some((e, _)) = shown(st).get(i).copied() else {
                return Act::None;
            };
            let e = e.to_string();
            st.recent.retain(|r| *r != e);
            st.recent.insert(0, e.clone());
            st.recent.truncate(RECENT_MAX);
            let recent = st.recent.clone();
            crate::state::update(|s| s.emoji.recent = recent);
            // Copied, and pasted into the window that had focus.
            return Act::Type(e).and(Act::Close);
        }
    }
    Act::None
}

pub fn key(st: &mut State, k: super::Key) -> Act {
    use super::Key;
    let n = shown(st).len();
    if n == 0 {
        return Act::None;
    }
    let i = st.selected as i64;
    let c = COLUMNS as i64;
    let to = match k {
        Key::Left => i - 1,
        Key::Right | Key::Tab => i + 1,
        Key::Up => i - c,
        Key::Down => i + c,
        Key::PageUp => i - c * ROWS as i64,
        Key::PageDown => i + c * ROWS as i64,
        Key::Home => 0,
        Key::End => n as i64 - 1,
        _ => return Act::None,
    };
    st.selected = to.clamp(0, n as i64 - 1) as usize;
    settle(st, n);
    Act::None
}

/// The emoji picker on kestrel's own core: the search field (typing filters at once), the grid
/// a page at a time (the wheel and the keys move it, as `view`), the name of the marked one and
/// the categories.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, section, send};
    use kestrel_ui::{TextRun, col, el, row};
    let st = &app.panels.emoji;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(super::Message::Emoji(m));
    let list = shown(st);
    let twemoji = |e: &str, px: f32| {
        let mut run = TextRun::new(e.to_string(), px, 400);
        run.family = Some("Twemoji".into());
        kestrel_ui::text(run, k::rgba(s.ink))
    };
    let field = k::search_field(
        s,
        "Search emoji",
        &st.query,
        move |o, q| o.messages.push(msg(Message::Query(q))),
        Some(msg(Message::Pick(st.selected))),
    );
    let body = if list.is_empty() {
        // Nothing found: said where the grid would be.
        col()
            .w_full()
            .h(GRID_H)
            .center_cross()
            .child(el().h(2.0 * tok::XXXL))
            .child(k::label(
                format!("No emoji for “{}”", st.query.trim()),
                text::BODY,
                s.ink_dim,
            ))
    } else {
        col()
            .w_full()
            .h(GRID_H)
            .gap(CELL_GAP)
            .children((st.top..st.top + ROWS).map(|r| {
                row().gap(CELL_GAP).children((0..COLUMNS).filter_map(|c| {
                    let i = r * COLUMNS + c;
                    let (e, _) = list.get(i)?;
                    Some(
                        k::kind(
                            el().size(CELL, CELL)
                                .center()
                                .radius(tok::R_ROW())
                                .child(twemoji(e, 26.0)),
                            s,
                            if i == st.selected {
                                Kind::Chosen
                            } else {
                                Kind::Ghost
                            },
                        )
                        .on_hover(send(msg(Message::Hover(i))))
                        .on_press(send(msg(Message::Pick(i)))),
                    )
                }))
            }))
            .on_scroll(move |o, w| {
                let rows = match w {
                    kestrel_ui::Wheel::Lines(y) => y,
                    kestrel_ui::Wheel::Pixels(y) => y / CELL,
                };
                o.messages.push(msg(Message::Scroll(rows)));
            })
    };
    let name = list
        .get(st.selected)
        .map(|(_, n)| n.to_string())
        .unwrap_or_default();
    let mut footer = row()
        .w_full()
        .padding(tok::S, tok::NONE)
        .gap(tok::XXS)
        .center_cross()
        .child(el().grow().child(k::label_w(
            ui::fit(&name, text::SMALL, 190.0),
            text::SMALL,
            s.ink,
            theme::MEDIUM,
        )));
    // The categories, while browsing; the one in view marked.
    if st.query.trim().is_empty() && !list.is_empty() {
        let recents = recent_count(st);
        let here = if st.selected < recents {
            None
        } else {
            list.get(st.selected).map(|(e, _)| group_of(e))
        };
        let tab = |glyph: &str, on: bool, m: Option<usize>| {
            k::kind(
                el().size(30.0, 30.0)
                    .center()
                    .radius(tok::R_CONTROL())
                    .child(twemoji(glyph, 16.0)),
                s,
                if on { Kind::Chosen } else { Kind::Ghost },
            )
            .on_press(send(msg(Message::Jump(m))))
        };
        if recents > 0 {
            footer = footer.child(tab("🕘", here.is_none(), None));
        }
        for (g, (_, glyph, _)) in GROUPS.iter().enumerate() {
            footer = footer.child(tab(glyph, here == Some(g), Some(g)));
        }
    }
    col().w_full().padding(SIDE, SIDE).gap(tok::L).children(
        [("field", field), ("grid", body), ("footer", footer)]
            .into_iter()
            .map(|(key, e)| section(e, key)),
    )
}
