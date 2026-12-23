//! Settings › Desk: what the Desk's Quick table holds and in what order (`[desk] tiles`), as
//! Windows' and GNOME's quick settings are edited. Its own page, named for its surface
//! (DESIGN-SYSTEM §10 #22, §13): it sat under Bar, below Reset. Each change edits the list in
//! place (`config::change_list`): names kestrel does not know, the order and the comments stay,
//! and nothing is written while the list holds a mistake.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::config::ListEdit;
use crate::theme::Space;

/// Where the tiles are kept (`config::DeskConfig`).
const TABLE: &[&str] = &["desk"];
const KEY: &str = "tiles";

/// The page: every tile, the shown ones first in their order, then the rest; each switched on
/// or off, and moved up or down among the shown. Unset, every tile shows; switched all off,
/// none does.
pub(super) fn desk_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{glyph_button, group, row_of, switch};
    let s = cx.scheme;
    let all = crate::panels::desk::TILES;
    let shown: Vec<&str> = crate::panels::desk::chosen(cx.config.desk.tiles.as_deref());
    // What the list means unset, for its first write.
    let unset: Vec<String> = all.iter().map(|(id, _)| (*id).to_string()).collect();
    let edit = |e: ListEdit| Message::ListEdit(TABLE, KEY, unset.clone(), e);
    // A tile for something not installed is not offered (the Desk draws it only where it is).
    let here = |id: &str| match id {
        "warp" => cx.vpn.warp.is_some(),
        "tailscale" => cx.vpn.tailscale.is_some(),
        "effects" => cx.effects_installed,
        _ => true,
    };
    let order = shown
        .iter()
        .filter_map(|id| all.iter().find(|(t, _)| t == id).copied())
        .chain(all.iter().filter(|(t, _)| !shown.contains(t)).copied())
        .filter(|(id, _)| here(id));
    let mut rows: Vec<Option<crate::ui::core::View>> = vec![
        mistake(&st.doc)
            .and_then(|why| row_of(s, "Tiles not changed", Some(&why), kestrel_ui::el())),
    ];
    // Moved among the shown that are offered: past one not installed it would seem to stay.
    let offered: Vec<&str> = shown.iter().copied().filter(|id| here(id)).collect();
    rows.extend(order.map(|(id, name)| {
        let at = offered.iter().position(|s| *s == id);
        // Among the shown, with the one before or after it.
        let moved = |by: isize| -> Option<Message> {
            let j = at? as isize + by;
            let other = offered.get(usize::try_from(j).ok()?)?;
            Some(edit(ListEdit::Swap(id.into(), (*other).into())))
        };
        let toggled = if at.is_some() {
            ListEdit::Remove(id.into())
        } else {
            ListEdit::Add(id.into())
        };
        let controls = ui::row(Space::Related)
            .center_cross()
            .child(
                ui::row(Space::Tight)
                    .child(glyph_button(s, Icon::ChevronUp, moved(-1)))
                    .child(glyph_button(s, Icon::ChevronDown, moved(1))),
            )
            .child(switch(s, at.is_some(), id, edit(toggled)));
        row_of(s, name, None, controls)
    }));
    group(s, Some("Quick"), rows).into_iter().collect()
}

/// Why the tiles can't be changed now: config.toml's list (as written, `[desk]` or its old
/// `[control]`) is not a list of names. Said on the page before a change is refused.
fn mistake(doc: &toml::Table) -> Option<String> {
    let (name, table) = ["desk", "control"]
        .into_iter()
        .find_map(|t| doc.get(t).map(|v| (t, v)))?;
    let Some(table) = table.as_table() else {
        return Some(format!(
            "[{name}] in config.toml is not a table; fix it first"
        ));
    };
    match table.get(KEY)? {
        toml::Value::Array(a) if a.iter().all(toml::Value::is_str) => None,
        _ => Some(format!(
            "[{name}] tiles in config.toml is not a list of names; fix it first"
        )),
    }
}
