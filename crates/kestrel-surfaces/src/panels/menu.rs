//! A bar item's action menu (docs/ARCHITECTURE-FRONTEND-2026-12-15.md, decisions: a right
//! click on a bar item opens that item's action menu, the same rows Ctrl+K gives a row; it
//! never acts by itself). Hung under the item, as every sheet from the bar; its rows are the
//! one action row of every menu (`desk::column::act_row_of`). The actions are the item's own
//! (`modules::actions_of`): one list, read for the menu and nowhere else.

use super::desk::column::Act;

/// Whose menu is open: the bar item's id (`modules::Info::id`).
#[derive(Default)]
pub struct State {
    pub item: Option<&'static str>,
}

/// The menu of the item it was opened on.
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::core::{self as k, Outbox};
    let s = cx.scheme;
    let acts: Vec<Act> = p
        .menu
        .item
        .map(|id| crate::modules::actions_of(id, cx))
        .unwrap_or_default();
    let rows = acts.into_iter().enumerate().map(|(n, a)| {
        let press = a.press.clone();
        super::desk::column::act_row_of(s, &a, false, false)
            .key(format!("act-{n}"))
            // Closed first: an action that opens another surface (the Desk on a page) then
            // opens over nothing.
            .on_press(move |o: &mut Outbox| {
                o.messages.push(super::Message::Close);
                o.messages.push(press.clone());
            })
    });
    k::sheet(kestrel_ui::col().w_full().children(rows))
}
