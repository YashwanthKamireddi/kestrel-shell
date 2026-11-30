//! Settings › storage: its page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// Opens a folder in the file manager and closes Settings.
pub(super) fn open_folder(path: String) -> Act<Message> {
    // The file manager chosen in Default apps (a terminal one too).
    Act::Command(format!("open-default files {path}")).and(Act::Close)
}

/// "131 GB", "980 MB".
pub(super) fn bytes_text(b: u64) -> String {
    let gb = b as f64 / 1e9;
    if gb >= 1000.0 {
        format!("{:.1} TB", gb / 1000.0)
    } else if gb >= 1.0 {
        format!("{gb:.0} GB")
    } else {
        format!("{:.0} MB", b as f64 / 1e6)
    }
}

/// The page on kestrel's own core.
pub(super) fn storage_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, group, send, share_bar, waiting};
    use crate::ui::control::Kind;
    use crate::ui::core::{icon, kind, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let volume = |v: &crate::services::disks::Volume| -> Option<crate::ui::core::View> {
        let used = v.free.map(|f| v.size.saturating_sub(f));
        let share = used.map_or(0.0, |u| u as f32 / v.size.max(1) as f32);
        let line = match (used, v.free) {
            (Some(_), Some(f)) => format!("{} free of {}", bytes_text(f), bytes_text(v.size)),
            _ => bytes_text(v.size),
        };
        let mut actions = row().gap(tok::S).center_cross();
        if v.removable || v.mount.as_deref().is_some_and(|m| m != "/" && m != "/boot") {
            actions = actions.child(button_ink(
                s,
                "Open",
                s.ink,
                Message::VolumeOpen(v.path.clone(), v.mount.clone()),
            ));
        }
        if v.removable {
            actions = actions.child(
                kind(
                    el().padding(tok::S, tok::S).radius(tok::FULL).child(icon(
                        Icon::Eject,
                        tok::ICON,
                        s.ink,
                    )),
                    s,
                    Kind::Ghost,
                )
                .on_press(send(Message::VolumeEject(v.path.clone(), v.drive.clone()))),
            );
        }
        Some(
            col()
                .key(v.path.clone())
                .w_full()
                .padding(tok::XL, tok::L)
                .gap(tok::M)
                .child(
                    row()
                        .w_full()
                        .gap(tok::L)
                        .center_cross()
                        .child(icon(
                            if v.removable {
                                Icon::Usb
                            } else {
                                Icon::HardDrive
                            },
                            18.0,
                            s.ink_dim,
                        ))
                        .child(
                            col()
                                .grow()
                                .gap(tok::HAIR)
                                .child(label(v.name.clone(), text::BODY, s.ink))
                                .child(label(line, text::CAPTION, s.ink_dim)),
                        )
                        .child(actions),
                )
                .child(share_bar(
                    share,
                    4.0,
                    if share > 0.9 { s.bad } else { s.accent },
                    s.ink.scale_alpha(tok::FILL * s.opacity),
                )),
        )
    };
    let fixed: Vec<_> = st
        .volumes
        .iter()
        .filter(|v| !v.removable)
        .map(volume)
        .collect();
    let plugged: Vec<_> = st
        .volumes
        .iter()
        .filter(|v| v.removable)
        .map(volume)
        .collect();
    let mut out = Vec::new();
    out.extend(group(s, Some("This computer"), fixed));
    out.extend(group(s, Some("Drives"), plugged));
    match &st.usage {
        None => out.push(waiting(s, Icon::HardDrive, "Measuring your home folder…")),
        Some((total, items)) => {
            let rows = items
                .iter()
                .map(|(p, n)| {
                    let name = p
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    let share = *n as f32 / (*total).max(1) as f32;
                    Some(
                        kind(
                            col()
                                .key(name.clone())
                                .w_full()
                                .padding(tok::XL, tok::L)
                                .gap(tok::S)
                                .child(
                                    row()
                                        .w_full()
                                        .gap(tok::L)
                                        .center_cross()
                                        .child(icon(Icon::Folder, tok::ICON, s.ink_dim))
                                        .child(el().grow().child(label(name, text::BODY, s.ink)))
                                        .child(label(bytes_text(*n), text::SMALL, s.ink_dim)),
                                )
                                .child(share_bar(
                                    share,
                                    3.0,
                                    s.accent,
                                    crate::theme::Color::TRANSPARENT,
                                )),
                            s,
                            Kind::Ghost,
                        )
                        .on_press(send(Message::VolumeOpen(
                            String::new(),
                            Some(p.to_string_lossy().into_owned()),
                        ))),
                    )
                })
                .collect();
            out.extend(group(s, Some("Home folder"), rows));
        }
    }
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
