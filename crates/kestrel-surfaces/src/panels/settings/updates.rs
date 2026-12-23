//! Settings › Updates: the packages waiting (repos and the AUR, `services::updates`), updated
//! all at once in the terminal with the AUR helper there is; and device firmware (fwupd),
//! asked for only on request.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::{Height, Ink, Machine, Role, Space};
use crate::ui::control::Kind;
use crate::ui::core::View;

/// The command that updates everything, by the AUR helper installed (paru, then yay), else
/// pacman alone (the repos only): the first one found on `PATH`. The terminal stays open on
/// what it said until a key is pressed (its state, "Done.", no instruction).
pub(super) fn update_command() -> &'static str {
    let on_path = |name: &str| {
        std::env::var_os("PATH")
            .is_some_and(|p| std::env::split_paths(&p).any(|d| d.join(name).is_file()))
    };
    if on_path("paru") {
        "sh -c 'paru -Syu; echo; read -r -p \"Done.\" _'"
    } else if on_path("yay") {
        "sh -c 'yay -Syu; echo; read -r -p \"Done.\" _'"
    } else {
        "sh -c 'sudo pacman -Syu; echo; read -r -p \"Done.\" _'"
    }
}

/// The page: Packages (how many, Check again and Update all, then each), Firmware.
pub(super) fn updates_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, group, line, row_of, under_way, value_row, waiting};
    let s = cx.scheme;
    let searching = super::view::searching();
    let again = || button(s, "Check again", Kind::Ghost, Message::CheckUpdates);
    let mut out = Vec::new();
    match &st.updates {
        None if !searching => out.push(waiting(s, Icon::PackageUpdate, "Checking for updates…")),
        None => {}
        // The check failed: said, never "Up to date".
        Some(Err(why)) => {
            out.extend(group(
                s,
                Some("Packages"),
                vec![row_of(s, "Updates", Some(why), again())],
            ));
        }
        Some(Ok((list, _))) if list.is_empty() => {
            out.extend(group(
                s,
                Some("Packages"),
                vec![row_of(s, "Up to date", None, again())],
            ));
        }
        Some(Ok((list, aur))) => {
            let n = list.len();
            let mut rows = vec![row_of(
                s,
                &if n == 1 {
                    "1 update".to_string()
                } else {
                    format!("{n} updates")
                },
                (!aur).then_some("The AUR can’t be reached: its packages are not counted"),
                ui::row(Space::Related)
                    .center_cross()
                    .child(again())
                    .child(button(
                        s,
                        "Update all",
                        Kind::Primary,
                        Message::Batch(vec![
                            Message::InTerminal(update_command(), "Updates"),
                            Message::Close,
                        ]),
                    )),
            )];
            // Each package: its name, its versions (machine text), and where it comes from
            // when that is the AUR.
            rows.extend(
                list.iter()
                    .filter(|p| super::view::matches(&p.name) || super::view::matches("updates"))
                    .map(|p| {
                        Some(
                            line(Height::Row)
                                .key(p.name.clone())
                                .child(kestrel_ui::el().grow().child(ui::text_cut(
                                    s,
                                    p.name.clone(),
                                    Role::Body,
                                    Ink::Primary,
                                )))
                                .child(ui::machine(
                                    s,
                                    format!("{} → {}", p.from, p.to),
                                    Machine::Caption,
                                    Ink::Secondary,
                                ))
                                .children(
                                    p.aur
                                        .then(|| ui::text(s, "AUR", Role::Caption, Ink::Tertiary)),
                                ),
                        )
                    }),
            );
            out.extend(group(s, Some("Packages"), rows));
        }
    }
    let firmware = match &st.firmware {
        None => vec![row_of(
            s,
            "Device firmware",
            None,
            if st.firmware_checking {
                under_way(s, "Checking…")
            } else {
                button(s, "Check", Kind::Ghost, Message::CheckFirmware)
            },
        )],
        Some(fw) if fw.is_empty() => vec![value_row(s, "Device firmware", "Up to date".into())],
        Some(fw) => fw
            .iter()
            .map(|f| {
                let mut note = format!("{} → {}", f.from, f.to);
                if f.needs_ac {
                    note += " · on the charger only";
                }
                if f.needs_reboot {
                    note += " · restarts to install";
                }
                row_of(
                    s,
                    &f.device,
                    Some(&note),
                    button(
                        s,
                        "Update…",
                        Kind::Ghost,
                        Message::FirmwareUpdate(f.id.clone()),
                    ),
                )
            })
            .collect(),
    };
    out.extend(group(s, Some("Firmware"), firmware));
    out
}
