//! Settings › Developer: kestrel's files, its log and a restart. The commands its keybinds use
//! are listed in docs/CUSTOMIZE.md and Command, not here; how it draws is config.toml's `gpu`
//! (the QA audit of 2026-12-15: developer knobs are not settings).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::ui::core::View;

/// The page: Files (config.toml, init.lua), Shell (its log, a restart).
pub(super) fn developer_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group, row_of};
    use crate::ui::control::Kind;
    let s = cx.scheme;
    let cfg = crate::config::path();
    let lua = cfg.with_file_name("init.lua");
    let open = |p: std::path::PathBuf| button(s, "Open", Kind::Ghost, Message::OpenFile(p));
    let files = vec![
        row_of(s, "Settings file", None, open(cfg)),
        row_of(s, "Lua file", None, open(lua)),
    ];
    let shell = vec![
        row_of(
            s,
            "Log",
            None,
            button(
                s,
                "Show",
                Kind::Ghost,
                Message::InTerminal("journalctl --user -u kestrel -f -n 200", "kestrel log"),
            ),
        ),
        row_of(
            s,
            "Restart the shell",
            None,
            if st.restart_armed {
                button(s, "Restart?", Kind::Danger, Message::Restart)
            } else {
                button(s, "Restart", Kind::Ghost, Message::Restart)
            },
        ),
    ];
    [
        group(s, Some("Files"), files),
        group(s, Some("Shell"), shell),
    ]
    .into_iter()
    .flatten()
    .collect()
}
