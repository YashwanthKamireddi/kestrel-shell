//! Settings › developer: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// What `kestrel <command>` does (the IPC the keybinds use): (what, the command).
pub(super) const COMMANDS: [(&str, &str); 11] = [
    ("Open or close a panel", "kestrel toggle launcher"),
    ("Close the open panel", "kestrel close"),
    ("The bar from the keyboard", "kestrel focus bar"),
    ("Volume", "kestrel volume up"),
    ("Mute", "kestrel volume mute"),
    ("Microphone", "kestrel mic mute"),
    ("Brightness", "kestrel brightness +5"),
    ("Caps Lock and Num Lock", "kestrel osd caps"),
    ("Game mode", "kestrel game-mode"),
    ("Default app for a kind", "kestrel open-default files"),
    ("Settings", "kestrel toggle settings"),
];

/// Panels `kestrel toggle` opens.
pub(super) const PANELS: &str = "launcher overview control calendar power clipboard emoji wallpaper keys capture monitor weather files media privacy settings";

/// The page on kestrel's own core.
pub(super) fn developer_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, copy_row, group, row_of};
    use crate::ui::core::{label, paragraph};
    let s = cx.scheme;
    let cfg = crate::config::path();
    let lua = cfg.with_file_name("init.lua");
    let open = |p: std::path::PathBuf| button_ink(s, "Open", s.ink, Message::OpenFile(p));
    let mut out = Vec::new();
    out.extend(group(
        s,
        Some("kestrel"),
        vec![
            row_of(s, "Settings file", None, open(cfg)),
            row_of(s, "Lua (bar, widgets, events)", None, open(lua)),
            row_of(
                s,
                "Draw on the GPU",
                None,
                super::kit::switch(s, cx.config.gpu, "gpu", Message::Gpu(!cx.config.gpu)),
            ),
            row_of(
                s,
                "Log",
                None,
                button_ink(
                    s,
                    "Show",
                    s.ink,
                    Message::InTerminal("journalctl --user -u kestrel -f -n 200", "kestrel log"),
                ),
            ),
            row_of(
                s,
                "Restart the shell",
                None,
                button_ink(
                    s,
                    if st.restart_armed {
                        "Restart?"
                    } else {
                        "Restart"
                    },
                    if st.restart_armed { s.bad } else { s.ink },
                    Message::Restart,
                ),
            ),
        ],
    ));
    let mut rows: Vec<Option<crate::ui::core::View>> = COMMANDS
        .iter()
        .map(|(what, cmd)| copy_row(s, what, (*cmd).to_string()))
        .collect();
    // The panels' names, wrapped under their title (too long for one row).
    let width = super::READING_W - 2.0 * tok::XL;
    rows.push(Some(
        kestrel_ui::col()
            .w_full()
            .padding(tok::XL, tok::L)
            .gap(tok::XS)
            .child(label("Panels for toggle", text::BODY, s.ink))
            .child(paragraph(PANELS, text::SMALL, s.ink_dim, width, 1.3)),
    ));
    out.extend(group(s, Some("Commands (a click copies)"), rows));
    out
}
