//! Settings › keyboard: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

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
        st.layouts_open = false;
    } else if now.len() > 1 {
        now.retain(|c| *c != code);
    } else {
        return Task::none();
    }
    let v = crate::hypr_settings::Value::Str(now.join(","));
    st.hypr.insert(LAYOUTS.option, v.clone());
    Task::future(crate::hypr_settings::save(LAYOUTS, v)).discard()
}

/// The page on kestrel's own core.
pub(super) fn keyboard_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{
        add_row, group, hypr_row, pick_row, pick_search, plain_row, remove_button, row_of, segments,
    };
    use crate::ui::core::label;
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    if st.hypr.is_empty() {
        return Vec::new();
    }
    let all = crate::hypr_settings::layouts_cached();
    let name_of = |code: &str| {
        all.iter()
            .find(|(c, _)| c == code)
            .map_or_else(|| code.to_string(), |(_, n)| n.clone())
    };
    let now = current_layouts(st);
    let mut rows = Vec::new();
    for code in &now {
        let mut r = row().w_full().center_cross().child(el().grow().child(label(
            name_of(code),
            text::BODY,
            s.ink,
        )));
        if now.len() > 1 {
            r = r.child(remove_button(s, Message::LayoutRemove(code.clone())));
        }
        rows.push(Some(plain_row(r, 46.0).key(format!("layout-{code}"))));
    }
    rows.push(Some(add_row(
        s,
        Icon::Plus,
        "Add a layout",
        Message::LayoutsOpen(!st.layouts_open),
    )));
    let mut out = Vec::new();
    if matches("keyboard layouts") {
        out.extend(group(s, Some("Layouts"), rows));
    }
    if st.layouts_open {
        let q = st.layout_query.trim().to_lowercase();
        let mut list = col().w_full().gap(tok::XXS).child(pick_search(
            s,
            &st.layout_query,
            Message::LayoutQuery,
        ));
        for (code, name) in all
            .iter()
            .filter(|(c, n)| {
                !now.contains(c)
                    && (q.is_empty() || n.to_lowercase().contains(&q) || c.to_lowercase() == q)
            })
            .take(40)
        {
            list = list.child(
                pick_row(s, name.clone(), false, Message::LayoutAdd(code.clone()))
                    .key(code.clone()),
            );
        }
        out.push(list);
    }
    let mut typing: Vec<Option<crate::ui::core::View>> = crate::hypr_settings::KEYBOARD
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
    out.extend(group(s, Some("Typing"), typing));
    out
}
