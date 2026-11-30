//! Settings › plugins: its page.

use super::*;

/// The page on kestrel's own core.
pub(super) fn plugins_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button, group, row_of, switch};
    let s = cx.scheme;
    let rows = st
        .plugins
        .iter()
        .map(|(id, name, about, on)| {
            row_of(
                s,
                name,
                (!about.is_empty()).then_some(about.as_str()),
                switch(s, *on, id, Message::Plugin(id.clone(), !on)),
            )
        })
        .collect();
    let folder = crate::config::path().with_file_name("plugins");
    let mut out: Vec<crate::ui::core::View> = group(s, None, rows).into_iter().collect();
    out.extend(group(
        s,
        None,
        vec![row_of(
            s,
            "Plugins folder",
            None,
            button(
                s,
                "Open",
                crate::ui::control::Kind::Tonal,
                Message::OpenFile(folder),
            ),
        )],
    ));
    out
}
