//! Settings › About: this computer (its maker's name and the name it goes by), its hardware and
//! software, and the system report to copy.

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::ui::control::Kind;
use crate::ui::core::View;
use crate::ui::fmt;

/// The About page as text, one line each (the computer's name left out).
pub(super) fn system_report(a: &crate::services::about::About) -> String {
    let mut lines = vec![
        format!("Device: {}", a.device),
        format!("System: {}", a.os),
        format!("Kernel: {}", a.kernel),
        format!("Processor: {}", a.processor),
        format!("Memory: {}", a.memory),
    ];
    for g in &a.graphics {
        lines.push(format!("Graphics: {g}"));
    }
    lines.push(format!("Disk: {}", a.disk));
    lines.push(format!("Compositor: {}", a.compositor));
    lines.push(format!("Shell: kestrel {}", env!("CARGO_PKG_VERSION")));
    lines.join("\n")
}

/// The page: This computer (its device, its name, pressed to type a new one), Hardware,
/// Software (the system report copied from its end).
pub(super) fn about_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{button, field_focus, group, row_of, value_row};
    let s = cx.scheme;
    let Some(a) = &st.about else {
        // Being read (said, never a blank page); a search leaves it out.
        return if super::view::searching() {
            Vec::new()
        } else {
            vec![super::kit::empty(s, Icon::Laptop)]
        };
    };
    let mut hardware = vec![
        value_row(s, "Processor", a.processor.clone()),
        value_row(s, "Memory", a.memory.clone()),
    ];
    for g in &a.graphics {
        hardware.push(value_row(s, "Graphics", g.clone()));
    }
    hardware.push(value_row(s, "Disk", a.disk.clone()));
    // The battery's wear, a fact about the machine as its disk is (its charge is the Desk's).
    if let Some(h) = &st.health {
        let mut wear = format!("{} of new", fmt::percent(f32::from(h.percent)).as_str());
        if let Some(c) = h.cycles {
            wear = format!("{wear} · {c} cycles");
        }
        hardware.push(value_row(s, "Battery", wear));
    }
    let name = match st.rename() {
        Some(t) => field_focus(
            s,
            "Name",
            t,
            |t| Message::Rename(Some(t)),
            Some(Message::RenameSubmit),
            false,
        ),
        None => button(
            s,
            &a.hostname,
            Kind::Ghost,
            Message::Rename(Some(a.hostname.clone())),
        ),
    };
    [
        group(
            s,
            Some("This computer"),
            vec![
                value_row(s, "Device", a.device.clone()),
                row_of(s, "Name", None, name),
            ],
        ),
        group(s, Some("Hardware"), hardware),
        group(
            s,
            Some("Software"),
            vec![
                value_row(s, "System", a.os.clone()),
                value_row(s, "Kernel", a.kernel.clone()),
                value_row(s, "Compositor", a.compositor.clone()),
                value_row(s, "Shell", format!("kestrel {}", env!("CARGO_PKG_VERSION"))),
                value_row(s, "Up for", a.uptime.clone()),
                row_of(
                    s,
                    "System report",
                    None,
                    button(s, "Copy", Kind::Ghost, Message::Copy(system_report(a))),
                ),
            ],
        ),
    ]
    .into_iter()
    .flatten()
    .collect()
}
