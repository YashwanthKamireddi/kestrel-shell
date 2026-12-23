//! Settings › Apps: the app each kind of link and file opens in, the terminal and the editor in
//! the terminal (Default apps), and the apps started at login, each on or off, and adding one
//! (Startup apps: XDG autostart). One sidebar entry since 2026-12-15 (the QA audit's cut list).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::core::{self as k, View};

/// An app's icon and name (a chooser's choice, the app chosen).
pub(super) fn app_chip_core(s: Scheme, a: &crate::services::apps::App) -> View {
    let pic = crate::services::icons::lookup(&a.icon)
        .and_then(|p| crate::ui::sharp_file(&p, APP_CHIP_ICON));
    ui::row(Space::Related)
        .center_cross()
        .child(k::app_picture(s, pic, APP_CHIP_ICON, Icon::AppWindow))
        .child(ui::text_cut(s, a.name.clone(), Role::Body, Ink::Primary))
}

/// The page: Default apps (a chooser a kind, its apps under it; the terminal and its editor),
/// then Startup apps.
pub(super) fn apps_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    let mut out = defaults_core(st, cx);
    out.extend(startup_core(st, cx.scheme));
    out
}

/// Default apps: a chooser a kind, its apps under it; the terminal and its editor.
fn defaults_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{choice, dropdown, group, row_of, segments};
    use crate::services::defaults::{KINDS, candidates};
    let s = cx.scheme;
    if st.apps.is_empty() {
        // Being read (said, never a blank page); a search leaves it out.
        return if super::view::searching() {
            Vec::new()
        } else {
            vec![super::kit::empty(s, Icon::AppWindow)]
        };
    }
    let mut out = Vec::new();
    let mut rows = Vec::new();
    for (k, kind) in KINDS.iter().enumerate() {
        let now = st.defaults.get(k).cloned().flatten();
        let now_app = now
            .as_ref()
            .and_then(|id| st.apps.iter().find(|a| &a.id == id));
        let shown = match now_app {
            Some(a) => app_chip_core(s, a),
            None => ui::text(s, "None", Role::Body, Ink::Secondary),
        };
        let open = st.chosen(&Choice::Default(k));
        rows.push(row_of(
            s,
            kind.name,
            None,
            dropdown(s, shown, open, Message::DefaultOpen((!open).then_some(k))),
        ));
        if open {
            for a in candidates(&st.apps, kind) {
                let on = now.as_deref() == Some(a.id.as_str());
                rows.push(Some(
                    choice(
                        s,
                        app_chip_core(s, a),
                        on,
                        Message::DefaultSet(k, a.id.clone()),
                    )
                    .key(format!("app-{k}-{}", a.id)),
                ));
            }
        }
    }
    if !st.terminals.is_empty() {
        let now = st.terminal.clone().unwrap_or_default();
        let opts: Vec<(&str, bool, Message)> = st
            .terminals
            .iter()
            .map(|(id, name)| (name.as_str(), *id == now, Message::TerminalSet(id.clone())))
            .collect();
        rows.push(row_of(s, "Terminal", None, segments(s, &opts)));
    }
    if !st.editors.is_empty() {
        let now = cx.config.editor.clone().unwrap_or_default();
        let opts: Vec<(&str, bool, Message)> = st
            .editors
            .iter()
            .map(|e| (*e, now == *e, Message::EditorSet((*e).to_string())))
            .collect();
        rows.push(row_of(
            s,
            "Editor in the terminal",
            None,
            segments(s, &opts),
        ));
    }
    out.extend(group(s, Some("Default apps"), rows));
    out
}

/// A file change for Startup apps, by the disk writer, then the list read again.
pub(super) fn startup_job(
    f: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            // By the disk writer, in the order made, and the list read behind the change.
            let r = crate::disk::change(f).await;
            let list = crate::disk::run(crate::services::autostart::list).await;
            (r, list)
        },
        |(r, list)| match list {
            Some(list) => {
                Message::Batch(vec![Message::Startup(list, Vec::new()), Message::Done(r)])
            }
            // The list not read again: said, never shown as no startup apps.
            None => Message::Done(r.and(Err(
                "the startup apps were not read again: the disk writer stopped".into(),
            ))),
        },
    )
}

/// Startup apps: each app started at login (its switch, a × for one added here), then Add an
/// app, whose list opens under it.
fn startup_core(st: &State, s: Scheme) -> Option<View> {
    use super::kit::{add_row, choice, group, line, pick_search, remove_button, switch};
    let mut rows: Vec<Option<View>> = st
        .startup
        .iter()
        .filter(|e| matches(&e.name) || matches("startup"))
        .map(|e| {
            let pic = crate::services::icons::lookup(&e.icon)
                .and_then(|p| crate::ui::sharp_file(&p, APP_CHIP_ICON));
            Some(
                line(Height::Row)
                    .key(format!("app-{}", e.id))
                    .child(k::app_picture(s, pic, APP_CHIP_ICON, Icon::AppWindow))
                    .child(kestrel_ui::el().grow().child(ui::text_cut(
                        s,
                        e.name.clone(),
                        Role::Body,
                        Ink::Primary,
                    )))
                    .children(
                        e.user_only
                            .then(|| remove_button(s, Message::StartupRemove(e.id.clone()))),
                    )
                    .child(switch(
                        s,
                        e.enabled,
                        &e.id,
                        Message::StartupOn(e.id.clone(), !e.enabled),
                    )),
            )
        })
        .collect();
    if !super::view::searching() {
        rows.push(Some(add_row(
            s,
            Icon::Plus,
            "Add an app",
            Message::StartupAddOpen(!st.chosen(&Choice::Startup)),
        )));
        if st.chosen(&Choice::Startup) {
            // Under its row, as every chooser's list: a search, then the apps not started yet.
            rows.push(Some(pick_search(
                s,
                &st.startup_query,
                Message::StartupQuery,
            )));
            let q = st.startup_query.trim().to_lowercase();
            let found: Vec<Option<View>> = st
                .apps
                .iter()
                .filter(|a| !st.startup.iter().any(|e| e.id == a.id))
                .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q))
                .take(30)
                .map(|a| {
                    Some(
                        choice(
                            s,
                            app_chip_core(s, a),
                            false,
                            Message::StartupAdd(a.id.clone()),
                        )
                        .key(a.id.clone()),
                    )
                })
                .collect();
            if found.is_empty() {
                rows.push(Some(super::kit::empty(s, Icon::Search)));
            } else {
                rows.extend(found);
            }
        }
    }
    group(s, Some("Startup apps"), rows)
}
