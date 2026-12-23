//! Settings › Keyboard, in named groups: Layouts (the ones in use, the first the default; one
//! added from the list under them), Typing (repeat, the xkb choices), and Shortcuts (a page
//! under it).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::Kit;
use crate::ui::core::View;

/// The keyboard layouts option (read with the others; changed as a list).
pub(super) const LAYOUTS: crate::hypr_settings::Opt = crate::hypr_settings::Opt {
    label: "Layouts",
    option: "input:kb_layout",
    path: &["input", "kb_layout"],
    kind: crate::hypr_settings::Kind::Choice(&[]),
};

/// The keyboard layouts in use, in order (the first is the default).
pub(super) fn current_layouts(st: &State) -> Vec<String> {
    st.hypr
        .get(LAYOUTS.option)
        .map(crate::hypr_settings::Value::as_str)
        .unwrap_or_else(|| "us".into())
        .split(',')
        .map(|c| c.trim().to_string())
        .filter(|c| !c.is_empty())
        .collect()
}

/// Adds or removes a keyboard layout (the last one stays).
pub(super) fn change_layouts(st: &mut State, code: String, add: bool) -> Task<Message> {
    let mut now = current_layouts(st);
    if add {
        if !now.contains(&code) {
            now.push(code);
        }
        st.close_list(|c| *c == Choice::Layout);
    } else if now.len() > 1 {
        now.retain(|c| *c != code);
    } else {
        return Task::none();
    }
    let v = crate::hypr_settings::Value::Str(now.join(","));
    st.hypr.insert(LAYOUTS.option, v.clone());
    super::said(
        "Layouts not changed",
        crate::hypr_settings::save(LAYOUTS, v),
    )
}

/// How many of the layouts to add are listed at once; the search narrows them.
const LIST_MAX: usize = 40;

/// The page.
pub(super) fn keyboard_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{
        add_row, empty, group, hypr_absent, hypr_row, line, pick_row, pick_search, remove_button,
        row_of, segments,
    };
    let s = cx.scheme;
    // The page under it is reached whatever Hyprland says.
    let shortcuts = group(s, None, vec![super::kit::page_link(s, Page::Shortcuts)]);
    if let Some(why) = hypr_absent(st, s) {
        return [Some(why), shortcuts].into_iter().flatten().collect();
    }
    let all = crate::hypr_settings::layouts_cached();
    let name_of = |code: &str| {
        all.iter()
            .find(|(c, _)| c == code)
            .map_or_else(|| code.to_string(), |(_, n)| n.clone())
    };
    let now = current_layouts(st);
    let mut layouts = Vec::new();
    if matches("keyboard layouts") {
        for code in &now {
            let mut r = line(Height::Row).key(format!("layout-{code}")).child(
                kestrel_ui::el().grow().child(ui::text_cut(
                    s,
                    name_of(code),
                    Role::Body,
                    Ink::Primary,
                )),
            );
            if now.len() > 1 {
                r = r.child(remove_button(s, Message::LayoutRemove(code.clone())));
            }
            layouts.push(Some(r));
        }
        layouts.push(Some(add_row(
            s,
            Icon::Plus,
            "Add a layout",
            Message::LayoutsOpen(!st.chosen(&Choice::Layout)),
        )));
        if st.chosen(&Choice::Layout) {
            // The layouts to add, under the row that opened them.
            let q = st.layout_query.trim().to_lowercase();
            let found: Vec<&(String, String)> = all
                .iter()
                .filter(|(c, n)| {
                    !now.contains(c)
                        && (q.is_empty() || n.to_lowercase().contains(&q) || c.to_lowercase() == q)
                })
                .collect();
            let mut list = ui::stack(Space::None)
                .w_full()
                .inset(Space::None, Space::Tight)
                .child(pick_search(s, &st.layout_query, Message::LayoutQuery));
            for (code, name) in found.iter().take(LIST_MAX) {
                list = list.child(
                    pick_row(s, name.clone(), false, Message::LayoutAdd(code.clone()))
                        .key(code.clone()),
                );
            }
            // More than are listed: how many, so a missing one is searched for.
            if found.len() > LIST_MAX {
                list = list.child(line(Height::Control).child(ui::figures(
                    s,
                    &crate::ui::fmt::more(found.len() - LIST_MAX),
                    Role::Caption,
                    Ink::Tertiary,
                )));
            } else if found.is_empty() {
                list = list.child(empty(s, Icon::Search));
            }
            layouts.push(Some(list));
        }
    }
    let mut typing: Vec<Option<View>> = crate::hypr_settings::KEYBOARD
        .iter()
        .map(|o| hypr_row(st, cx, *o))
        .collect();
    let options = st
        .hypr
        .get(crate::hypr_settings::KB_OPTIONS.option)
        .map(crate::hypr_settings::Value::as_str)
        .unwrap_or_default();
    for (k, c) in crate::hypr_settings::XKB.iter().enumerate() {
        if c.layouts && now.len() < 2 {
            continue;
        }
        let cur = crate::hypr_settings::xkb_value(&options, c);
        let cur = if c.layouts && cur.is_empty() {
            c.values[0].0.to_string()
        } else {
            cur
        };
        let opts: Vec<(&str, bool, Message)> = c
            .values
            .iter()
            .map(|(v, l)| (*l, *v == cur, Message::Xkb(k, (*v).to_string())))
            .collect();
        typing.push(row_of(s, c.label, None, segments(s, &opts)));
    }
    [
        group(s, Some("Layouts"), layouts),
        group(s, Some("Typing"), typing),
        shortcuts,
    ]
    .into_iter()
    .flatten()
    .collect()
}
