//! The Bluetooth tile's page (DESIGN-SYSTEM §10 #9): the radio's switch, the paired devices
//! (a press connects or disconnects; the AirPods' door opens each bud and the case; Forget is in
//! a device's menu, Ctrl+K or a right click, asked first: §12 #6) and the devices nearby (a
//! press pairs). Each device's row is one (`paired_row`, `nearby_row`): Settings › Bluetooth
//! embeds the same rows (S11).

#![deny(clippy::disallowed_methods)]

use super::column::{door, line, words};
use super::*;
use crate::services::bluetooth::Device;
use crate::theme::{Height, Ink, Role, Space};
use crate::ui::core::{self as k, Lit, View, send};

/// A device's glyph, one per device everywhere (the Bluetooth page, Command, the AirPods'
/// bar item and page): AirPods are earbuds (they were headphones in the bar and the list and
/// earbuds on their own page: CONSISTENCY-2026-12-16 A8); else by BlueZ's icon name.
pub fn device_icon(d: &Device) -> Icon {
    if crate::services::airpods::is_airpods(&d.modalias, &d.icon) {
        return Icon::Earbuds;
    }
    match d.icon.as_str() {
        n if n.contains("headset") || n.contains("headphone") => Icon::Headphones,
        n if n.contains("mouse") => Icon::Mouse,
        n if n.contains("keyboard") => Icon::Keyboard,
        n if n.contains("phone") => Icon::Smartphone,
        n if n.contains("computer") => Icon::Laptop,
        n if n.contains("audio") || n.contains("speaker") => Icon::Speaker,
        n if n.contains("gaming") || n.contains("joystick") => Icon::Gamepad2,
        n if n.contains("watch") => Icon::Watch,
        _ => Icon::Bluetooth,
    }
}

/// A connected device's charge, in the one format every place uses (DESIGN-SYSTEM §10 #9):
/// AirPods' lower bud (each bud and the case are on their page), a headset's, else what BlueZ
/// reports. None when nothing is known.
pub fn charge(cx: &Cx<'_>, d: &Device) -> Option<crate::ui::Figure> {
    let pods = cx
        .pods
        .filter(|_| crate::services::airpods::is_airpods(&d.modalias, &d.icon));
    let level = match pods {
        Some(p) => match (p.headset, p.left, p.right) {
            (Some(h), _, _) => Some(h.level),
            (None, Some(l), Some(r)) => Some(l.level.min(r.level)),
            (None, Some(c), None) | (None, None, Some(c)) => Some(c.level),
            _ => d.battery,
        },
        None => d.battery,
    };
    level.map(|l| crate::ui::fmt::percent(f32::from(l)))
}

/// Whether `d` is the connected AirPods, whose own page has each bud and the case.
fn pods(cx: &Cx<'_>, d: &Device) -> bool {
    d.connected && cx.pods.is_some() && crate::services::airpods::is_airpods(&d.modalias, &d.icon)
}

/// Why the last connect or pair of `d` failed, if it did.
fn device_error(cx: &Cx<'_>, d: &Device) -> Option<String> {
    cx.device_error
        .filter(|(p, _)| *p == d.path)
        .map(|(_, w)| w.clone())
}

/// A paired device's row: its kind, its name (or `name`, the surface's own: Settings renames
/// it in place) over what it is doing ("Connected · 87%", joining, why the last connect
/// failed, in ink), the AirPods' door, and what the surface puts at its end (Settings' Forget);
/// pressed, it connects or disconnects.
pub fn paired_row(
    s: Scheme,
    cx: &Cx<'_>,
    d: &Device,
    name: Option<View>,
    end: Option<View>,
) -> View {
    let (state, why) = match cx.in_progress(&d.path) {
        Some(true) => ("Connecting…".to_string(), false),
        Some(false) => ("Disconnecting…".to_string(), false),
        None => match device_error(cx, d) {
            Some(e) => (e, true),
            None => (
                match (d.connected, charge(cx, d)) {
                    (true, Some(c)) => format!("Connected · {}", c.as_str()),
                    (true, None) => "Connected".to_string(),
                    (false, _) => "Not connected".to_string(),
                },
                false,
            ),
        },
    };
    let ink = if why { Ink::Primary } else { Ink::Secondary };
    let shown = match name {
        Some(n) => {
            ui::stack(Space::None)
                .grow()
                .child(n)
                .child(ui::text_cut(s, state, Role::Caption, ink))
        }
        None => words(s, d.name.clone(), state, ink),
    };
    let row = line(Height::Row2)
        .child(super::column::lead_glyph(
            s,
            device_icon(d),
            if d.connected {
                Ink::Primary
            } else {
                Ink::Secondary
            },
        ))
        .child(shown)
        .children(pods(cx, d).then(|| door(s, DeskPage::AirPods)))
        .children(end);
    k::hairline(s, row, Lit::Rest)
        .key(d.path.clone())
        .on_press(send(wrap(Message::Device(d.path.clone(), d.connected))))
}

/// A device nearby: its kind, its name over its pairing or why it failed (in ink); pressed, it
/// pairs (one at a time: the others wait while one pairs).
pub fn nearby_row(s: Scheme, cx: &Cx<'_>, d: &Device) -> View {
    let (note, why) = if cx.pairing == Some(d.path.as_str()) {
        (Some("Pairing…".to_string()), false)
    } else {
        let e = device_error(cx, d);
        let why = e.is_some();
        (e, why)
    };
    let mut row = line(if note.is_some() {
        Height::Row2
    } else {
        Height::Row
    })
    .child(super::column::lead_glyph(s, device_icon(d), Ink::Secondary));
    row = match note {
        Some(n) => row.child(words(
            s,
            d.name.clone(),
            n,
            if why { Ink::Primary } else { Ink::Secondary },
        )),
        None => row.child(ui::row(Space::None).grow().child(ui::text_cut(
            s,
            d.name.clone(),
            Role::Body,
            Ink::Primary,
        ))),
    };
    let row = k::hairline(s, row, Lit::Rest).key(format!("near-{}", d.path));
    if cx.pairing.is_none() {
        row.on_press(send(wrap(Message::Pair(d.path.clone()))))
    } else {
        row
    }
}

/// A paired device's actions (Ctrl+K, a right click): connect or disconnect (Enter), the
/// AirPods' page, and Forget, apart at the end and asked first in its row (`column::press_of`).
fn device_acts(cx: &Cx<'_>, d: &Device) -> Vec<column::Act> {
    let mut v = vec![
        column::Act::new(
            if d.connected {
                Icon::BluetoothOff
            } else {
                Icon::Bluetooth
            },
            if d.connected { "Disconnect" } else { "Connect" },
            wrap(Message::Device(d.path.clone(), d.connected)),
        )
        .keys(&["\u{21b5}"]),
    ];
    if pods(cx, d) {
        v.push(column::Act::new(
            Icon::Earbuds,
            "Each bud and the case",
            wrap(Message::Page(DeskPage::AirPods)),
        ));
    }
    v.push(
        column::Act::new(Icon::X, "Forget", wrap(Message::Forget(d.path.clone())))
            .danger()
            .asks(format!("Forget {}?", d.name)),
    );
    v
}

/// The Desk's Bluetooth page: its switch at its head, the paired devices in the page's kept
/// order (connected first when it opened), then the devices nearby (looked for while it shows).
pub(super) fn bt_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let b = &cx.bt;
    let head = wifi::switch(s, b.powered, "bt", wrap(Message::Bluetooth(!b.powered)));
    let mut body = ui::stack(Space::None).w_full();
    if !b.powered {
        return (
            "Bluetooth".into(),
            Some(head),
            body.child(wifi::empty(s, Icon::BluetoothOff)),
        );
    }
    for d in in_order(&b.devices, &st.device_order, |d| &d.path) {
        let row = paired_row(s, cx, d, None, None);
        let key = format!("dev-{}", d.path);
        body = body.child(column::with_menu(st, s, &key, row, || device_acts(cx, d)));
    }
    body = body.child(
        line(Height::Control)
            .key("nearby-head")
            .child(ui::row(Space::None).grow().child(ui::text(
                s,
                "Devices nearby",
                Role::Label,
                Ink::Secondary,
            )))
            .child(ui::icon(
                s,
                Icon::Search,
                Role::Caption,
                if b.discovering {
                    Ink::Secondary
                } else {
                    Ink::Tertiary
                },
            )),
    );
    let near: Vec<&Device> = in_order(&b.nearby, &st.nearby_order, |d| &d.path);
    if near.is_empty() {
        body = body.child(wifi::empty(s, Icon::Search));
    }
    for d in near {
        body = body.child(nearby_row(s, cx, d));
    }
    (DeskPage::Bluetooth.name().into(), Some(head), body)
}
