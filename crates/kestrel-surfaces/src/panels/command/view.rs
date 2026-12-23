//! How the Command surface looks (docs/DESIGN.md, "Layout": Command; DESIGN-v2 §2.2): the
//! query on top; the scope chips under it; then the results on the left, gathered under
//! `Label` headings, each row with its Alt+N keycap, and on the right the selected row's
//! detail (`detail`). Ctrl+K opens the row's action menu, anchored under it.
//!
//! Made from the kit's types only (DESIGN-SYSTEM §14 and §16, row C10): text in its roles and
//! inks, room on the space scale, the five heights, corners from the sheet they sit on; machine
//! text only for a place, cut in the middle; figures through `ui::fmt`.

use super::*;
use crate::theme::{Height, Ink, Machine, Mark, Role, Space, Surface, Width};
use crate::ui::core::{self as k, Lit, rgba, send};
use crate::ui::{Kit, Shape, Well, fmt};
use kestrel_ui::{col, el};

/// The surface's width (`Width::Wide`).
pub const WIDTH: f32 = tok::PANEL_XL;
/// The results' column (DESIGN-SYSTEM §14: a title gets ~360 px, about 50 characters at
/// `Body`); the detail takes the rest.
pub const LIST_W: f32 = 480.0;
/// A section's heading: its `Label` sitting on the rows under it.
const HEADING: f32 = Height::Control.px();
/// The column's room above its first line and under its last.
const TOP: f32 = Space::Tight.px();
const FOOT: f32 = Space::Related.px();
/// The body under the chips: a full list (`MAX_RESULTS` rows) under four headings, so the
/// surface keeps one size as the results change (Raycast's and Spotlight's do); a longer list
/// scrolls, the lit row kept in view.
pub const BODY_H: f32 = TOP + MAX_RESULTS as f32 * Height::Row.px() + 4.0 * HEADING + FOOT;
/// The rows' place in the column: the sheet's inset (`Surface::Sheet`), and their width.
const ROW_X: f32 = Space::Related.px();
const ROW_W: f32 = LIST_W - 2.0 * ROW_X;
/// Where a row's words start in it: its side, its mark, the room between (one lead slot for
/// every row, so titles and headings line up: DESIGN-SYSTEM §2.3).
const TITLE_X: f32 = Space::Inset.px() + Height::Small.px() + Space::Inset.px();
/// The room its keys take at its end: Alt and a digit (the wider "Alt" cap counted), and the
/// room before them.
const KEYS_W: f32 =
    2.0 * Height::Key.px() + Space::Tight.px() + Space::Related.px() + Space::Inset.px();
/// The room left for a row's title and the line beside it.
const TITLE_ROOM: f32 = ROW_W - TITLE_X - Space::Inset.px() - KEYS_W;
/// The line beside a title takes what the title leaves, up to this share of the room.
const BESIDE: f32 = 0.45;
/// The action menu's width (`Width::Menu`).
const MENU_W: f32 = tok::PANEL_S;

/// A copied picture in the results, shown whole in its title's place (C7: larger than a well,
/// as Maccy's and Raycast's lists show them): at most this wide and tall, and its corners (a
/// `Control`'s, its height). Made off the UI thread as the clipboard list comes in (`update`).
pub(super) fn clip_picture() -> (f32, f32, f32) {
    let h = Height::Row.px() - 2.0 * Space::Tight.px();
    (4.0 * h, h, Height::Control.radius())
}

/// The rows the list shows: the results, or under an open action menu the results it was
/// opened on.
pub(super) fn rows<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    match st.actions() {
        Some((_, saved, _)) => results(st, live, saved),
        None => entries(st, live),
    }
}

/// The row shown lit in `n` rows: the action menu's own, else the selection once one is
/// shown (`update::shown`).
pub(super) fn lit(st: &State, n: usize) -> Option<usize> {
    if n == 0 {
        return None;
    }
    match st.actions() {
        // Opened on no row: the window it opened over's (`update::over_menu`).
        Some((_, _, row)) if *row == super::actions::NO_ROW => None,
        Some((_, _, row)) => Some((*row).min(n - 1)),
        None => shown(st).then(|| st.selected.min(n - 1)),
    }
}

#[expect(
    clippy::disallowed_methods,
    reason = "the body is BODY_H, a full list under four headings, so the surface keeps one size"
)]
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    let panels = p;
    let st = &panels.command;
    let s = cx.scheme;
    let msg = crate::panels::Message::Command;
    let live = Live::of(cx);
    let menu = st.actions().is_some();
    let list = rows(st, &live);
    let on = lit(st, list.len());
    // The query: under the menu, the one it was opened on (the menu has its own line).
    let saved = st.actions().map(|(_, q, _)| q.as_str());
    let hint = match &st.dmenu {
        Some((_, _, p)) if !p.is_empty() => p.as_str(),
        Some(_) => "Choose",
        None => "Search",
    };
    let mut field = k::search_line(
        s,
        hint,
        saved.unwrap_or(&st.query),
        move |o, q| o.messages.push(msg(Message::Query(q))),
        Some(msg(Message::Submit)),
    )
    // Shift+Enter copies a clip or an emoji without pasting; Ctrl+Enter opens a new window.
    .held_enter_to_panel();
    // On a file, Space is Quick Look's, as in a file browser (and Esc too while it shows);
    // typing on after it goes on with the query, the space kept (`Message::Query`).
    let on_file = !menu && matches!(on.and_then(|i| list.get(i)), Some(Entry::File(..)));
    if st.look().is_some() || on_file {
        field = field.on_space(send(msg(Message::Look)));
    }
    // The query and the chips start where the rows' marks do: the sheet's inset, then a
    // row's side.
    // The project it opened over, a quiet chip at the end of the query's line (`context`):
    // pressed, or Esc or Backspace on the empty field, it goes.
    let project = st
        .context()
        .filter(|_| st.dmenu.is_none() && st.asking().is_none())
        .map(|c| {
            chip(s, &c.name, None, None, false)
                .key("context")
                .on_press(send(msg(Message::DropContext)))
        });
    let mut head = ui::stack(Space::None)
        .w_full()
        .inset(Space::Related, Space::None)
        .child(
            ui::row(Space::Related)
                .w_full()
                .tall(Height::Header)
                .inset(Space::Inset, Space::None)
                .center_cross()
                .child(el().grow().child(field.key("field")))
                .children(project),
        );
    // Asked for a pane's text: its one row, no chips (they would count other things).
    if st.dmenu.is_none() && st.asking().is_none() {
        // Under the menu, the scope of the query it was opened on.
        let now = scope::mode(st.scope(), saved.unwrap_or(&st.query).trim()).0;
        let counts = scope::counts(st, &live);
        head = head.child(
            ui::row(Space::Related)
                .w_full()
                .tall(Height::Row)
                .inset(Space::Inset, Space::None)
                .center_cross()
                .children(counts.into_iter().map(|(sc, n)| {
                    chip(s, sc.name(), sc.prefix(), n, sc == now)
                        .key(sc.name())
                        .on_press(send(msg(Message::Scope(sc))))
                })),
        );
    }
    let body = if let Some(p) = st.look().and_then(super::super::quicklook::Look::shown) {
        // Quick Look in the body's place, the query and the chips kept.
        el().w_full()
            .h(BODY_H)
            .inset(Space::Related, Space::Related)
            .child(super::super::quicklook::view(s, p, LOOK_W, LOOK_H, &theme::mono()).key("look"))
    } else {
        let needle = needle_of(st);
        let column = results_column(st, &live, cx, &list, on, &needle, msg);
        let detail = super::detail::view(st, &live, cx, on.and_then(|i| list.get(i)), msg);
        ui::row(Space::None)
            .w_full()
            .h(BODY_H)
            .child(column)
            .child(k::rule_down(s))
            .child(detail)
    };
    let surface = ui::stack(Space::None)
        .wide(Width::Wide)
        .child(head)
        .child(k::rule(s))
        .child(body.key("body"));
    let mut root = el()
        .wide(Width::Wide)
        .shaped(Shape::Of(Surface::Sheet))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(surface);
    if menu {
        // On no row: the window it opened over's (`update::over_menu`), placed at the top.
        let i = on.unwrap_or(super::actions::NO_ROW);
        let chips = if st.dmenu.is_none() {
            Height::Row.px()
        } else {
            Space::None.px()
        };
        let top = Height::Header.px() + chips + tok::HAIR;
        root = root.child(
            el().layer()
                .child(action_menu(st, &live, s, &list, i, top, msg)),
        );
    }
    root
}

/// A scope's chip: its name, the character that picks it typed first drawn faint after it
/// ("Clipboard :": the prefix taught by being shown, no hint text, DESIGN-v2 §11 rule 5), and
/// how many it holds for what is typed; the chosen one `Kind::Chosen`'s neutral fill, never the
/// accent. Also a clip's pastes under the detail's "Paste as".
pub(super) fn chip(
    s: crate::theme::Scheme,
    name: &str,
    mark: Option<char>,
    count: Option<usize>,
    chosen: bool,
) -> crate::ui::core::View {
    ui::chip(s, name, mark, count, chosen)
}

/// One line of the results' column: a section's heading, a row (its index in the list), or
/// a line of the emoji grid (its cells, `from..to` in the list).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Line {
    Heading(scope::Section),
    Row(usize),
    Cells(usize, usize),
}

impl Line {
    fn height(self) -> f32 {
        match self {
            Line::Heading(_) => HEADING,
            Line::Row(_) => Height::Row.px(),
            Line::Cells(..) => super::emoji::CELL + super::emoji::CELL_GAP,
        }
    }
}

/// The query the rows shown were found for: under the action menu, the one it was opened on.
fn shown_query(st: &State) -> &str {
    st.actions().map_or(st.query.as_str(), |(_, q, _)| q)
}

/// The section each row the list shows sits under (`scope::sections`).
fn sections(st: &State, live: &Live, list: &[Entry<'_>]) -> Vec<scope::Section> {
    scope::sections(st, live, shown_query(st), list)
}

/// The lines of `list` from the column's top (its padding included), each with its top: a
/// heading over each section (`sections`, one a row; none for a script's lines), then its
/// rows, or in the emoji grid its cells `emoji::COLUMNS` to a line.
pub(super) fn lines(
    list: &[Entry<'_>],
    sections: &[scope::Section],
    needle: &str,
    grid: bool,
) -> Vec<(f32, Line)> {
    let mut out: Vec<(f32, Line)> = Vec::new();
    let mut y = TOP;
    let mut push = |l: Line, out: &mut Vec<(f32, Line)>| {
        out.push((y, l));
        y += l.height();
    };
    let mut last: Option<scope::Section> = None;
    let mut run: Option<usize> = None;
    for ((i, e), &section) in list.iter().enumerate().zip(sections) {
        let new = last != Some(section);
        let cell = grid && matches!(e, Entry::Emoji(..));
        if let Some(from) = run
            && (new || !cell || i - from == super::emoji::COLUMNS)
        {
            push(Line::Cells(from, i), &mut out);
            run = None;
        }
        if new {
            last = Some(section);
            if section.heading(needle).is_some() {
                push(Line::Heading(section), &mut out);
            }
        }
        if cell {
            run.get_or_insert(i);
        } else {
            push(Line::Row(i), &mut out);
        }
    }
    if let Some(from) = run {
        push(Line::Cells(from, list.len()), &mut out);
    }
    out
}

/// The height of `lines`, its foot included.
fn content_height(lines: &[(f32, Line)]) -> f32 {
    lines.last().map_or(0.0, |(y, l)| y + l.height() + FOOT)
}

/// Whether the column shows the emoji grid: the Emoji scope (under the action menu, the scope
/// of the query it was opened on).
pub(super) fn grid_shown(st: &State) -> bool {
    st.dmenu.is_none() && scope::mode(st.scope(), shown_query(st).trim()).0 == Scope::Emoji
}

/// Whether the keys move in the emoji grid (no menu over it).
pub(super) fn grid(st: &State) -> bool {
    st.actions().is_none() && grid_shown(st)
}

/// The needle the headings are made for (the fallbacks' heading names what is typed) and what
/// a row's title marks.
fn needle_of(st: &State) -> String {
    scope::mode(st.scope(), shown_query(st).trim())
        .1
        .trim()
        .to_string()
}

/// The lines of what the column shows now (`lines`).
fn lines_of(st: &State, live: &Live, list: &[Entry<'_>], grid: bool) -> Vec<(f32, Line)> {
    lines(list, &sections(st, live, list), &needle_of(st), grid)
}

/// How far the column can be scrolled for what it shows now.
pub(super) fn max_scroll(st: &State, live: &Live) -> f32 {
    let list = rows(st, live);
    (content_height(&lines_of(st, live, &list, grid_shown(st))) - BODY_H).max(0.0)
}

/// The rows of `list` (`rows`) the column shows at its scroll: what `results_column` builds.
pub(super) fn in_view(st: &State, live: &Live, list: &[Entry<'_>]) -> Vec<usize> {
    let lines = lines_of(st, live, list, grid_shown(st));
    let scroll = st
        .scroll
        .clamp(0.0, (content_height(&lines) - BODY_H).max(0.0));
    lines
        .iter()
        .filter(|(y, l)| y + l.height() > scroll && *y < scroll + BODY_H)
        .flat_map(|(_, l)| match *l {
            Line::Row(i) => i..i + 1,
            Line::Cells(from, to) => from..to,
            Line::Heading(_) => 0..0,
        })
        .collect()
}

/// Rows a page key moves (the column's height in rows, one kept).
pub(super) fn page_rows() -> usize {
    (BODY_H / Height::Row.px()) as usize - 1
}

/// The column scrolled just enough to show the lit row (or cell), and its section's heading
/// when it is the section's first: by the keys, never by the pointer.
pub(super) fn settle(st: &mut State, live: &Live) {
    let list = rows(st, live);
    let Some(at) = lit(st, list.len()) else {
        return;
    };
    let lines = lines_of(st, live, &list, grid_shown(st));
    let Some(n) = lines.iter().position(|(_, l)| holds(*l, at)) else {
        return;
    };
    let (y, l) = lines[n];
    let top = match n.checked_sub(1).map(|p| lines[p]) {
        Some((hy, Line::Heading(_))) => hy,
        _ => y,
    };
    let bottom = y + l.height();
    let max = (content_height(&lines) - BODY_H).max(0.0);
    let mut scroll = st.scroll;
    if top - TOP < scroll {
        scroll = top - TOP;
    } else if bottom + FOOT > scroll + BODY_H {
        scroll = bottom + FOOT - BODY_H;
    }
    st.scroll = scroll.clamp(0.0, max);
}

/// Whether line `l` shows row `i` (its own line, or the grid's line it is a cell of).
fn holds(l: Line, i: usize) -> bool {
    match l {
        Line::Row(n) => n == i,
        Line::Cells(from, to) => (from..to).contains(&i),
        Line::Heading(_) => false,
    }
}

/// Where a key moves in the emoji grid from the lit cell: Up and Down to the cell above or
/// below as drawn (the nearest in a shorter line), Left and Right along the list, Page Up and
/// Page Down to the previous and next group's first. None: nowhere.
pub(super) fn grid_step(st: &State, live: &Live, k: crate::panels::Key) -> Option<usize> {
    use crate::panels::Key;
    let list = rows(st, live);
    let n = list.len();
    if n == 0 {
        return None;
    }
    if !shown(st) {
        return Some(0);
    }
    let at = st.selected.min(n - 1);
    let sections = sections(st, live, &list);
    let cells: Vec<(usize, usize)> = lines(&list, &sections, &needle_of(st), true)
        .into_iter()
        .filter_map(|(_, l)| match l {
            Line::Cells(a, b) => Some((a, b)),
            _ => None,
        })
        .collect();
    let line = cells.iter().position(|(a, b)| (*a..*b).contains(&at))?;
    let col = at - cells[line].0;
    let starts: Vec<usize> = (0..n)
        .filter(|&i| i == 0 || sections[i] != sections[i - 1])
        .collect();
    match k {
        Key::Left => at.checked_sub(1),
        Key::Right => (at + 1 < n).then_some(at + 1),
        Key::Up => line
            .checked_sub(1)
            .map(|l| (cells[l].0 + col).min(cells[l].1 - 1)),
        Key::Down => cells.get(line + 1).map(|(a, b)| (a + col).min(b - 1)),
        Key::PageDown => starts.iter().copied().find(|&s| s > at),
        Key::PageUp => starts.iter().rev().copied().find(|&s| s < at),
        _ => None,
    }
}

/// The results' column: each section's heading over its rows, the lit row in the keyboard's
/// look (under the menu, the chosen look: the keyboard is in the menu). Only the lines in view
/// are built (a history of thousands of entries costs a page), placed by their own top less
/// the column's scroll; the wheel scrolls it, the keys keep the lit row in view (`settle`).
#[expect(
    clippy::disallowed_methods,
    reason = "the column is LIST_W by BODY_H, its rows ROW_W, placed at their own tops; the scroll bar a TRACK_H line"
)]
fn results_column(
    st: &State,
    live: &Live,
    cx: &Cx<'_>,
    list: &[Entry<'_>],
    on: Option<usize>,
    needle: &str,
    msg: impl Fn(Message) -> crate::panels::Message + Copy + 'static,
) -> crate::ui::core::View {
    let s = cx.scheme;
    let menu = st.actions().is_some();
    let grid = grid_shown(st);
    let lines = lines(list, &sections(st, live, list), needle, grid);
    let height = content_height(&lines);
    let max = (height - BODY_H).max(0.0);
    let scroll = st.scroll.clamp(0.0, max);
    // A marked row (`many`) in the kit's chosen look, the keyboard's place over it.
    let marked = super::many::flags(st, list);
    let lit_as = |i: usize| match on {
        Some(n) if n == i && menu => Lit::Chosen,
        Some(n) if n == i => Lit::Keyboard,
        _ if marked.get(i).copied().unwrap_or(false) => Lit::Chosen,
        _ => Lit::Rest,
    };
    let wire = |r: crate::ui::core::View, i: usize| {
        // Under the menu a press on the results puts it away (their rows are not what the
        // keys move in then).
        if menu {
            r.on_press(send(msg(Message::Back)))
        } else {
            r.on_pointed(send(msg(Message::Hover(i))))
                .on_press(send(msg(Message::Launch(i))))
                .on_right_press(send(msg(Message::Actions(Some(i)))))
        }
    };
    let mut items: Vec<crate::ui::core::View> = Vec::new();
    for (y, l) in lines
        .iter()
        .filter(|(y, l)| y + l.height() > scroll && *y < scroll + BODY_H)
    {
        // A row is keyed by what it shows, not only by its place: one showing another thing
        // (the query changed, new results came) is a new element, so the pointer's next move
        // inside it selects it (`Ui::arrived`'s `told` is by element).
        let (line, key) = match *l {
            // Over the grid at its cells' side, else at the rows' titles.
            Line::Heading(section) => {
                match super::search::key_heading(st, section).or_else(|| section.heading(needle)) {
                    Some(h) => (
                        heading(s, &h, if grid { Space::Inset.px() } else { TITLE_X }),
                        format!("head{section:?}"),
                    ),
                    None => continue,
                }
            }
            Line::Row(i) => {
                let Some(e) = list.get(i) else { continue };
                let words = describe(e, st, live, cx);
                let key = format!("row{i}-{:x}", shown_as(&words));
                let r = result(st, cx, e, words, i, needle, lit_as(i));
                (wire(r, i), key)
            }
            Line::Cells(from, to) => (
                ui::row(Space::Tight)
                    .w_full()
                    .tall(Height::Row2)
                    .children((from..to).filter_map(|i| {
                        let Entry::Emoji(e, ..) = list.get(i)? else {
                            return None;
                        };
                        Some(wire(cell(s, e, lit_as(i)), i).key(format!("cell{e}")))
                    })),
                format!("cells{from}"),
            ),
        };
        items.push(
            el().key(key)
                .layer()
                .w(ROW_W)
                .at(ROW_X, y - scroll)
                .child(line),
        );
    }
    // A long list: where it is, at the column's right edge, dragged along (not under the
    // menu: the list holds still while a menu is open, as a context menu's does).
    if max > 0.0 {
        let thumb = (BODY_H * BODY_H / height).max(Height::Row.px());
        let at = (BODY_H - thumb) * (scroll / max);
        let bar = el()
            .key("bar")
            .layer()
            .w(ROW_X)
            .h(BODY_H)
            .at(LIST_W - ROW_X, Space::None.px())
            .child(
                el().w(tok::TRACK_H)
                    .h(thumb)
                    .at((ROW_X - tok::TRACK_H) / 2.0, at)
                    .shaped(Shape::Pill)
                    .fill(rgba(s.ink.scale_alpha(tok::OUTLINE))),
            );
        items.push(if menu {
            bar
        } else {
            bar.drag_down().on_drag(move |o: &mut k::Outbox, f| {
                o.messages.push(msg(Message::ScrollTo(f)));
            })
        });
    }
    let column = el().key("rows").w(LIST_W).h(BODY_H).clip().children(items);
    // Under the menu the wheel does nothing (macOS's and Windows' context menus hold the list
    // still), so the menu never leaves the row it is under.
    if menu {
        return column;
    }
    column
        .on_scroll(move |o: &mut k::Outbox, w| {
            o.messages.push(msg(Message::Scroll(match w {
                kestrel_ui::Wheel::Lines(y) => y * Height::Row.px() * 1.5,
                kestrel_ui::Wheel::Pixels(y) => y,
            })));
        })
        .on_leave(send(msg(Message::LeaveRows)))
}

/// What a row shows, as one number for its key (`results_column`, `action_menu`).
fn shown_as(words: &impl std::hash::Hash) -> u64 {
    use std::hash::Hasher;
    let mut h = std::hash::DefaultHasher::new();
    words.hash(&mut h);
    h.finish()
}

/// One emoji in the grid, lit as the keyboard's or the pointer's.
fn cell(s: crate::theme::Scheme, e: &str, lit_as: Lit) -> crate::ui::core::View {
    let side = super::emoji::CELL;
    k::hairline(
        s,
        super::emoji::picture(s, e, super::emoji::GLYPH, side),
        lit_as,
    )
}

/// A section's heading: its `Label` name sitting on the rows under it, starting `x` in.
#[expect(
    clippy::disallowed_methods,
    reason = "a heading starts at the rows' titles (TITLE_X), or at the grid's cells"
)]
fn heading(s: crate::theme::Scheme, name: &str, x: f32) -> crate::ui::core::View {
    col()
        .w_full()
        .tall(Height::Control)
        .pad(x, Space::None.px(), Space::Inset.px(), Space::Tight.px())
        .end()
        .child(ui::text_cut(s, name, Role::Label, Ink::Secondary))
}

/// One result: its mark, its title (what was typed in it set heavier), the line beside it
/// (a place in machine text, cut in the middle), its Alt+N keycap. A copied picture shows
/// itself in its title's place (C7). Asked to act ("End Firefox?"): its mark in `bad`, its
/// words in ink (DESIGN-SYSTEM §3.4). `words`: its title and line, as `describe` says them.
fn result(
    st: &State,
    cx: &Cx<'_>,
    e: &Entry<'_>,
    (title, sub): (String, String),
    i: usize,
    needle: &str,
    lit_as: Lit,
) -> crate::ui::core::View {
    let s = cx.scheme;
    let place = is_place(e);
    // The line beside the title takes what the title leaves, at least about half the room
    // (a short title, "kestrel", leaves its place whole: it was cut to half the row whatever
    // the title took, "/…/u/Projects/kestrel" beside its siblings' whole paths: shot sweep
    // 2026-12-17).
    let title_w = kestrel_scene::text::measure(&theme::text::run(
        title.as_str(),
        Role::Body.size(),
        Role::Body.weight(),
    ))
    .0;
    let beside_room = (TITLE_ROOM - title_w - Space::Related.px()).max(TITLE_ROOM * BESIDE);
    let sub = if place {
        fmt::middle_machine(&sub, Machine::Caption, beside_room)
    } else {
        sub
    };
    let sub_w = if sub.is_empty() {
        Space::None.px()
    } else {
        let mut run = theme::text::run(sub.as_str(), Role::Caption.size(), Role::Caption.weight());
        if place {
            run.family = Some(theme::mono());
        }
        kestrel_scene::text::measure(&run).0.min(beside_room) + Space::Related.px()
    };
    let words = match e {
        Entry::Clip(c) if c.is_image() => clip_picture_of(c),
        _ => None,
    }
    .unwrap_or_else(|| {
        let title = ui::fit(&title, Role::Body.size(), TITLE_ROOM - sub_w);
        emphasised(s, &title, needle)
    });
    let mut line = ui::row(Space::Related)
        .grow()
        .center_cross()
        .clip()
        .child(words);
    if !sub.is_empty() {
        let beside = if place {
            ui::machine_cut(s, sub, Machine::Caption, Ink::Secondary)
        } else {
            ui::text_cut(s, sub, Role::Caption, Ink::Secondary)
        };
        line = line.child(el().grow().child(beside));
    }
    let r = ui::row(Space::Inset)
        .w_full()
        .tall(Height::Row)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .child(lead(e, st, cx, armed(st, e)))
        .child(line)
        // Alt+N runs the row of that number; hidden while a menu is open over the rows (its
        // own keys are the ones that work then, never two key sets at once: §11 rule 4).
        .children(
            st.actions()
                .is_none()
                .then(|| row_keys(st, s, e, i))
                .flatten(),
        );
    k::hairline(s, r, lit_as)
}

/// A copied picture, whole, as made for the results (`clip_picture`); none until it is made.
#[expect(
    clippy::disallowed_methods,
    reason = "a copied picture is shown whole, at the size it was made"
)]
fn clip_picture_of(c: &Clip) -> Option<crate::ui::core::View> {
    let (w, h, _) = clip_picture();
    let (pic, pw, ph) = ui::fitted_file_ready(c.thumb.as_ref()?, w, h)??;
    Some(kestrel_ui::image(pic).size(pw, ph))
}

/// One line with where `needle` shows in it (case aside) set `BodyStrong`: what a search
/// matched, read at a glance (Raycast's and Linear's results). `line` already fits its place
/// (`ui::fit`): its parts are separate runs, so it is not cut here.
fn emphasised(s: crate::theme::Scheme, line: &str, needle: &str) -> crate::ui::core::View {
    let mut parts: Vec<(&str, bool)> = Vec::new();
    let mut at = 0;
    while let Some(r) = crate::ui::find_folded(line, needle, at) {
        if r.start > at {
            parts.push((&line[at..r.start], false));
        }
        parts.push((&line[r.clone()], true));
        at = r.end;
    }
    if at < line.len() {
        parts.push((&line[at..], false));
    }
    ui::row(Space::None)
        .center_cross()
        .children(parts.into_iter().map(|(t, hit)| {
            let role = if hit { Role::BodyStrong } else { Role::Body };
            ui::text(s, t, role, Ink::Primary)
        }))
}

/// A row's keys at its right: its own Hyprland shortcut when the user has one (U1), else Alt and its
/// number for the first nine.
fn row_keys(
    st: &State,
    s: crate::theme::Scheme,
    e: &Entry<'_>,
    i: usize,
) -> Option<crate::ui::core::View> {
    // A shortcut's own keys (the Shortcuts scope).
    if let Entry::Key(b, _) = e {
        let keys: Vec<&str> = b.keys.iter().map(String::as_str).collect();
        return Some(k::keycaps(s, &keys));
    }
    if let Some(keys) = super::shortcuts::of(e, &st.binds) {
        let keys: Vec<&str> = keys.iter().map(String::as_str).collect();
        return Some(k::keycaps(s, &keys));
    }
    (i < 9).then(|| k::keycaps(s, &["Alt", &(i + 1).to_string()]))
}

/// Whether a thing's line under or beside its name (`describe`'s) is a place: machine text,
/// cut in the middle. The one rule for it, in the results and the detail alike.
pub(super) fn is_place(e: &Entry<'_>) -> bool {
    matches!(
        e,
        Entry::File(..) | Entry::Dev(dev::Row::Project(_) | dev::Row::Zed(_))
    )
}

/// Whether a row asks before it acts and is asked now ("End Firefox?", "Restart?").
fn armed(st: &State, e: &Entry<'_>) -> bool {
    super::arm::asked(st, e)
}

/// A row's mark, one lead slot (`Well::Small`) for every row: an app's own picture (a window's
/// app's), an emoji, else its glyph on its well; asked to act, the well's glyph in `bad`.
#[expect(clippy::disallowed_methods, reason = "a picture fills its mark's well")]
pub(super) fn lead(e: &Entry<'_>, st: &State, cx: &Cx<'_>, red: bool) -> crate::ui::core::View {
    let s = cx.scheme;
    let px = Well::Small.px();
    let picture = |p: Option<ui::Picture>| p.map(|p| kestrel_ui::image(p).size(px, px));
    let found = match e {
        Entry::App(a) => picture(icons::lookup(&a.icon).and_then(|p| ui::sharp_file(&p, px))),
        Entry::AppAction(a, act) => picture(
            [act.icon.as_str(), a.icon.as_str()]
                .into_iter()
                .filter(|i| !i.is_empty())
                .find_map(icons::lookup)
                .and_then(|p| ui::sharp_file(&p, px)),
        ),
        Entry::Window(w) | Entry::Back(w) => picture(k::app_icon_picture(&w.class, px)),
        Entry::Emoji(e, _, _) => Some(super::emoji::picture(s, e, Role::Title.icon(), px)),
        Entry::Dev(dev::Row::Zed(_)) => picture(dev::zed_picture(st, px)),
        _ => None,
    };
    found.unwrap_or_else(|| {
        // Armed, the error's mark; a port the network can reach, the warning's (as the bar's
        // running chip).
        let m = match e {
            _ if red => Mark::Bad,
            Entry::Port(p) if p.exposed => Mark::Warn,
            _ => Mark::Off,
        };
        // A switch as its Desk tile draws it now (the bars Wi-Fi hears, Bluetooth with a
        // device connected), as its second line says the tile's state.
        let glyph = match e {
            Entry::Switch(w) => w.icon_now(cx),
            _ => super::actions::glyph(e),
        };
        ui::mark(s, glyph, Well::Small, m)
    })
}

/// A row's title and the line beside it.
pub(super) fn describe(e: &Entry<'_>, st: &State, live: &Live, cx: &Cx<'_>) -> (String, String) {
    match e {
        Entry::Key(b, _) => (b.what.clone(), String::new()),
        Entry::App(a) => (a.name.clone(), String::new()),
        Entry::Window(w) => (w.title.clone(), window_place(w)),
        Entry::AppAction(a, act) => (act.name.clone(), a.name.clone()),
        Entry::WindowDo(w, d) => (
            match super::arm::question(e) {
                Some(q) if armed(st, e) => q,
                _ => d.title(w),
            },
            d.note(w, &live.places.workspaces),
        ),
        Entry::Calc(a) => (a.text.clone(), a.note.clone()),
        Entry::Agent(p, None) => ("New Claude session".into(), p.name.clone()),
        Entry::Agent(p, Some((_, title))) => {
            (format!("Resume \u{201c}{title}\u{201d}"), p.name.clone())
        }
        Entry::Dev(r) => dev::words(r),
        Entry::Line(l) => (ui::ellipsize(l, 200), String::new()),
        Entry::Snippet(sn, args) => (
            if args.is_empty() {
                sn.name.clone()
            } else {
                format!("{} \u{b7} {args}", sn.name)
            },
            ui::ellipsize(&sn.text.raw().replace('\n', " "), 200),
        ),
        Entry::Emoji(_, n, _) => (n.to_string(), String::new()),
        Entry::EmojiCopy(_) => ("Copy".into(), String::new()),
        Entry::Verb(v) => (v.title.into(), "Command".into()),
        Entry::AppNew(a) => ("New window".into(), a.name.clone()),
        Entry::FileDo(..) | Entry::OpenWith(..) => {
            (super::actions::label(e, st, live), String::new())
        }
        // Which pane: two sessions in one folder have one name.
        Entry::SendTo(_, a) => (super::actions::label(e, st, live), a.detail.clone()),
        Entry::Many(_) => (super::actions::label(e, st, live), String::new()),
        // Its pane's name beside it.
        Entry::Pane(p, _) => (
            super::actions::label(e, st, live),
            p.titles.first().cloned().unwrap_or_default(),
        ),
        Entry::Back(w) => (
            format!(
                "Back to {}",
                if w.title.is_empty() {
                    &w.class
                } else {
                    &w.title
                }
            ),
            window_place(w),
        ),
        Entry::Stack(n) => (
            "Paste the next".into(),
            match n {
                1 => "1 left in the paste stack".into(),
                n => format!("{n} left in the paste stack"),
            },
        ),
        Entry::Selection(t) => (
            ui::ellipsize(&t.split_whitespace().collect::<Vec<_>>().join(" "), 200),
            super::search::selection_default(t, live),
        ),
        Entry::Thing(t) => (ui::ellipsize(&t.text(), 200), t.note()),
        Entry::ThingDo(..) | Entry::AppDo(..) => {
            (super::actions::label(e, st, live), String::new())
        }
        Entry::Port(p) => (p.port.to_string(), super::running::port_line(p)),
        Entry::PortDo(p, d) => (d.title(p, armed(st, e)), String::new()),
        Entry::Container(c) => (
            match super::arm::question(e) {
                Some(q) if armed(st, e) => q,
                _ => c.name.clone(),
            },
            if st.container_busy.as_deref() == Some(c.id.as_str()) {
                "Under way\u{2026}".into()
            } else {
                super::running::container_line(c)
            },
        ),
        Entry::ContainerDo(_, d) => (
            match super::arm::question(e) {
                Some(q) if armed(st, e) => q,
                _ => d.title(),
            },
            String::new(),
        ),
        Entry::Quicklink(l, args) => (
            if args.is_empty() {
                l.name.clone()
            } else {
                format!("{} \u{b7} {args}", l.name)
            },
            ui::ellipsize(l.url.raw(), 200),
        ),
        Entry::Files(t) => (
            format!("Search files for \u{201c}{t}\u{201d}"),
            "Files".into(),
        ),
        Entry::Web(t) => (
            format!("Search the web for \u{201c}{t}\u{201d}"),
            "DuckDuckGo".into(),
        ),
        // `/` itself has no name: shown as it is.
        Entry::File(p, _) => (
            p.file_name().map_or_else(
                || p.display().to_string(),
                |n| n.to_string_lossy().into_owned(),
            ),
            p.parent().map(ui::home_path).unwrap_or_default(),
        ),
        Entry::Process(p) => (
            if armed(st, e) {
                format!("End {}?", p.name)
            } else {
                p.name.clone()
            },
            super::running::process_line(p),
        ),
        Entry::ProcessEnds(p) => ("Tell me when it ends".into(), p.name.clone()),
        // A picture, described as the clipboard describes it ("PNG · 562 × 850 · 254 kB"), and
        // where it was copied ("kitty"). Queued to paste: its place in the stack beside it.
        Entry::Clip(c) => {
            let from = super::clips::source(c);
            let (title, info) = if c.is_image() {
                let info = c.image_info();
                (
                    "Image".to_string(),
                    match from {
                        Some(f) => format!("{f} \u{b7} {info}"),
                        None => info,
                    },
                )
            } else {
                (ui::ellipsize(&c.preview, 200), from.unwrap_or_default())
            };
            match live.paste_stack.place(c.entry.id) {
                Some(n) if info.is_empty() => (title, format!("Paste stack {n}")),
                Some(n) => (title, format!("{info} \u{b7} paste stack {n}")),
                None => (title, info),
            }
        }
        Entry::ClipDo(..) => (super::actions::label(e, st, live), String::new()),
        // What it becomes, from its start (a whole selection is not transformed per frame).
        Entry::Transform(t, text) => {
            let start: String = text.chars().take(200).collect();
            let shown = match t {
                crate::paste::Transform::Json => String::new(),
                t => crate::paste::text(*t, &start).unwrap_or_default(),
            };
            (
                t.copy_title().into(),
                ui::ellipsize(&shown.split_whitespace().collect::<Vec<_>>().join(" "), 200),
            )
        }
        Entry::Failed(why) => (why.to_string(), String::new()),
        Entry::Run(c) => (c.clone(), "Run".into()),
        Entry::Setting(p) => (p.name().to_string(), "Settings".into()),
        Entry::Switch(w) => (w.name().to_string(), w.status(cx)),
        Entry::Clock(a) => clock_row(a, cx),
        Entry::Command(c) => (
            match c.confirm() {
                Some(q) if armed(st, e) => q.to_string(),
                _ => c.title(),
            },
            c.kind().to_string(),
        ),
    }
}

/// The action menu, anchored under row `i` of the results (over it when there is no room
/// below), its right edge at the rows': the thing's name and "›" on top, then the field typing
/// narrows it in (INVENTION §4.3's crumb), then its actions with their keys, a rule between
/// the default and the rest.
#[expect(
    clippy::disallowed_methods,
    reason = "the menu is the Menu width, under its row"
)]
fn action_menu(
    st: &State,
    live: &Live,
    s: crate::theme::Scheme,
    list: &[Entry<'_>],
    i: usize,
    top: f32,
    msg: impl Fn(Message) -> crate::panels::Message + Copy + 'static,
) -> crate::ui::core::View {
    let acts = entries(st, live);
    // The marked rows' menu is headed by what they are ("4 windows").
    let marks = matches!(st.actions(), Some((Target::Marked, ..)))
        .then(|| super::many::summary(&super::many::marked(st, live)).0);
    let name = marks
        .or_else(|| {
            list.get(i).map(|e| match e {
                Entry::App(a) => a.name.clone(),
                Entry::Window(w) => apps::name_for_class(&w.class),
                Entry::Dev(r) => r.title(),
                // The thing's own name, never its default action's ("Paste" headed a clip's menu).
                Entry::Clip(c) if c.is_image() => "Image".into(),
                Entry::Clip(c) => c.preview.split_whitespace().collect::<Vec<_>>().join(" "),
                Entry::File(p, _) => p
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                Entry::Emoji(_, n, _) => (*n).to_string(),
                Entry::Port(p) => format!("Port {}", p.port),
                Entry::Container(c) => c.name.clone(),
                Entry::Selection(_) => "Selection".into(),
                Entry::Stack(_) => "Paste stack".into(),
                Entry::Thing(t) => t.text(),
                e => super::actions::label(e, st, live),
            })
        })
        .or_else(|| match st.actions() {
            Some((Target::Window(a), ..)) => live
                .windows
                .iter()
                .find(|w| w.address == *a)
                .map(|w| apps::name_for_class(&w.class)),
            _ => None,
        })
        .unwrap_or_default();
    // The crumb takes at most half the line; the field the rest.
    let name = ui::fit(&name, Role::Body.size(), MENU_W / 2.0);
    let filter = kestrel_ui::field(
        &st.query,
        theme::text::run("", Role::Body.size(), Role::Body.weight()),
        "",
        kestrel_ui::FieldLook {
            text: rgba(Ink::Primary.color(s)),
            placeholder: rgba(Ink::Tertiary.color(s)),
            caret: rgba(Ink::Primary.color(s)),
            selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
        },
        move |o: &mut crate::ui::core::Outbox, q| o.messages.push(msg(Message::Query(q))),
    )
    .on_submit(send(msg(Message::Submit)))
    .focus_on_arrival()
    .key("menu-filter");
    let head = ui::row(Space::Related)
        .w_full()
        .tall(Height::Control)
        .inset(Space::Related, Space::None)
        .center_cross()
        .child(ui::text(s, name, Role::Body, Ink::Secondary))
        .child(ui::text(s, "\u{203a}", Role::Body, Ink::Tertiary))
        .child(el().grow().child(filter));
    let mut items = vec![head];
    let at = st.selected.min(acts.len().saturating_sub(1));
    for (n, a) in acts.iter().enumerate() {
        if n == 1 {
            items.push(
                el().w_full()
                    .inset(Space::Related, Space::Tight)
                    .child(k::rule(s)),
            );
        }
        let lit_as = if n == at { Lit::Keyboard } else { Lit::Rest };
        let keys = super::actions::keys(n, a, &st.binds);
        let words = super::actions::label(a, st, live);
        items.push(
            k::act_row_with(
                s,
                super::actions::glyph(a),
                &words,
                &keys,
                armed(st, a),
                super::actions::destructive(a),
                lit_as,
            )
            .key(format!("act{n}-{:x}", shown_as(&words)))
            .on_pointed(send(msg(Message::Hover(n))))
            .on_press(send(msg(Message::Launch(n)))),
        );
    }
    let rule = if acts.len() > 1 {
        tok::HAIR + 2.0 * Space::Tight.px()
    } else {
        Space::None.px()
    };
    let height = Height::Control.px() * (acts.len() + 1) as f32 + rule + 2.0 * ROW_X;
    // The row's place in the column as drawn: its line's top less the column's scroll.
    let lines = lines_of(st, live, list, grid_shown(st));
    let scroll = st
        .scroll
        .clamp(0.0, (content_height(&lines) - BODY_H).max(0.0));
    let (row_top, row_h) = lines
        .iter()
        .find(|(_, l)| holds(*l, i))
        .map_or((TOP, Height::Row.px()), |(y, l)| (y - scroll, l.height()));
    let below = top + row_top + row_h + Space::Tight.px();
    let y = if below + height <= top + BODY_H - ROW_X {
        below
    } else {
        top + row_top - Space::Tight.px() - height
    };
    // A guard: the menu stays on the sheet whatever the row's place (the list holds still
    // under it, so its row never scrolls away).
    let y = y.clamp(ROW_X, (top + BODY_H - ROW_X - height).max(ROW_X));
    ui::stack(Space::None)
        .key("menu")
        .w(MENU_W)
        .inset(Space::Related, Space::Related)
        .shaped(Shape::Of(Surface::Sheet))
        .fill(rgba(s.menu()))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .children(items)
        // A press on its own padding stays with it (not the results under it).
        .on_press(|_: &mut crate::ui::core::Outbox| {})
        .at(LIST_W - ROW_X - MENU_W, y)
}

/// A window row's second line: its app and where it is ("Firefox · Workspace 2").
pub(super) fn window_place(w: &crate::services::hyprland::Window) -> String {
    let app = apps::name_for_class(&w.class);
    let place = if w.special.is_empty() {
        format!("Workspace {}", w.workspace)
    } else {
        "Scratchpad".to_string()
    };
    if app.is_empty() {
        place
    } else {
        format!("{app} \u{b7} {place}")
    }
}

/// A timer's, an alarm's or a focus session's title ("Timer 25 min") and when it ends ("Ends at
/// 14:25"; an alarm: today or tomorrow): spans and times as `ui::fmt` writes them, the time in
/// the user's 12 or 24 h.
fn clock_row(a: &crate::clocks::Ask, cx: &Cx<'_>) -> (String, String) {
    use crate::clocks::{Ask, next_at, now_ms};
    let format = cx.config.clock.format;
    let local = |ms: u64| {
        chrono::DateTime::from_timestamp_millis(ms as i64).map(|t| t.with_timezone(&chrono::Local))
    };
    let time = |ms: u64| {
        local(ms)
            .map(|t| fmt::time(&t, format).as_str().to_string())
            .unwrap_or_default()
    };
    let span = |ms: u64| {
        fmt::span(std::time::Duration::from_millis(ms))
            .as_str()
            .to_string()
    };
    let now = now_ms();
    match a {
        Ask::Timer(ms) => (
            format!("Timer {}", span(*ms)),
            format!("Ends at {}", time(now + ms)),
        ),
        Ask::Alarm(h, m) => {
            let at = next_at(*h, *m, now).unwrap_or(now);
            let today = chrono::Local::now().date_naive();
            let day = local(at).map(|t| t.date_naive());
            (
                format!("Alarm {}", time(at)),
                if day == Some(today) {
                    "Today"
                } else {
                    "Tomorrow"
                }
                .into(),
            )
        }
        Ask::Focus(ms) => (
            format!("Focus {}", span(*ms)),
            format!("Notifications held until {}", time(now + ms)),
        ),
        Ask::Cancel(crate::clocks::Which::Focus) => ("End focus".into(), String::new()),
        _ => ("Stopwatch".into(), String::new()),
    }
}
