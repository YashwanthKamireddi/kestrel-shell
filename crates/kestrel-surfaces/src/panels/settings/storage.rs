//! Settings › Storage: the computer's filesystems and the drives plugged in (udisks), each with
//! how full it is, and what fills the home folder.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::View;
use crate::ui::fmt;

/// Opens a folder in the file manager and closes Settings.
pub(super) fn open_folder(path: String) -> Act<Message> {
    // The file manager chosen in Default apps (a terminal one too).
    Act::Do(crate::api::Command::OpenDefault {
        kind: "files".into(),
        path,
    })
    .and(Act::Close)
}

/// A row of one thing that fills space: its glyph, its name over its share (on the kit's
/// track), what it says at the end, then `actions`.
fn share_row(
    s: Scheme,
    icon: Icon,
    name: String,
    share: f32,
    value: String,
    actions: Vec<View>,
) -> View {
    use super::kit::{line, number, share_bar};
    let fill = crate::theme::Mark::fullness(share).map_or(s.ink_dim, |m| m.color(s));
    line(Height::Row2)
        .child(ui::icon(s, icon, Role::Body, Ink::Secondary))
        .child(
            ui::stack(Space::Tight)
                .grow()
                .child(ui::text_cut(s, name, Role::Body, Ink::Primary))
                .child(share_bar(s, share, fill)),
        )
        .child(number(s, value, Role::Body, Ink::Secondary))
        .children(actions)
}

/// The page: This computer, Drives, Home folder.
pub(super) fn storage_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, glyph_button, group, pressable_row, send, waiting};
    let s = cx.scheme;
    let volume = |v: &crate::services::disks::Volume| -> Option<View> {
        if !matches(&v.name) && !matches("storage") {
            return None;
        }
        let used = v.free.map(|f| v.size.saturating_sub(f));
        let share = used.map_or(0.0, |u| u as f32 / v.size.max(1) as f32);
        let value = match v.free {
            Some(f) => format!(
                "{} free of {}",
                fmt::bytes(f).as_str(),
                fmt::bytes(v.size).as_str()
            ),
            None => fmt::bytes(v.size).as_str().to_string(),
        };
        let mut actions = Vec::new();
        if v.removable || v.mount.as_deref().is_some_and(|m| m != "/" && m != "/boot") {
            actions.push(button(
                s,
                "Open",
                Kind::Ghost,
                Message::VolumeOpen(v.path.clone(), v.mount.clone()),
            ));
        }
        if v.removable {
            actions.push(glyph_button(
                s,
                Icon::Eject,
                Some(Message::VolumeEject(v.path.clone(), v.drive.clone())),
            ));
        }
        let icon = if v.removable {
            Icon::Usb
        } else {
            Icon::HardDrive
        };
        Some(share_row(s, icon, v.name.clone(), share, value, actions).key(v.path.clone()))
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
    if let Some(why) = st
        .volumes_why
        .as_ref()
        .filter(|_| !super::view::searching())
    {
        out.push(waiting(s, Icon::HardDrive, why));
    }
    out.extend(group(s, Some("This computer"), fixed));
    out.extend(group(s, Some("Drives"), plugged));
    match &st.usage {
        None if !super::view::searching() => {
            out.push(waiting(s, Icon::HardDrive, "Measuring your home folder…"));
        }
        None => {}
        Some((total, items)) => {
            // Each of its biggest folders, opened by a press.
            let rows = items
                .iter()
                .filter_map(|(p, n)| {
                    let name = p
                        .file_name()
                        .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
                    if !matches(&name) && !matches("home folder") {
                        return None;
                    }
                    let share = *n as f32 / (*total).max(1) as f32;
                    Some(Some(
                        pressable_row(
                            s,
                            share_row(
                                s,
                                Icon::Folder,
                                name.clone(),
                                share,
                                fmt::bytes(*n).as_str().to_string(),
                                Vec::new(),
                            ),
                        )
                        .key(name)
                        .on_press(send(Message::VolumeOpen(
                            String::new(),
                            Some(p.to_string_lossy().into_owned()),
                        ))),
                    ))
                })
                .collect();
            out.extend(group(s, Some("Home folder"), rows));
        }
    }
    out
}
