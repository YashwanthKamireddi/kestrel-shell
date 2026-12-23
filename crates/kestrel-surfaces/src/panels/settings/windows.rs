//! Settings › Windows: how windows look and behave (Hyprland's options), and rules for an app's
//! windows (how they open, where, how clear).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, View};
use crate::ui::fmt;

/// "1" to "10" as static text (segment labels borrow them).
pub(super) fn ws_name(n: u32) -> &'static str {
    const NAMES: [&str; 10] = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "10"];
    NAMES[(n.clamp(1, 10) - 1) as usize]
}

/// Apps offered at once when choosing one for a new rule (the search narrows them).
const APPS_SHOWN: usize = 8;

/// The page: Look and focus (Hyprland's options), App rules.
pub(super) fn windows_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{group, hypr_row};
    let s = cx.scheme;
    let mut out: Vec<View> = super::kit::hypr_absent(st, s).into_iter().collect();
    out.extend(group(
        s,
        Some("Look and focus"),
        crate::hypr_settings::WINDOWS
            .iter()
            .map(|o| hypr_row(st, cx, *o))
            .collect(),
    ));
    out.extend(group(s, Some("App rules"), rule_core(st, cx)));
    out
}

/// An app's icon and name, by its window class.
fn app_of(s: Scheme, class: &str) -> (View, String) {
    (
        k::app_icon(s, class, super::RULE_ICON, Icon::AppWindow),
        crate::services::apps::name_for_class(class),
    )
}

/// App rules: each saved rule (its app over what it does; a press opens its choices under it),
/// a rule being made, then Add a rule for an app (a search and the apps to choose from).
fn rule_core(st: &State, cx: &Cx<'_>) -> Vec<Option<View>> {
    use super::kit::{add_row, button, choice, line, pick_search, pressable_row, send};
    let s = cx.scheme;
    let mut rows = Vec::new();
    for r in &st.rules {
        let (ic, name) = app_of(s, &r.class);
        if !matches(&name) && !matches("rule") {
            continue;
        }
        let open = st.rule_edit().is_some_and(|e| e.class == r.class);
        rows.push(Some(
            pressable_row(
                s,
                line(Height::Row2)
                    .key(format!("rule-{}", r.class))
                    .child(ic)
                    .child(kestrel_ui::el().grow().child(super::kit::words(
                        s,
                        &name,
                        Some(&r.summary()),
                    )))
                    .child(ui::icon(
                        s,
                        if open {
                            Icon::ChevronUp
                        } else {
                            Icon::ChevronDown
                        },
                        Role::Caption,
                        Ink::Tertiary,
                    )),
            )
            .on_press(send(Message::RuleOpen((!open).then(|| r.class.clone())))),
        ));
        if open && let Some(e) = st.rule_edit() {
            rows.extend(rule_editor_core(st, cx, e));
        }
    }
    if let Some(e) = st.rule_edit()
        && !st.rules.iter().any(|r| r.class == e.class)
    {
        let (ic, name) = app_of(s, &e.class);
        rows.push(Some(
            line(Height::Row)
                .child(ic)
                .child(kestrel_ui::el().grow().child(ui::text_cut(
                    s,
                    name,
                    Role::Body,
                    Ink::Primary,
                ))),
        ));
        rows.extend(rule_editor_core(st, cx, e));
    }
    if super::view::searching() {
        return rows;
    }
    match st.rule_pick() {
        None => rows.push(Some(add_row(
            s,
            Icon::Plus,
            "Add a rule for an app",
            Message::RulePick(Some(String::new())),
        ))),
        Some(q) => {
            // Under its row, as every chooser's list: a search, then the apps with a window
            // open, and the installed ones once something is typed.
            rows.push(Some(pick_search(s, q, |t| Message::RulePick(Some(t)))));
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
            let found: Vec<Option<View>> = classes
                .into_iter()
                .filter_map(|c| {
                    let (ic, name) = app_of(s, &c);
                    let hit = ql.is_empty()
                        || name.to_lowercase().contains(&ql)
                        || c.to_lowercase().contains(&ql);
                    hit.then(|| {
                        // Its class beside its name, when they differ (two apps one name).
                        let class = (!name.eq_ignore_ascii_case(&c)).then(|| {
                            ui::machine(s, c.clone(), crate::theme::Machine::Caption, Ink::Tertiary)
                        });
                        Some(
                            choice(
                                s,
                                ui::row(crate::theme::Space::Related)
                                    .center_cross()
                                    .child(ic)
                                    .child(ui::text_cut(s, name, Role::Body, Ink::Primary))
                                    .children(class),
                                false,
                                Message::RuleOpen(Some(c.clone())),
                            )
                            .key(format!("pick-{c}")),
                        )
                    })
                })
                .take(APPS_SHOWN)
                .collect();
            if found.is_empty() {
                rows.push(Some(super::kit::empty(s, Icon::Search)));
            } else {
                rows.extend(found);
            }
            rows.push(Some(
                line(Height::Row)
                    .child(kestrel_ui::el().grow())
                    .child(button(s, "Cancel", Kind::Ghost, Message::RulePick(None))),
            ));
        }
    }
    rows
}

/// The choices of the rule being edited, under its row; Remove rule at the start of its foot,
/// away from Done at the end.
fn rule_editor_core(
    st: &State,
    cx: &Cx<'_>,
    e: &crate::hypr_settings::WindowRule,
) -> Vec<Option<View>> {
    use super::kit::{button, line, row_of, segments, switch};
    use crate::hypr_settings::RULE_SIZES;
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
    let opacity: Vec<(&str, bool, Message)> = [100u32, 95, 90, 80]
        .into_iter()
        .map(|v| {
            (
                kept(fmt::percent(v as f32).as_str().to_string()),
                e.opacity.unwrap_or(100) == v,
                set(&|r| r.opacity = (v < 100).then_some(v)),
            )
        })
        .collect();
    rows.push(row_of(s, "Opacity", None, segments(s, &opacity)));
    let saved = st.rules.iter().any(|r| r.class == e.class);
    rows.push(Some(
        line(Height::Row)
            .children(saved.then(|| {
                button(
                    s,
                    "Remove rule",
                    Kind::Ghost,
                    Message::RuleRemove(e.class.clone()),
                )
            }))
            .child(kestrel_ui::el().grow())
            .child(button(s, "Done", Kind::Ghost, Message::RuleOpen(None))),
    ));
    rows
}
