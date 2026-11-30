//! Settings › bar: its page.

use super::*;
use crate::theme::tok;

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
    Act::Change(Change::Settings(
        ["left", "center", "right"]
            .into_iter()
            .zip(l)
            .map(|(name, list)| config::Edit::new(&["bar"], name, config::list(list)))
            .collect(),
    ))
}

/// The three lanes' names, left to right.
const LANES: [&str; 3] = ["Left", "Centre", "Right"];

/// A lane's width: the page's reading width shared by three lanes and their gaps.
const LANE_W: f32 = (READING_W - 2.0 * tok::M) / 3.0;

const ADD_TITLES: [&str; 3] = ["Add to the left", "Add to the centre", "Add to the right"];

/// Room a card's grip, icon, buttons and gaps take beside its name.
const CARD_CHROME: f32 = 3.0 * tok::H_SMALL + 2.0 * tok::ICON_S + 4.0 * tok::XS;

/// What a bar item is, in a few words (its name alone said too little: "Time and island").
fn describe(id: &str) -> &'static str {
    match id {
        "workspaces" => "Your workspaces; click one to go there",
        "app" => "The name of the app you are using",
        "island" => "The time and date; music, alerts and levels show here too",
        "clock" => "The time and date",
        "media" => "The song playing, with its cover",
        "weather" => "The temperature now; click for the forecast",
        "airpods" => "AirPods battery while they are connected",
        "tray" => "Icons of apps running in the background",
        "system" => "How busy the processor and memory are",
        "updates" => "How many updates are waiting",
        "privacy" => "Shows when the microphone, camera or screen is in use",
        "network" => "Wi-Fi or wired connection",
        "bluetooth" => "Bluetooth and connected devices",
        "volume" => "Sound volume and outputs",
        "battery" => "Battery level and charging",
        "notifications" => "Unread notifications (inside the island when it is in the bar)",
        "power" => "Lock, sleep, restart and shut down",
        _ => "A widget from a Lua script",
    }
}

// --- On kestrel's own core ------------------------------------------------------------------

/// A small round icon button in a layout row (`mini`).
fn mini_core(s: Scheme, i: Icon, m: Option<Message>) -> crate::ui::core::View {
    use crate::ui::core::{icon, kind};
    let on = m.is_some();
    let b = kind(
        kestrel_ui::el()
            .padding(tok::S, tok::S)
            .radius(tok::FULL)
            .child(icon(i, tok::ICON_S, if on { s.ink } else { s.ink_faint })),
        s,
        crate::ui::control::Kind::Ghost,
    );
    match m {
        Some(m) => b.on_press(super::kit::send(m)),
        None => b,
    }
}

/// The page on kestrel's own core: the style and workspaces, the three lanes of cards (a card
/// dragged by its grip, the lanes marking where it lands), what can be added, the picked
/// module's inspector, and the reset.
pub(super) fn bar_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, group, row_of, segments, stepper};
    use crate::ui::core::{label, label_w};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let c = &cx.config;
    let style = c.bar.style;
    let mut out = Vec::new();
    out.extend(group(
        s,
        None,
        vec![
            row_of(
                s,
                "Style",
                None,
                segments(
                    s,
                    &[
                        (
                            "Pills",
                            style == BarStyle::Pills,
                            Message::Style(BarStyle::Pills),
                        ),
                        (
                            "Bubbles",
                            style == BarStyle::Bubbles,
                            Message::Style(BarStyle::Bubbles),
                        ),
                        (
                            "Full",
                            style == BarStyle::Full,
                            Message::Style(BarStyle::Full),
                        ),
                    ],
                ),
            ),
            row_of(s, "Workspaces", None, stepper(s, i64::from(c.workspaces))),
        ],
    ));
    if !matches("bar") && !matches("layout") && !matches("modules") {
        return out;
    }
    let l = layout(cx);
    out.push(
        col()
            .w_full()
            .gap(tok::S)
            .child(el().padding(tok::XS, tok::NONE).child(label_w(
                "Layout",
                text::SMALL,
                s.ink_dim,
                theme::SEMIBOLD,
            )))
            .child(
                row()
                    .w_full()
                    .gap(tok::M)
                    .start_cross()
                    .children((0..3).map(|lane| lane_core(st, cx, &l, lane))),
            )
            .child(el().padding(tok::XS, tok::NONE).child(label(
                "Drag a module by its grip to move it. ⚙ shows its options.",
                text::CAPTION,
                s.ink_faint,
            ))),
    );
    if let Some(lane) = st.bar_adding {
        out.extend(group(s, Some(ADD_TITLES[lane]), missing_core(cx, &l, lane)));
    }
    if let Some(id) = st.bar_pick.as_deref()
        && let Some(sec) = find_in(&l, id).map(|(sec, _)| sec)
    {
        out.extend(inspector_core(st, cx, &l, id, sec));
    }
    out.extend(group(
        s,
        None,
        vec![row_of(
            s,
            "Default layout",
            None,
            button_ink(
                s,
                if st.bar_reset_armed {
                    "Reset?"
                } else {
                    "Reset"
                },
                if st.bar_reset_armed { s.bad } else { s.ink },
                Message::BarReset,
            ),
        )],
    ));
    out.extend(tiles_core(cx));
    out
}

/// The control centre's tiles: each shown or not and its place (as Windows' and GNOME's
/// quick settings are edited), the shown ones first in their order, then the rest.
fn tiles_core(cx: &Cx<'_>) -> Option<crate::ui::core::View> {
    use super::kit::{group, row_of, send, switch};
    use crate::ui::control::Kind;
    use crate::ui::core::{icon, kind};
    use kestrel_ui::{el, row};
    let s = cx.scheme;
    let all = crate::panels::control::TILES;
    let shown: Vec<String> = crate::panels::control::chosen(&cx.config.control.tiles)
        .into_iter()
        .map(String::from)
        .collect();
    let mut rows = Vec::new();
    let order: Vec<(&str, &str)> = shown
        .iter()
        .filter_map(|id| all.iter().find(|(t, _)| t == id).copied())
        .chain(
            all.iter()
                .filter(|(t, _)| !shown.iter().any(|s| s == t))
                .copied(),
        )
        .collect();
    for (id, name) in order {
        let at = shown.iter().position(|s| s == id);
        let moved = |by: isize| -> Option<Message> {
            let i = at? as isize;
            let j = i + by;
            (j >= 0 && (j as usize) < shown.len()).then(|| {
                let mut v = shown.clone();
                v.swap(i as usize, j as usize);
                Message::Tiles(v)
            })
        };
        let arrow = |glyph: crate::ui::Icon, m: Option<Message>| {
            let e = kind(
                el().padding(tok::XS, tok::XS).radius(tok::FULL).child(icon(
                    glyph,
                    tok::ICON_S,
                    if m.is_some() { s.ink } else { s.ink_faint },
                )),
                s,
                Kind::Ghost,
            );
            match m {
                Some(m) => e.on_press(send(m)),
                None => e,
            }
        };
        let toggled = if at.is_some() {
            shown.iter().filter(|s| *s != id).cloned().collect()
        } else {
            let mut v = shown.clone();
            v.push(id.to_string());
            v
        };
        let controls = row()
            .gap(tok::XS)
            .center_cross()
            .child(arrow(crate::ui::Icon::ChevronUp, moved(-1)))
            .child(arrow(crate::ui::Icon::ChevronDown, moved(1)))
            .child(switch(s, at.is_some(), id, Message::Tiles(toggled)));
        rows.push(row_of(s, name, None, controls));
    }
    group(s, Some("Control centre tiles"), rows)
}

/// One lane on the core (`lane_view`).
fn lane_core(st: &State, cx: &Cx<'_>, l: &Layout, lane: usize) -> crate::ui::core::View {
    use super::kit::send;
    use crate::ui::control::Kind;
    use crate::ui::core::{icon, kind, label_w, rgba};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let dragging = st.bar_drag.is_some();
    let at = |i: usize| dragging && st.bar_target == Some((lane, i));
    let adding = st.bar_adding == Some(lane);
    let line = |show: bool, key: String| {
        let e = el().key(key).w_full().h(tok::XXS).radius(tok::FULL);
        if show { e.fill(rgba(s.accent)) } else { e }
    };
    let mut c = col().w_full().gap(tok::XXS).child(
        row()
            .w_full()
            .padding(tok::XS, tok::NONE)
            .center_cross()
            .child(
                el().grow()
                    .child(label_w(LANES[lane], text::SMALL, s.ink, theme::SEMIBOLD)),
            )
            .child(
                kind(
                    el().padding(tok::XS, tok::XS).radius(tok::FULL).child(icon(
                        Icon::Plus,
                        tok::ICON_S,
                        if adding { s.accent } else { s.ink_dim },
                    )),
                    s,
                    if adding { Kind::Chosen } else { Kind::Ghost },
                )
                .on_press(send(Message::BarAddOpen((!adding).then_some(lane)))),
            ),
    );
    let list = &l[lane];
    for (i, id) in list.iter().enumerate() {
        c = c.child(line(at(i), format!("line-{i}")));
        c = c.child(card_core(st, cx, lane, i, id));
    }
    c = c.child(line(at(list.len()), "line-end".into()));
    // Room under the cards: dropped there, it goes to the lane's end.
    c = c.child(
        el().key("end")
            .w_full()
            .h(tok::H_ROW)
            .on_hover(send(Message::BarOver(lane, list.len()))),
    );
    el().key(LANES[lane])
        .grow()
        .padding(tok::S, tok::S)
        .radius(tok::R_CARD())
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
        .child(c)
}

/// One module's card on the core (`card`).
fn card_core(st: &State, cx: &Cx<'_>, lane: usize, i: usize, id: &str) -> crate::ui::core::View {
    use super::kit::{app, send};
    use crate::ui::core::{icon, label, rgba};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let info = crate::modules::info(id);
    let name = info.map_or_else(|| format!("{id} (Lua)"), |m| m.name.to_string());
    let moving = st.bar_drag.as_deref() == Some(id);
    let picked = st.bar_pick.as_deref() == Some(id);
    let ink = if moving { s.ink_faint } else { s.ink };
    // The grip: held and moved, the card is dragged; let go, it lands where the lanes mark.
    // The drag starts once (a start each move would forget where the lanes marked).
    let (drag_id, drop, started) = (id.to_string(), app(Message::BarDrop), st.bar_drag.is_some());
    // Pressed (Enter with the keyboard on it, or a click without a drag), it opens the card's
    // Side and Order row: every module can be moved from the keyboard, not only those with
    // options of their own (keyboard-first, design call 2026-11-17).
    let grip = el()
        .padding(tok::XXS, tok::XS)
        .radius(tok::R_ROW())
        .focus_fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG * s.opacity)))
        .child(icon(Icon::Grip, tok::ICON_S, s.ink_faint))
        .on_press(send(Message::BarPick((!picked).then(|| id.to_string()))))
        .on_drag(move |o, _| {
            if !started {
                o.messages.push(app(Message::BarDrag(drag_id.clone())));
            }
        })
        .on_drag_end(move |o| o.messages.push(drop.clone()));
    let mut r = row()
        .w_full()
        .gap(tok::XS)
        .center_cross()
        .child(grip)
        .child(icon(info.map_or(Icon::Code, |m| m.icon), tok::ICON_S, ink))
        .child(el().grow().child(label(
            crate::ui::fit(&name, text::SMALL, LANE_W - CARD_CHROME),
            text::SMALL,
            ink,
        )));
    if info.is_some_and(|m| !m.options.is_empty()) {
        r = r.child(mini_core(
            s,
            Icon::Settings,
            Some(Message::BarPick((!picked).then(|| id.to_string()))),
        ));
    }
    r = r.child(mini_core(
        s,
        Icon::X,
        Some(Message::BarRemove(id.to_string())),
    ));
    let mut body = el()
        .key(format!("card-{id}"))
        .w_full()
        .padding(tok::XS, tok::XXS)
        .radius(tok::R_ROW())
        .fill(rgba(s.ink.scale_alpha(
            if picked { tok::SELECTED } else { tok::FILL } * s.opacity,
        )))
        .child(r);
    // While a card is dragged: each card's upper half places it before, its lower half after.
    if st.bar_drag.is_some() {
        body = body.child(
            col()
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

/// The modules not in the bar, to add to `lane`, on the core (`missing`).
fn missing_core(cx: &Cx<'_>, l: &Layout, lane: usize) -> Vec<Option<crate::ui::core::View>> {
    use super::kit::send;
    use crate::ui::core::{icon, kind, label};
    use kestrel_ui::{col, row};
    let s = cx.scheme;
    crate::modules::MODULES
        .iter()
        .filter(|m| find_in(l, m.id).is_none())
        .map(|m| {
            Some(
                kind(
                    row()
                        .key(m.id)
                        .w_full()
                        .padding(tok::XL, tok::M)
                        .gap(tok::L)
                        .center_cross()
                        .child(icon(m.icon, tok::ICON_M, s.ink))
                        .child(
                            col()
                                .grow()
                                .gap(tok::XXS)
                                .child(label(m.name, text::BODY, s.ink))
                                .child(label(describe(m.id), text::SMALL, s.ink_dim)),
                        )
                        .child(icon(Icon::Plus, tok::ICON, s.accent)),
                    s,
                    crate::ui::control::Kind::Ghost,
                )
                .on_press(send(Message::BarAddTo(lane, m.id.to_string()))),
            )
        })
        .collect()
}

/// The picked module on the core (`inspector`).
fn inspector_core(
    st: &State,
    cx: &Cx<'_>,
    l: &Layout,
    id: &str,
    sec: usize,
) -> Option<crate::ui::core::View> {
    use super::kit::{group, row_of, segments, switch};
    use kestrel_ui::{el, row};
    let s = cx.scheme;
    let info = crate::modules::info(id);
    let title: &'static str = info.map_or("Lua widget", |m| m.name);
    let at = l[sec].iter().position(|m| m == id).unwrap_or(0);
    let len = l[sec].len();
    let place = segments(
        s,
        &[
            (
                "Left",
                sec == 0,
                Message::BarSection(id.to_string(), -(sec as i32)),
            ),
            (
                "Centre",
                sec == 1,
                Message::BarSection(id.to_string(), 1 - sec as i32),
            ),
            (
                "Right",
                sec == 2,
                Message::BarSection(id.to_string(), 2 - sec as i32),
            ),
        ],
    );
    let order = row()
        .gap(tok::XXS)
        .child(mini_core(
            s,
            Icon::ChevronLeft,
            (at > 0).then(|| Message::BarMove(id.to_string(), -1)),
        ))
        .child(mini_core(
            s,
            Icon::ChevronRight,
            (at + 1 < len).then(|| Message::BarMove(id.to_string(), 1)),
        ));
    let mut rows = vec![
        row_of(s, "What it shows", Some(describe(id)), el()),
        row_of(s, "Side", None, place),
        row_of(s, "Order", None, order),
    ];
    if let (Some(m), Some(mi)) = (
        info,
        crate::modules::MODULES.iter().position(|m| m.id == id),
    ) {
        let doc = &st.doc;
        rows.extend(m.options.iter().enumerate().map(|(oi, o)| {
            let v = o.value(doc);
            let control = match o.kind {
                crate::modules::OptKind::Switch(_) => {
                    let b = v.as_bool().unwrap_or(false);
                    switch(s, b, o.key, Message::Opt(mi, oi, OptValue::Bool(!b)))
                }
                crate::modules::OptKind::Choice(choices) => {
                    let now = v.as_str().unwrap_or(choices[0].0).to_string();
                    let opts: Vec<(&str, bool, Message)> = choices
                        .iter()
                        .map(|(val, label)| {
                            (
                                *label,
                                *val == now,
                                Message::Opt(mi, oi, OptValue::Str(val)),
                            )
                        })
                        .collect();
                    segments(s, &opts)
                }
            };
            row_of(s, o.label, None, control)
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
