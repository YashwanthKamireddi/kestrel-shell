//! Settings › startup: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// A file change for Startup apps, by the disk writer, then the list read again.
pub(super) fn startup_job(
    f: impl FnOnce() -> Result<(), String> + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            // By the disk writer, in the order made, and the list read behind the change.
            let r = crate::disk::change(f).await;
            let list = crate::disk::run(crate::services::autostart::list)
                .await
                .unwrap_or_default();
            (r, list)
        },
        |(r, list)| Message::Batch(vec![Message::Startup(list, Vec::new()), Message::Done(r)]),
    )
}

/// The page on kestrel's own core.
pub(super) fn startup_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{add_row, group, pick_search, plain_row, remove_button, switch};
    use crate::ui::core::{icon, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let mut rows: Vec<Option<crate::ui::core::View>> = st
        .startup
        .iter()
        .map(|e| {
            let ic = crate::services::icons::lookup(&e.icon)
                .and_then(|p| crate::ui::sharp_file(&p, APP_CHIP_ICON))
                .map_or_else(
                    || icon(Icon::AppWindow, tok::ICON, s.ink_dim),
                    |p| {
                        kestrel_ui::image(p)
                            .size(APP_CHIP_ICON, APP_CHIP_ICON)
                            .opacity(s.opacity)
                    },
                );
            let mut r = row()
                .w_full()
                .gap(tok::L)
                .center_cross()
                .child(ic)
                .child(el().grow().child(label(e.name.clone(), text::BODY, s.ink)));
            if e.user_only {
                r = r.child(remove_button(s, Message::StartupRemove(e.id.clone())));
            }
            r = r.child(switch(
                s,
                e.enabled,
                &e.id,
                Message::StartupOn(e.id.clone(), !e.enabled),
            ));
            Some(plain_row(r, 46.0).key(format!("app-{}", e.id)))
        })
        .collect();
    rows.push(Some(add_row(
        s,
        Icon::Plus,
        "Add an app",
        Message::StartupAddOpen(!st.startup_add),
    )));
    let mut out: Vec<crate::ui::core::View> = group(s, None, rows).into_iter().collect();
    if st.startup_add {
        let q = st.startup_query.trim().to_lowercase();
        let mut list = col().w_full().gap(tok::XXS).child(pick_search(
            s,
            &st.startup_query,
            Message::StartupQuery,
        ));
        for a in st
            .apps
            .iter()
            .filter(|a| !st.startup.iter().any(|e| e.id == a.id))
            .filter(|a| q.is_empty() || a.name.to_lowercase().contains(&q))
            .take(30)
        {
            list = list.child(
                crate::ui::core::kind(
                    row()
                        .key(a.id.clone())
                        .w_full()
                        .h(36.0)
                        .padding(tok::L, tok::NONE)
                        .center_cross()
                        .radius(tok::R_ROW())
                        .child(app_chip_core(s, a)),
                    s,
                    crate::ui::control::Kind::Ghost,
                )
                .on_press(super::kit::send(Message::StartupAdd(a.id.clone()))),
            );
        }
        out.push(list);
    }
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
