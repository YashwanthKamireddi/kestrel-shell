//! Settings › updates: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// The page on kestrel's own core.
pub(super) fn updates_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button, button_ink, group, plain_row, row_of, value_row, waiting};
    use crate::ui::control::Kind;
    use crate::ui::core::label;
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let mut out = match &st.updates {
        None => vec![waiting(s, Icon::Package, "Checking for updates…")],
        Some(list) if list.is_empty() => {
            group(s, None, vec![value_row(s, "Up to date", String::new())])
                .into_iter()
                .collect()
        }
        Some(list) => {
            let n = list.len();
            let head = group(
                s,
                None,
                vec![row_of(
                    s,
                    if n == 1 {
                        "1 update"
                    } else {
                        "Updates available"
                    },
                    None,
                    row()
                        .gap(tok::L)
                        .center_cross()
                        .child(label(format!("{n}"), text::BODY, s.ink_dim))
                        .child(button(
                            s,
                            "Update all",
                            Kind::Primary,
                            Message::Batch(vec![
                                Message::InTerminal(
                                    "sh -c 'yay -Syu; echo; read -p \"Done. Press Enter to close.\" _'",
                                    "Updates",
                                ),
                                Message::Close,
                            ]),
                        )),
                )],
            );
            let rows = list
                .iter()
                .map(|p| {
                    let mut r = row()
                        .w_full()
                        .gap(tok::L)
                        .center_cross()
                        .child(el().grow().child(label(p.name.clone(), text::BODY, s.ink)))
                        .child(label(
                            format!("{}  →  {}", p.from, p.to),
                            text::SMALL,
                            s.ink_dim,
                        ));
                    if p.aur {
                        r = r.child(el().padding(tok::S, tok::HAIR).child(label(
                            "AUR",
                            text::CAPTION,
                            s.ink_dim,
                        )));
                    }
                    Some(plain_row(r, 38.0).key(p.name.clone()))
                })
                .collect();
            [head, group(s, Some("Packages"), rows)]
                .into_iter()
                .flatten()
                .collect()
        }
    };
    let Some(fw) = &st.firmware else {
        let check = button_ink(
            s,
            if st.firmware_checking {
                "Checking…"
            } else {
                "Check"
            },
            if st.firmware_checking {
                s.ink_dim
            } else {
                s.ink
            },
            if st.firmware_checking {
                Message::Batch(Vec::new())
            } else {
                Message::CheckFirmware
            },
        );
        out.extend(group(
            s,
            Some("Firmware"),
            vec![row_of(s, "Device firmware", None, check)],
        ));
        return out;
    };
    if fw.is_empty() {
        out.extend(group(
            s,
            Some("Firmware"),
            vec![value_row(s, "Up to date", String::new())],
        ));
    } else {
        let rows = fw
            .iter()
            .map(|f| {
                let mut note = Vec::new();
                if f.needs_ac {
                    note.push("plug in first");
                }
                if f.needs_reboot {
                    note.push("restarts to install");
                }
                let words = col()
                    .grow()
                    .gap(tok::XXS)
                    .child(label(f.device.clone(), text::BODY, s.ink))
                    .child(label(
                        if note.is_empty() {
                            format!("{} → {}", f.from, f.to)
                        } else {
                            format!("{} → {} · {}", f.from, f.to, note.join(", "))
                        },
                        text::CAPTION,
                        s.ink_dim,
                    ));
                Some(plain_row(
                    row()
                        .w_full()
                        .gap(tok::L)
                        .center_cross()
                        .child(words)
                        .child(button_ink(
                            s,
                            "Update…",
                            s.ink,
                            Message::FirmwareUpdate(f.id.clone()),
                        )),
                    56.0,
                ))
            })
            .collect();
        out.extend(group(s, Some("Firmware"), rows));
    }
    out
}
