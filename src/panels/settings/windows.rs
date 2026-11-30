//! Settings › windows: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// "1" to "10" as static text (segment labels borrow them).
pub(super) fn ws_name(n: u32) -> &'static str {
    const NAMES: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];
    NAMES[(n.clamp(1, 10) - 1) as usize]
}

/// The page on kestrel's own core.
pub(super) fn windows_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{group, hypr_row};
    use crate::hypr_settings::{WINDOW_BEHAVIOUR, WINDOW_LOOK};
    let s = cx.scheme;
    let mut out = Vec::new();
    out.extend(group(
        s,
        Some("Look"),
        WINDOW_LOOK.iter().map(|o| hypr_row(st, cx, *o)).collect(),
    ));
    out.extend(group(
        s,
        Some("Behaviour"),
        WINDOW_BEHAVIOUR
            .iter()
            .map(|o| hypr_row(st, cx, *o))
            .collect(),
    ));
    out.extend(group(s, Some("App rules"), rule_core(st, cx)));
    out
}

/// App rules on the core (`rule_rows`).
fn rule_core(st: &State, cx: &Cx<'_>) -> Vec<Option<crate::ui::core::View>> {
    use super::kit::{app, button_ink, plain_row, row_of, send};
    use crate::ui::control::Kind;
    use crate::ui::core::{app_icon, icon, kind, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let chip = |class: &str| {
        (
            app_icon(s, class, super::RULE_ICON, Icon::AppWindow),
            crate::services::apps::name_for_class(class),
        )
    };
    let mut rows = Vec::new();
    for r in &st.rules {
        let (ic, name) = chip(&r.class);
        if !matches(&name) && !matches("rule") {
            continue;
        }
        let open = st.rule_edit.as_ref().is_some_and(|e| e.class == r.class);
        rows.push(Some(
            kind(
                row()
                    .key(format!("rule-{}", r.class))
                    .w_full()
                    .h(56.0)
                    .padding(tok::XL, tok::NONE)
                    .gap(tok::L)
                    .center_cross()
                    .child(ic)
                    .child(
                        col()
                            .grow()
                            .gap(tok::XXS)
                            .child(label(name, text::BODY, s.ink))
                            .child(label(r.summary(), text::CAPTION, s.ink_dim)),
                    )
                    .child(icon(
                        if open {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        },
                        14.0,
                        s.ink_dim,
                    )),
                s,
                Kind::Ghost,
            )
            .on_press(send(Message::RuleOpen((!open).then(|| r.class.clone())))),
        ));
        if open && let Some(e) = &st.rule_edit {
            rows.extend(rule_editor_core(st, cx, e));
        }
    }
    if let Some(e) = &st.rule_edit
        && !st.rules.iter().any(|r| r.class == e.class)
    {
        let (ic, name) = chip(&e.class);
        rows.push(Some(plain_row(
            row()
                .w_full()
                .gap(tok::L)
                .center_cross()
                .child(ic)
                .child(el().grow().child(label(name, text::BODY, s.ink))),
            46.0,
        )));
        rows.extend(rule_editor_core(st, cx, e));
    }
    match &st.rule_pick {
        None => rows.push(row_of(
            s,
            "Add a rule for an app",
            None,
            button_ink(s, "Choose…", s.ink, Message::RulePick(Some(String::new()))),
        )),
        Some(q) => {
            rows.push(Some(el().w_full().padding(tok::XL, tok::M).child(
                crate::ui::core::input(
                    s,
                    "Search apps",
                    q,
                    false,
                    |o, t| o.messages.push(app(Message::RulePick(Some(t)))),
                    None,
                    true,
                ),
            )));
            let ql = q.trim().to_lowercase();
            let mut classes: Vec<String> = Vec::new();
            let free = |c: &str| !st.rules.iter().any(|r| r.class == c);
            for w in &cx.hypr.windows {
                if !w.class.is_empty() && !classes.contains(&w.class) && free(&w.class) {
                    classes.push(w.class.clone());
                }
            }
            if !ql.is_empty() {
                for a in &st.rule_apps {
                    let class = if a.wm_class.is_empty() {
                        a.id.trim_end_matches(".desktop").to_string()
                    } else {
                        a.wm_class.clone()
                    };
                    if !classes.contains(&class) && free(&class) {
                        classes.push(class);
                    }
                }
            }
            let mut shown = 0;
            for c in classes {
                let (ic, name) = chip(&c);
                if !ql.is_empty()
                    && !name.to_lowercase().contains(&ql)
                    && !c.to_lowercase().contains(&ql)
                {
                    continue;
                }
                shown += 1;
                if shown > 8 {
                    break;
                }
                let same = name.eq_ignore_ascii_case(&c);
                let mut line = row()
                    .key(format!("pick-{c}"))
                    .w_full()
                    .h(44.0)
                    .padding(tok::XL, tok::NONE)
                    .gap(tok::L)
                    .center_cross()
                    .child(ic)
                    .child(el().grow().child(label(name, text::BODY, s.ink)));
                if !same {
                    line = line.child(label(c.clone(), text::CAPTION, s.ink_faint));
                }
                rows.push(Some(
                    kind(line, s, Kind::Ghost).on_press(send(Message::RuleOpen(Some(c)))),
                ));
            }
            rows.push(Some(
                row()
                    .w_full()
                    .padding(tok::XL, tok::M)
                    .end()
                    .child(button_ink(s, "Cancel", s.ink, Message::RulePick(None))),
            ));
        }
    }
    rows
}

/// The choices of the rule being edited, on the core (`rule_editor`).
fn rule_editor_core(
    st: &State,
    cx: &Cx<'_>,
    e: &crate::hypr_settings::WindowRule,
) -> Vec<Option<crate::ui::core::View>> {
    use super::kit::{button_ink, row_of, segments, switch};
    use crate::hypr_settings::RULE_SIZES;
    use kestrel_ui::row;
    let s = cx.scheme;
    let set = |f: &dyn Fn(&mut crate::hypr_settings::WindowRule)| {
        let mut r = e.clone();
        f(&mut r);
        Message::RuleSet(r)
    };
    let mut rows = vec![row_of(
        s,
        "Opens",
        None,
        segments(
            s,
            &[
                ("As usual", e.float.is_none(), set(&|r| r.float = None)),
                (
                    "Floating",
                    e.float == Some(true),
                    set(&|r| r.float = Some(true)),
                ),
                (
                    "Tiled",
                    e.float == Some(false),
                    set(&|r| r.float = Some(false)),
                ),
            ],
        ),
    )];
    if e.float == Some(true) {
        let mut sizes = vec![("As it opens", e.size.is_none(), set(&|r| r.size = None))];
        for (key, name, ..) in RULE_SIZES {
            sizes.push((
                name,
                e.size.as_deref() == Some(key),
                set(&|r| r.size = Some(key.to_string())),
            ));
        }
        rows.push(row_of(s, "Size", None, segments(s, &sizes)));
        rows.push(row_of(
            s,
            "In the middle of the screen",
            None,
            switch(s, e.center, "center", set(&|r| r.center = !e.center)),
        ));
        rows.push(row_of(
            s,
            "On top, on every workspace",
            None,
            switch(s, e.pin, "pin", set(&|r| r.pin = !e.pin)),
        ));
    }
    let count = cx.config.workspaces.clamp(1, 10);
    let mut ws: Vec<(&str, bool, Message)> =
        vec![("Any", e.workspace.is_none(), set(&|r| r.workspace = None))];
    for n in 1..=count {
        ws.push((
            ws_name(n),
            e.workspace == Some(n),
            set(&|r| r.workspace = Some(n)),
        ));
    }
    rows.push(row_of(s, "Workspace", None, segments(s, &ws)));
    let opacity: Vec<(&str, bool, Message)> =
        [("100%", 100u32), ("95%", 95), ("90%", 90), ("80%", 80)]
            .into_iter()
            .map(|(n, v)| {
                (
                    n,
                    e.opacity.unwrap_or(100) == v,
                    set(&|r| r.opacity = (v < 100).then_some(v)),
                )
            })
            .collect();
    rows.push(row_of(s, "Opacity", None, segments(s, &opacity)));
    let saved = st.rules.iter().any(|r| r.class == e.class);
    let mut buttons = row().w_full().padding(tok::XL, tok::M).gap(tok::M).end();
    if saved {
        buttons = buttons.child(button_ink(
            s,
            "Remove rule",
            s.ink,
            Message::RuleRemove(e.class.clone()),
        ));
    }
    buttons = buttons.child(button_ink(s, "Done", s.ink, Message::RuleOpen(None)));
    rows.push(Some(buttons));
    rows
}
