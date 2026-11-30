//! The control centre's bluetooth page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

pub fn device_icon(icon_name: &str) -> Icon {
    match icon_name {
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

/// `bt_page` on the core.
pub(super) fn bt_core(st: &State, cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{el, row};
    let s = cx.scheme;
    let to_app = |m: Message| crate::app::Message::Panel(crate::panels::Message::Control(m));
    let b = &cx.bt;
    let header = k::subpage_header(
        s,
        "Bluetooth",
        to_app(Message::Page(Page::Main)),
        k::switch(
            s,
            b.powered,
            "bt",
            send(to_app(Message::Bluetooth(!b.powered))),
        ),
    );
    let mut parts = vec![("header".to_string(), header)];
    if !b.powered {
        parts.push((
            "off".into(),
            el().w_full()
                .padding(tok::NONE, tok::XXL)
                .center()
                .child(k::icon(Icon::BluetoothOff, tok::ICON_XL, s.ink_faint)),
        ));
        return parts;
    }
    let mut list = kestrel_ui::col().w_full().gap(tok::XXS);
    for d in &b.devices {
        let busy = cx.in_progress(&d.path);
        let err = cx
            .device_error
            .as_ref()
            .filter(|(p, _)| *p == d.path)
            .map(|(_, w)| w.clone());
        let sub = match (d.connected, d.battery) {
            _ if busy.is_some() => Some(
                if busy == Some(true) {
                    "Connecting…"
                } else {
                    "Disconnecting…"
                }
                .into(),
            ),
            _ if err.is_some() => err,
            (true, Some(p)) => Some(format!("Connected · {p}%")),
            (true, None) => Some("Connected".into()),
            (false, _) => None,
        };
        let armed = st.forget.as_deref() == Some(d.path.as_str());
        let forget = if armed {
            k::kind(
                el().padding(tok::L, tok::XS)
                    .radius(tok::FULL)
                    .child(k::label_w("Forget?", text::SMALL, s.base, theme::MEDIUM)),
                s,
                Kind::Danger,
            )
            .on_press(send(to_app(Message::Forget(d.path.clone()))))
        } else {
            k::kind(
                el().padding(tok::S, tok::S)
                    .radius(tok::FULL)
                    .child(k::icon(Icon::X, tok::ICON, s.ink_dim)),
                s,
                Kind::Ghost,
            )
            .on_press(send(to_app(Message::Forget(d.path.clone()))))
        };
        list = list.child(
            k::list_row(
                s,
                k::icon(
                    device_icon(&d.icon),
                    tok::ICON,
                    if busy.is_some() || d.connected {
                        s.accent
                    } else {
                        s.ink
                    },
                ),
                d.name.clone(),
                sub,
                forget,
                d.connected,
                Some(to_app(Message::Device(d.path.clone(), d.connected))),
            )
            .key(d.path.clone()),
        );
    }
    // Devices nearby (searched for while this page is open).
    list = list.child(
        row()
            .w_full()
            .pad(tok::L, tok::L, tok::L, tok::XS)
            .center_cross()
            .child(el().grow().child(k::label_w(
                "Nearby",
                text::SMALL,
                s.ink_dim,
                theme::SEMIBOLD,
            )))
            .child(k::icon(
                Icon::Search,
                tok::ICON_S,
                if b.discovering {
                    s.ink_dim
                } else {
                    s.ink_faint
                },
            )),
    );
    for d in in_order(&b.nearby, &st.nearby_order, |d| &d.path) {
        let pairing = cx.pairing == Some(d.path.as_str());
        let sub = if pairing {
            Some("Pairing…".to_string())
        } else {
            cx.device_error
                .as_ref()
                .filter(|(p, _)| *p == d.path)
                .map(|(_, w)| w.clone())
        };
        list = list.child(
            k::list_row(
                s,
                k::icon(
                    device_icon(&d.icon),
                    tok::ICON,
                    if pairing { s.accent } else { s.ink_dim },
                ),
                d.name.clone(),
                sub,
                el(),
                false,
                cx.pairing
                    .is_none()
                    .then(|| to_app(Message::Pair(d.path.clone()))),
            )
            .key(format!("near-{}", d.path)),
        );
    }
    parts.push(("list".into(), list));
    parts
}
