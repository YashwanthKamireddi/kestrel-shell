//! Settings › Network: preferences only (DESIGN-SYSTEM §9 rule 7). The networks, the radios,
//! joining, forgetting and every reading of a connection are the Wi-Fi tile's page's (the Desk),
//! one › row away; here stay the IP settings of the connection online and the hotspot (the QA
//! audit of 2026-12-15: 33 rows to 10).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::theme::Height;
use crate::ui::control::Kind;
use crate::ui::core::View;

/// The page: Wi-Fi (its networks, on the Desk), IP settings, Hotspot.
pub(super) fn network_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::{group, link_row, waiting};
    let s = cx.scheme;
    let n = &cx.net;
    if !n.available {
        // Says why (a failed state says why), never rows for a service that is not there.
        return if super::view::searching() {
            Vec::new()
        } else {
            vec![waiting(s, Icon::WifiOff, "NetworkManager is not running")]
        };
    }
    let wifi = n.has_wifi.then(|| {
        group(
            s,
            Some("Wi-Fi"),
            vec![link_row(
                s,
                "Wi-Fi networks",
                Message::Desk(crate::panels::desk::DeskPage::Wifi),
            )],
        )
    });
    let hotspot = n.has_wifi.then(|| hotspot(st, cx));
    [wifi.flatten(), ip_settings(st, cx), hotspot.flatten()]
        .into_iter()
        .flatten()
        .collect()
}

/// The IP settings of the connection online: the address automatic or typed, the DNS the
/// network's or typed, and Revert and Apply while they differ from what is saved.
fn ip_settings(st: &State, cx: &Cx<'_>) -> Option<View> {
    use super::kit::{Copied, button, copy_row, field, group, line, row_of, segments};
    let s = cx.scheme;
    let n = &cx.net;
    let (_, name) = st.ip_for.as_ref()?;
    let e = &st.ip_edit;
    let now = n
        .wired
        .as_ref()
        .and_then(|w| w.details.as_ref())
        .filter(|_| n.link == crate::services::network::Link::Wired)
        .or(n.details.as_ref());
    let (now_ip, now_gw) = (
        now.and_then(|d| d.ipv4.clone()).unwrap_or_default(),
        now.and_then(|d| d.gateway.clone()).unwrap_or_default(),
    );
    let set = |f: &dyn Fn(&mut IpEdit)| {
        let mut x = e.clone();
        f(&mut x);
        Message::IpEdit(x)
    };
    // A typed field of the edit: `put` writes the words into their place.
    let typed = |placeholder: &str, now: &str, put: fn(&mut IpEdit, String)| {
        let base = e.clone();
        field(
            s,
            placeholder,
            now,
            move |t| {
                let mut x = base.clone();
                put(&mut x, t);
                Message::IpEdit(x)
            },
            Some(Message::IpApply),
            false,
        )
    };
    let mut rows = vec![
        copy_row(s, "Connection", name.clone(), Copied::Words),
        row_of(
            s,
            "IP address",
            None,
            segments(
                s,
                &[
                    ("Automatic", !e.manual, set(&|x| x.manual = false)),
                    (
                        "Manual",
                        e.manual,
                        set(&|x| {
                            x.manual = true;
                            if x.address.is_empty() {
                                x.address.clone_from(&now_ip);
                            }
                            if x.router.is_empty() {
                                x.router.clone_from(&now_gw);
                            }
                        }),
                    ),
                ],
            ),
        ),
    ];
    if e.manual {
        rows.push(row_of(
            s,
            "Address",
            None,
            typed("Address", &e.address, |x, t| x.address = t),
        ));
        rows.push(row_of(
            s,
            "Router",
            None,
            typed("Router", &e.router, |x, t| x.router = t),
        ));
    }
    rows.push(row_of(
        s,
        "DNS",
        None,
        segments(
            s,
            &[
                ("Automatic", !e.custom_dns, set(&|x| x.custom_dns = false)),
                ("Custom", e.custom_dns, set(&|x| x.custom_dns = true)),
            ],
        ),
    ));
    if e.custom_dns {
        rows.push(row_of(
            s,
            "Servers",
            None,
            typed("Servers", &e.dns, |x, t| x.dns = t),
        ));
    }
    if *e != IpEdit::from(&st.ip_saved) {
        // The edit's own buttons, at its foot (not a setting: never searched away).
        rows.push(Some(
            line(Height::Row)
                .child(kestrel_ui::el().grow())
                .child(button(
                    s,
                    "Revert",
                    Kind::Ghost,
                    Message::IpEdit(IpEdit::from(&st.ip_saved)),
                ))
                .child(button(s, "Apply", Kind::Primary, Message::IpApply)),
        ));
    }
    group(s, Some("IP settings"), rows)
}

/// The hotspot: running (its name and password to copy), ready to start over Ethernet (a name
/// and a password typed), or why it can't start.
fn hotspot(st: &State, cx: &Cx<'_>) -> Option<View> {
    use super::kit::{Copied, copy_row, field, group, row_of, switch};
    let s = cx.scheme;
    let n = &cx.net;
    let wired_up = n.wired.as_ref().is_some_and(|w| w.connected);
    let mut rows = Vec::new();
    if n.hotspot {
        rows.push(row_of(
            s,
            "Hotspot",
            None,
            switch(s, true, "hotspot", Message::HotspotOn(false)),
        ));
        if let Some(h) = &st.hotspot {
            rows.push(copy_row(s, "Name", h.name.clone(), Copied::Words));
            rows.push(copy_row(s, "Password", h.password.clone(), Copied::Machine));
        }
    } else if wired_up {
        rows.push(row_of(
            s,
            "Hotspot",
            None,
            switch(s, false, "hotspot", Message::HotspotOn(true)),
        ));
        let (name, pass) = st.hotspot_edit.clone();
        let p2 = pass.clone();
        rows.push(row_of(
            s,
            "Name",
            None,
            field(
                s,
                "Name",
                &name,
                move |t| Message::HotspotEdit(t, p2.clone()),
                None,
                false,
            ),
        ));
        rows.push(row_of(
            s,
            "Password",
            None,
            field(
                s,
                "Password",
                &pass,
                move |t| Message::HotspotEdit(name.clone(), t),
                Some(Message::HotspotOn(true)),
                false,
            ),
        ));
    } else {
        // Why it can't start, in its row's place (a hotspot shares the wired connection).
        rows.push(row_of(
            s,
            "Hotspot",
            Some("Needs an Ethernet connection"),
            kestrel_ui::el(),
        ));
    }
    group(s, Some("Hotspot"), rows)
}
