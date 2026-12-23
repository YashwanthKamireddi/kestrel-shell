//! Settings › Bar: its style, and its layout edited in place: three lanes of modules (a module
//! dragged by its grip, or picked and moved from the keyboard), what can be added to a lane,
//! and the picked module's own options (the workspaces' count among them: a module's option,
//! not the bar's, DESIGN-SYSTEM §12 #9).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::View;
use crate::ui::{Kit, Shape};

/// The bar's three sections as configured (old names already read in today's terms).
pub(super) fn layout(cx: &Cx<'_>) -> [Vec<String>; 3] {
    let b = &cx.config.bar;
    [b.left.clone(), b.center.clone(), b.right.clone()]
}

/// Where `id` is: (section, place).
pub(super) fn find_in(l: &[Vec<String>; 3], id: &str) -> Option<(usize, usize)> {
    l.iter()
        .enumerate()
        .find_map(|(s, list)| list.iter().position(|m| m == id).map(|p| (s, p)))
}

/// The bar's sections, as the editor changes them. Each move gives the new layout, or None
/// when nothing would change (nothing is then written).
pub(super) type Layout = [Vec<String>; 3];

/// `id` one or more places along its section (-1: towards its start, 1: towards its end).
pub(super) fn moved(l: &Layout, id: &str, d: i32) -> Option<Layout> {
    let (sec, at) = find_in(l, id)?;
    let to = usize::try_from(at as i32 + d).ok()?;
    if to >= l[sec].len() || to == at {
        return None;
    }
    let mut l = l.clone();
    l[sec].swap(at, to);
    Some(l)
}

/// `id` into another section, `d` sections over (-1: left, 1: right), at that section's near
/// end (going right: its start; going left: its end).
pub(super) fn to_section(l: &Layout, id: &str, d: i32) -> Option<Layout> {
    let (sec, at) = find_in(l, id)?;
    let to = sec as i32 + d;
    if !(0..3).contains(&to) {
        return None;
    }
    let mut l = l.clone();
    let m = l[sec].remove(at);
    if d > 0 {
        l[to as usize].insert(0, m);
    } else {
        l[to as usize].push(m);
    }
    Some(l)
}

/// `id`, not in the bar yet, added to `lane`'s end (the right side: before Power, its place).
pub(super) fn added(l: &Layout, lane: usize, id: &str) -> Option<Layout> {
    if find_in(l, id).is_some() || lane > 2 {
        return None;
    }
    let mut l = l.clone();
    let at = if lane == 2 {
        l[2].iter().position(|m| m == "power").unwrap_or(l[2].len())
    } else {
        l[lane].len()
    };
    l[lane].insert(at, id.to_string());
    Some(l)
}

/// `id` dragged and let go before place `to` of `lane` (`to` counted with `id` still where it
/// was, as the drop targets are drawn).
pub(super) fn dropped(l: &Layout, id: &str, lane: usize, to: usize) -> Option<Layout> {
    let (sec, from) = find_in(l, id)?;
    // Back where it was: nothing to save.
    if lane > 2 || (sec == lane && (to == from || to == from + 1)) {
        return None;
    }
    let mut l = l.clone();
    l[sec].remove(from);
    let to = if sec == lane && from < to { to - 1 } else { to };
    let to = to.min(l[lane].len());
    l[lane].insert(to, id.to_string());
    Some(l)
}

/// `id` taken out of the bar.
pub(super) fn removed(l: &Layout, id: &str) -> Layout {
    let mut l = l.clone();
    for list in &mut l {
        list.retain(|m| m != id);
    }
    l
}

pub(super) fn save_layout(l: &[Vec<String>; 3]) -> Act<Message> {
    Act::Change(Change::Settings(layout_edits(l)))
}

/// The config.toml edits that write layout `l`.
pub(super) fn layout_edits(l: &[Vec<String>; 3]) -> Vec<config::Edit> {
    ["left", "center", "right"]
        .into_iter()
        .zip(l)
        .map(|(name, list)| config::Edit::new(&["bar"], name, config::list(list)))
        .collect()
}

/// The three lanes' names, left to right.
const LANES: [&str; 3] = ["Left", "Centre", "Right"];

const ADD_TITLES: [&str; 3] = ["Add to the left", "Add to the centre", "Add to the right"];

/// What a bar item is, in a few words: a built-in module's from `modules::MODULES` (one
/// source: this list once fell behind it and called Command, Ports, Coding agents, Containers
/// and Network speed Lua widgets), anything else a Lua widget.
fn describe(id: &str) -> &'static str {
    crate::modules::info(id).map_or("A widget from a Lua script", |m| m.about)
}

// --- The page ----------------------------------------------------------------------------

/// The page: Look (the bar's style: the frame round it is config.toml's), Layout (its Reset
/// beside its name, the three lanes), then what can be added to the lane whose "+" is open,
/// then the picked module's options.
pub(super) fn bar_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group};
    let s = cx.scheme;
    let mut out = Vec::new();
    out.extend(group(
        s,
        Some("Look"),
        super::schema::rows(st, cx, super::BAR_KEYS),
    ));
    if super::view::searching() && !(matches("bar") || matches("layout") || matches("modules")) {
        return out;
    }
    let l = layout(cx);
    // At once, never asked: undone by Ctrl+Z or the island's Undo (`app::undo`).
    let reset = button(s, "Reset", Kind::Ghost, Message::BarReset);
    out.push(
        ui::stack(Space::None)
            .w_full()
            .child(ui::Column::DESK.heading(s, "Layout", Some(reset)))
            .child(
                ui::row(Space::Related)
                    .w_full()
                    .start_cross()
                    .children((0..3).map(|lane| lane_core(st, cx, &l, lane))),
            ),
    );
    if let Some(lane) = st.bar_adding() {
        out.extend(group(s, Some(ADD_TITLES[lane]), missing_core(cx, &l, lane)));
    }
    if let Some(id) = st.bar_pick()
        && let Some(sec) = find_in(&l, id).map(|(sec, _)| sec)
    {
        out.extend(inspector_core(st, cx, &l, id, sec));
    }
    out
}

/// One lane: its name and its "+" over its modules, in a table's edge; the place a dragged
/// module would land marked by a line in ink.
#[expect(
    clippy::disallowed_methods,
    reason = "the drop place's mark is two hairlines tall, a capsule by meaning"
)]
fn lane_core(st: &State, cx: &Cx<'_>, l: &Layout, lane: usize) -> View {
    use super::kit::send;
    use crate::ui::core::{kind, rgba};
    use kestrel_ui::el;
    let s = cx.scheme;
    let target = st.bar_drag().and_then(|(_, to)| to);
    let at = |i: usize| target == Some((lane, i));
    let adding = st.bar_adding() == Some(lane);
    let mark = |show: bool, key: String| {
        let e = el()
            .key(key)
            .w_full()
            .h(2.0 * tok::HAIR)
            .shaped(Shape::Pill);
        if show { e.fill(rgba(s.ink)) } else { e }
    };
    let add = kind(
        ui::row(Space::None)
            .tall(Height::Small)
            .inset(Space::Tight, Space::None)
            .center()
            .shaped(Shape::Sized(Height::Small))
            .child(ui::icon(
                s,
                Icon::Plus,
                Role::Body,
                if adding { Ink::Primary } else { Ink::Secondary },
            )),
        s,
        if adding { Kind::Chosen } else { Kind::Ghost },
    )
    .on_press(send(Message::BarAddOpen((!adding).then_some(lane))));
    let mut c = ui::stack(Space::None).w_full().child(
        ui::row(Space::Related)
            .w_full()
            .tall(Height::Control)
            .inset(Space::Tight, Space::None)
            .center_cross()
            .child(
                el().grow()
                    .child(ui::text_cut(s, LANES[lane], Role::Label, Ink::Secondary)),
            )
            .child(add),
    );
    let list = &l[lane];
    for (i, id) in list.iter().enumerate() {
        c = c.child(mark(at(i), format!("line-{i}")));
        c = c.child(card_core(st, cx, lane, i, id));
    }
    c = c.child(mark(at(list.len()), "line-end".into()));
    // Room under the modules: dropped there, it goes to the lane's end.
    c = c.child(
        el().key("end")
            .w_full()
            .tall(Height::Row)
            .on_hover(send(Message::BarOver(lane, list.len()))),
    );
    el().key(LANES[lane])
        .grow()
        .inset(Space::Tight, Space::Tight)
        .shaped(Shape::Sized(Height::Row))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::RULE)))
        .child(c)
}

/// One module in its lane: its grip, mark and name, its options' and remove buttons; the
/// picked one chosen's fill (the edge is the keyboard's).
fn card_core(st: &State, cx: &Cx<'_>, lane: usize, i: usize, id: &str) -> View {
    use super::kit::{app, glyph_button, send};
    use crate::ui::core::rgba;
    use kestrel_ui::el;
    let s = cx.scheme;
    let info = crate::modules::info(id);
    let name = info.map_or_else(|| format!("{id} (Lua)"), |m| m.name.to_string());
    let moving = st.bar_drag().map(|(d, _)| d) == Some(id);
    let picked = st.bar_pick() == Some(id);
    let ink = if moving { Ink::Tertiary } else { Ink::Primary };
    // The grip: held and moved, the module is dragged; let go, it lands where the lanes mark.
    // The drag starts once (a start each move would forget where the lanes marked).
    let (drag_id, drop, started) = (
        id.to_string(),
        app(Message::BarDrop),
        st.bar_drag().is_some(),
    );
    // Pressed (Enter with the keyboard on it, or a click without a drag), it opens the
    // module's Side and Order: every module can be moved from the keyboard.
    let grip = ui::row(Space::None)
        .tall(Height::Small)
        .center()
        .shaped(Shape::Sized(Height::Small))
        .focus_fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .focus_border(tok::HAIR, rgba(s.ink.scale_alpha(tok::KEY_EDGE)))
        .child(ui::icon(s, Icon::Grip, Role::Caption, Ink::Tertiary))
        .on_press(send(Message::BarPick((!picked).then(|| id.to_string()))))
        .on_drag(move |o, _| {
            if !started {
                o.messages.push(app(Message::BarDrag(drag_id.clone())));
            }
        })
        .on_drag_end(move |o| o.messages.push(drop.clone()));
    let mut r = ui::row(Space::Tight)
        .w_full()
        .tall(Height::Small)
        .center_cross()
        .child(grip)
        .child(ui::icon(
            s,
            info.map_or(Icon::Code, |m| m.icon),
            Role::Body,
            ink,
        ))
        .child(el().grow().child(ui::text_cut(s, name, Role::Body, ink)));
    // Options of its own, or the workspaces' count (`inspector_core`).
    if id == "workspaces" || info.is_some_and(|m| !m.options.is_empty()) {
        r = r.child(glyph_button(
            s,
            Icon::Settings,
            Some(Message::BarPick((!picked).then(|| id.to_string()))),
        ));
    }
    r = r.child(glyph_button(
        s,
        Icon::X,
        Some(Message::BarRemove(id.to_string())),
    ));
    let mut body = el()
        .key(format!("card-{id}"))
        .w_full()
        .shaped(Shape::Sized(Height::Small))
        .child(r);
    if picked {
        body = body.fill(rgba(Kind::Chosen.states(s).rest));
    }
    // While a module is dragged: each one's upper half places it before, its lower half after.
    if st.bar_drag().is_some() {
        body = body.child(
            ui::stack(Space::None)
                .layer()
                .child(
                    el().w_full()
                        .grow()
                        .on_hover(send(Message::BarOver(lane, i))),
                )
                .child(
                    el().w_full()
                        .grow()
                        .on_hover(send(Message::BarOver(lane, i + 1))),
                ),
        );
    }
    body
}

/// The modules not in the bar, to add to `lane`, by name: a press adds one (what one shows is
/// said once it is in, under its options).
fn missing_core(cx: &Cx<'_>, l: &Layout, lane: usize) -> Vec<Option<View>> {
    use super::kit::{line, pressable_row, send};
    use kestrel_ui::el;
    let s = cx.scheme;
    crate::modules::MODULES
        .iter()
        .filter(|m| find_in(l, m.id).is_none())
        .map(|m| {
            Some(
                pressable_row(
                    s,
                    line(Height::Row)
                        .key(m.id)
                        .child(ui::icon(s, m.icon, Role::Body, Ink::Secondary))
                        .child(
                            el().grow()
                                .child(ui::text_cut(s, m.name, Role::Body, Ink::Primary)),
                        )
                        .child(ui::icon(s, Icon::Plus, Role::Caption, Ink::Tertiary)),
                )
                .on_press(send(Message::BarAddTo(lane, m.id.to_string()))),
            )
        })
        .collect()
}

/// The picked module: what it shows, where it goes (its side and its place there, one row),
/// and its own options.
fn inspector_core(st: &State, cx: &Cx<'_>, l: &Layout, id: &str, sec: usize) -> Option<View> {
    use super::kit::{glyph_button, group, row_of, segments, switch};
    use kestrel_ui::el;
    let s = cx.scheme;
    let info = crate::modules::info(id);
    let title: &'static str = info.map_or("Lua widget", |m| m.name);
    let at = l[sec].iter().position(|m| m == id).unwrap_or(0);
    let len = l[sec].len();
    let side = |name: &'static str, to: usize| {
        (
            name,
            sec == to,
            Message::BarSection(id.to_string(), to as i32 - sec as i32),
        )
    };
    let place = segments(s, &[side("Left", 0), side("Centre", 1), side("Right", 2)]);
    let order = ui::row(Space::Tight)
        .child(glyph_button(
            s,
            Icon::ChevronLeft,
            (at > 0).then(|| Message::BarMove(id.to_string(), -1)),
        ))
        .child(glyph_button(
            s,
            Icon::ChevronRight,
            (at + 1 < len).then(|| Message::BarMove(id.to_string(), 1)),
        ));
    let mut rows = vec![
        row_of(s, "What it shows", Some(describe(id)), el()),
        row_of(
            s,
            "Move",
            None,
            ui::row(Space::Related)
                .center_cross()
                .child(place)
                .child(order),
        ),
    ];
    if id == "workspaces" {
        rows.extend(super::schema::rows(st, cx, super::WORKSPACES));
    }
    if let (Some(m), Some(mi)) = (
        info,
        crate::modules::MODULES.iter().position(|m| m.id == id),
    ) {
        // config.toml that can't be read or parsed: said instead of the options (each read as
        // its default, as if set so).
        if let Some(why) = &st.doc_why {
            rows.push(row_of(s, "Options", Some(why), el()));
            return group(s, Some(title), rows);
        }
        let doc = &st.doc;
        rows.extend(m.options.iter().enumerate().map(|(oi, o)| {
            let on = o.value(doc);
            // A value it doesn't take: said on its row (the switch shows the default, and
            // setting it writes a valid value).
            let why = o.invalid(doc);
            row_of(
                s,
                o.label,
                why.as_deref(),
                switch(s, on, o.key, Message::Opt(mi, oi, !on)),
            )
        }));
    }
    group(s, Some(title), rows)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bar(left: &[&str], center: &[&str], right: &[&str]) -> Layout {
        let v = |ids: &[&str]| ids.iter().map(|s| (*s).to_string()).collect();
        [v(left), v(center), v(right)]
    }

    fn sample() -> Layout {
        bar(
            &["workspaces", "app"],
            &["island"],
            &["network", "volume", "power"],
        )
    }

    #[test]
    fn a_module_moves_along_its_section() {
        let l = sample();
        assert_eq!(
            moved(&l, "volume", -1),
            Some(bar(
                &["workspaces", "app"],
                &["island"],
                &["volume", "network", "power"]
            ))
        );
        assert_eq!(
            moved(&l, "workspaces", 1).unwrap()[0],
            ["app", "workspaces"]
        );
    }

    #[test]
    fn a_module_at_its_sections_end_stays() {
        let l = sample();
        assert_eq!(moved(&l, "workspaces", -1), None);
        assert_eq!(moved(&l, "power", 1), None);
        assert_eq!(moved(&l, "island", 1), None, "alone in its section");
        assert_eq!(moved(&l, "volume", 5), None);
        assert_eq!(moved(&l, "volume", 0), None);
    }

    #[test]
    fn a_module_not_in_the_bar_moves_nowhere() {
        let l = sample();
        assert_eq!(moved(&l, "tray", 1), None);
        assert_eq!(to_section(&l, "tray", 1), None);
        assert_eq!(dropped(&l, "tray", 0, 0), None);
    }

    #[test]
    fn going_right_lands_at_the_sections_start() {
        let l = to_section(&sample(), "app", 1).unwrap();
        assert_eq!(
            l,
            bar(
                &["workspaces"],
                &["app", "island"],
                &["network", "volume", "power"]
            )
        );
        // Two sections over (the "Right" segment from the left).
        let l = to_section(&sample(), "app", 2).unwrap();
        assert_eq!(l[2], ["app", "network", "volume", "power"]);
    }

    #[test]
    fn going_left_lands_at_the_sections_end() {
        let l = to_section(&sample(), "network", -1).unwrap();
        assert_eq!(l[1], ["island", "network"]);
        assert_eq!(l[2], ["volume", "power"]);
        let l = to_section(&sample(), "network", -2).unwrap();
        assert_eq!(l[0], ["workspaces", "app", "network"]);
    }

    #[test]
    fn no_section_past_the_edges() {
        let l = sample();
        assert_eq!(to_section(&l, "app", -1), None);
        assert_eq!(to_section(&l, "power", 1), None);
        assert_eq!(to_section(&l, "island", 2), None);
    }

    #[test]
    fn the_last_module_of_a_section_can_leave_it() {
        let l = to_section(&sample(), "island", -1).unwrap();
        assert!(l[1].is_empty());
        assert_eq!(l[0], ["workspaces", "app", "island"]);
    }

    #[test]
    fn added_on_the_right_goes_before_power() {
        let l = added(&sample(), 2, "battery").unwrap();
        assert_eq!(l[2], ["network", "volume", "battery", "power"]);
        // Without a power button: at the end.
        let l = added(&bar(&[], &[], &["clock"]), 2, "battery").unwrap();
        assert_eq!(l[2], ["clock", "battery"]);
        // Elsewhere: at the end too.
        let l = added(&sample(), 0, "tray").unwrap();
        assert_eq!(l[0], ["workspaces", "app", "tray"]);
        let l = added(&bar(&[], &[], &[]), 1, "clock").unwrap();
        assert_eq!(l[1], ["clock"]);
    }

    #[test]
    fn a_module_is_never_added_twice_or_off_the_bar() {
        let l = sample();
        assert_eq!(added(&l, 0, "volume"), None, "already on the right");
        assert_eq!(added(&l, 3, "tray"), None);
    }

    #[test]
    fn dropped_where_it_was_saves_nothing() {
        let l = sample();
        // Before itself, or before the one after it: the same place.
        assert_eq!(dropped(&l, "volume", 2, 1), None);
        assert_eq!(dropped(&l, "volume", 2, 2), None);
    }

    #[test]
    fn dropped_further_along_its_own_section() {
        // Places count with the module still there: before "power" (2) is after "volume".
        let l = dropped(&sample(), "network", 2, 2).unwrap();
        assert_eq!(l[2], ["volume", "network", "power"]);
        // Past the end.
        let l = dropped(&sample(), "network", 2, 3).unwrap();
        assert_eq!(l[2], ["volume", "power", "network"]);
        // Earlier.
        let l = dropped(&sample(), "power", 2, 0).unwrap();
        assert_eq!(l[2], ["power", "network", "volume"]);
    }

    #[test]
    fn dropped_into_another_section() {
        let l = dropped(&sample(), "app", 2, 1).unwrap();
        assert_eq!(l[0], ["workspaces"]);
        assert_eq!(l[2], ["network", "app", "volume", "power"]);
        // A place past the end of a shorter section: at its end.
        let l = dropped(&sample(), "power", 1, 9).unwrap();
        assert_eq!(l[1], ["island", "power"]);
        // Into an empty section.
        let l = dropped(&bar(&["a"], &[], &["b"]), "a", 1, 0).unwrap();
        assert_eq!(l, bar(&[], &["a"], &["b"]));
    }

    #[test]
    fn a_drop_on_no_section_is_ignored() {
        assert_eq!(dropped(&sample(), "app", 3, 0), None);
    }

    #[test]
    fn removed_from_wherever_it_is() {
        let l = removed(&sample(), "volume");
        assert_eq!(l[2], ["network", "power"]);
        assert_eq!(removed(&sample(), "tray"), sample());
    }

    #[test]
    fn every_move_keeps_each_module_once() {
        // Any sequence of moves keeps the same modules, each once.
        let mut l = sample();
        let mut all: Vec<String> = l.concat();
        all.sort();
        for (id, d) in [("app", 1), ("power", -2), ("island", 1), ("app", -1)] {
            if let Some(n) = to_section(&l, id, d) {
                l = n;
            }
            if let Some(n) = moved(&l, id, 1) {
                l = n;
            }
            if let Some(n) = dropped(&l, id, 1, 0) {
                l = n;
            }
            let mut now: Vec<String> = l.concat();
            now.sort();
            assert_eq!(now, all);
        }
    }
}
