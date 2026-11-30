//! Settings › about: its page.

use super::*;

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

/// The page on kestrel's own core.
pub(super) fn about_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, field_focus, group, row_of, value_row};
    use crate::ui::core::label;
    let s = cx.scheme;
    let Some(a) = &st.about else {
        return Vec::new();
    };
    let mut hardware = vec![
        value_row(s, "Processor", a.processor.clone()),
        value_row(s, "Memory", a.memory.clone()),
    ];
    for g in &a.graphics {
        hardware.push(value_row(s, "Graphics", g.clone()));
    }
    hardware.push(value_row(s, "Disk", a.disk.clone()));
    let name = match &st.rename {
        Some(t) => field_focus(
            s,
            "Name",
            t,
            |t| Message::Rename(Some(t)),
            Some(Message::RenameSubmit),
            false,
        ),
        None => button_ink(
            s,
            &a.hostname,
            s.ink,
            Message::Rename(Some(a.hostname.clone())),
        ),
    };
    [
        group(
            s,
            None,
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
            ],
        ),
        group(
            s,
            None,
            vec![row_of(
                s,
                "System report",
                None,
                button_ink(s, "Copy", s.ink, Message::Copy(system_report(a))),
            )],
        ),
    ]
    .into_iter()
    .flatten()
    .chain(st.error.clone().map(|e| label(e, text::SMALL, s.bad)))
    .collect()
}
