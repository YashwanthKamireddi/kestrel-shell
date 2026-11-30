//! Settings › bluetooth: its page.

use super::*;
use crate::app::Change;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// A name that becomes a field when clicked, on the core (`renamable`).
pub(super) fn renamable_core(
    s: Scheme,
    st: &State,
    target: Option<String>,
    now: String,
) -> crate::ui::core::View {
    use super::kit::{field_focus, send};
    use crate::ui::core::{kind, label};
    match &st.bt_rename {
        Some((t, text)) if *t == target => field_focus(
            s,
            "Name",
            text,
            Message::BtRenameText,
            Some(Message::BtRenameDone),
            false,
        ),
        _ => kind(
            kestrel_ui::el()
                .padding(tok::L, tok::XS)
                .radius(tok::FULL)
                .child(label(now.clone(), text::BODY, s.ink_dim)),
            s,
            crate::ui::control::Kind::Ghost,
        )
        .on_press(send(Message::BtRename(target, now))),
    }
}

/// The page on kestrel's own core.
pub(super) fn bluetooth_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{button_ink, copy_row, group, plain_row, row_of, send, switch, waiting};
    use crate::ui::control::Kind;
    use crate::ui::core::{icon, kind, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let b = &cx.bt;
    let mut out = Vec::new();
    if !b.available {
        out.push(
            el().w_full()
                .padding(tok::NONE, tok::XXL)
                .center()
                .child(icon(Icon::Bluetooth, tok::ICON_XL, s.ink_faint)),
        );
        return out;
    }
    let mut top = vec![row_of(
        s,
        "Bluetooth",
        None,
        switch(s, b.powered, "bt", chg(Change::Bluetooth(!b.powered))),
    )];
    if b.powered {
        top.push(row_of(
            s,
            "Name",
            Some(if b.discoverable {
                "Visible to devices nearby while this page is open"
            } else {
                "Other devices see this name"
            }),
            renamable_core(s, st, None, b.name.clone()),
        ));
        if !b.address.is_empty() {
            top.push(copy_row(s, "Address", b.address.clone()));
        }
    }
    out.extend(group(s, None, top));
    if !b.powered {
        return out;
    }
    let mut mine = Vec::new();
    for d in &b.devices {
        if !matches(&d.name) && !matches("bluetooth") {
            continue;
        }
        let busy = cx.in_progress(&d.path);
        let err = cx
            .device_error
            .as_ref()
            .filter(|(p, _)| *p == d.path)
            .map(|(_, w)| w.clone());
        let state = match (busy, d.connected, d.battery) {
            (Some(true), _, _) => "Connecting…".to_string(),
            (Some(false), _, _) => "Disconnecting…".to_string(),
            _ if err.is_some() => err.unwrap_or_default(),
            (None, true, Some(p)) => format!("Connected · battery {p}%"),
            (None, true, None) => "Connected".to_string(),
            (None, false, _) => "Not connected".to_string(),
        };
        let armed = st.forget.as_deref() == Some(d.path.as_str());
        let name = match &st.bt_rename {
            Some((Some(p), _)) if *p == d.path => {
                renamable_core(s, st, Some(d.path.clone()), d.name.clone())
            }
            _ => col()
                .child(
                    kind(
                        el().padding(tok::S, tok::XXS)
                            .radius(tok::R_ROW())
                            .child(label(d.name.clone(), text::BODY, s.ink)),
                        s,
                        Kind::Ghost,
                    )
                    .on_press(send(Message::BtRename(
                        Some(d.path.clone()),
                        d.name.clone(),
                    ))),
                )
                .child(el().padding(tok::S, tok::NONE).child(label(
                    state,
                    text::CAPTION,
                    s.ink_dim,
                ))),
        };
        mine.push(Some(
            plain_row(
                row()
                    .w_full()
                    .gap(tok::L)
                    .center_cross()
                    .child(icon(
                        crate::panels::control::device_icon(&d.icon),
                        18.0,
                        if d.connected { s.accent } else { s.ink_dim },
                    ))
                    .child(el().grow().child(name))
                    .child(button_ink(
                        s,
                        if d.connected { "Disconnect" } else { "Connect" },
                        s.ink,
                        chg(Change::Device {
                            path: d.path.clone(),
                            connect: !d.connected,
                        }),
                    ))
                    .child(button_ink(
                        s,
                        if armed { "Forget?" } else { "Forget" },
                        if armed { s.bad } else { s.ink },
                        Message::Forget(d.path.clone()),
                    )),
                56.0,
            )
            .key(d.path.clone()),
        ));
    }
    out.extend(group(s, Some("My devices"), mine));
    let mut near = Vec::new();
    for d in crate::panels::control::in_order(&b.nearby, &st.nearby_order, |d| &d.path) {
        if !matches(&d.name) && !matches("bluetooth") {
            continue;
        }
        let pairing = cx.pairing == Some(d.path.as_str());
        let err = cx
            .device_error
            .as_ref()
            .filter(|(p, _)| *p == d.path)
            .map(|(_, w)| w.clone());
        let mut words = col()
            .grow()
            .gap(tok::XXS)
            .child(label(d.name.clone(), text::BODY, s.ink));
        if pairing {
            words = words.child(label("Pairing…", text::CAPTION, s.ink_dim));
        } else if let Some(e) = err {
            words = words.child(label(e, text::CAPTION, s.bad));
        }
        let pair = if cx.pairing.is_none() {
            button_ink(s, "Pair", s.ink, chg(Change::Pair(d.path.clone())))
        } else {
            crate::ui::core::pill(s, label("Pair", text::SMALL, s.ink_faint), Kind::Tonal)
        };
        near.push(Some(
            plain_row(
                row()
                    .w_full()
                    .gap(tok::L)
                    .center_cross()
                    .child(icon(
                        crate::panels::control::device_icon(&d.icon),
                        18.0,
                        s.ink_dim,
                    ))
                    .child(words)
                    .child(pair),
                52.0,
            )
            .key(d.path.clone()),
        ));
    }
    if near.is_empty() {
        near.push(Some(waiting(s, Icon::Search, "Looking for devices…")));
    }
    out.extend(group(s, Some("Devices nearby"), near));
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
