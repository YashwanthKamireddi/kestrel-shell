//! Settings › network: its page.

use super::*;
use crate::app::Change;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// "Forget" and "Forget?" the same width (a button that grows when asked jumped under the
/// pointer), and the switches' caption spaced from it.
const FORGET_W: f32 = 72.0;

/// The page on kestrel's own core.
#[allow(clippy::too_many_lines)]
pub(super) fn network_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{
        button, button_ink, copy_row, detail_rows, field, field_focus, group, plain_row, row_of,
        segments, send, switch, waiting,
    };
    use crate::ui::control::Kind;
    use crate::ui::core::{icon, kind, label};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let n = &cx.net;
    let mut out = Vec::new();
    if !n.available {
        out.push(
            el().w_full()
                .padding(tok::NONE, tok::XXL)
                .center()
                .child(icon(Icon::WifiOff, tok::ICON_XL, s.ink_faint)),
        );
        return out;
    }
    let airplane = !n.wifi_enabled && !cx.bt.powered;
    let mut top = vec![row_of(
        s,
        "Airplane mode",
        None,
        switch(s, airplane, "airplane", chg(Change::Airplane)),
    )];
    if n.has_wifi {
        top.push(row_of(
            s,
            "Wi-Fi",
            None,
            switch(
                s,
                n.wifi_enabled,
                "wifi",
                chg(Change::Wifi(!n.wifi_enabled)),
            ),
        ));
    }
    out.extend(group(s, None, top));
    if n.has_wifi && n.wifi_enabled && !n.hotspot {
        let mut current = Vec::new();
        let mut rows = Vec::new();
        let pw = &st.password;
        let shown = crate::panels::control::in_order(&n.networks, &st.wifi_order, |w| &w.ssid);
        for net in shown.into_iter().take(14) {
            if !matches(&net.ssid) && !matches("wi-fi") {
                continue;
            }
            let busy = cx.in_progress(&net.ssid);
            let failed = cx.net_error(&net.ssid).map(str::to_string);
            let state: String = match busy {
                Some(true) => "Connecting…".into(),
                Some(false) => "Disconnecting…".into(),
                None if net.active => "Connected".into(),
                None if failed.is_some() => failed.clone().unwrap_or_default(),
                None if net.known => "Saved".into(),
                None => String::new(),
            };
            let mut words =
                col()
                    .grow()
                    .gap(tok::XXS)
                    .child(label(net.ssid.clone(), text::BODY, s.ink));
            if !state.is_empty() {
                let ink = if failed.is_some() && busy.is_none() && !net.active {
                    s.bad
                } else {
                    s.ink_dim
                };
                words = words.child(label(state.clone(), text::CAPTION, ink));
            }
            let mut body = row()
                .key(format!("net-{}", net.ssid))
                .w_full()
                .h(if state.is_empty() { 46.0 } else { 54.0 })
                .padding(tok::XL, tok::NONE)
                .gap(tok::L)
                .center_cross()
                .child(icon(
                    crate::panels::control::strength_icon(net.strength),
                    16.0,
                    if net.active { s.accent } else { s.ink_dim },
                ))
                .child(words);
            if net.active {
                body = body.child(button_ink(s, "Disconnect", s.ink, chg(Change::Disconnect)));
            } else if net.secure && !net.known {
                body = body.child(icon(Icon::Lock, tok::ICON_S, s.ink_faint));
            }
            let c = kind(body, s, Kind::Ghost);
            if net.active {
                current.push(Some(c));
            } else {
                rows.push(Some(c.on_press(send(Message::JoinNet(net.clone())))));
            }
            if net.active
                && let Some(d) = &n.details
            {
                current.extend(detail_rows(s, d));
                let band = match d.frequency {
                    f if f >= 5900 => "6 GHz",
                    f if f >= 4900 => "5 GHz",
                    f if f > 0 => "2.4 GHz",
                    _ => "",
                };
                if !band.is_empty() {
                    current.push(copy_row(s, "Band", band.to_string()));
                }
                if d.speed > 0 {
                    current.push(copy_row(s, "Speed", format!("{} Mb/s", d.speed)));
                }
                if !d.security.is_empty() {
                    current.push(copy_row(s, "Security", d.security.clone()));
                }
                if !d.mac.is_empty() {
                    current.push(copy_row(s, "Hardware address", d.mac.clone()));
                }
            }
            if let Some((ssid, _, typed)) = pw
                && *ssid == net.ssid
            {
                rows.push(row_of(
                    s,
                    "Password",
                    None,
                    field_focus(
                        s,
                        "Password",
                        typed,
                        Message::Password,
                        Some(Message::SubmitPassword),
                        true,
                    ),
                ));
            }
        }
        if n.networks.is_empty() {
            rows.push(Some(waiting(s, Icon::Search, "Looking for networks…")));
        }
        if st.hidden_open {
            let (name, pass) = &st.hidden;
            rows.push(row_of(
                s,
                "Network name",
                None,
                field_focus(s, "Name", name, Message::HiddenName, None, false),
            ));
            rows.push(row_of(
                s,
                "Password",
                None,
                field(
                    s,
                    "Password",
                    pass,
                    Message::HiddenPassword,
                    Some(Message::Batch(vec![
                        Message::JoinHidden,
                        Message::HiddenOpen(false),
                    ])),
                    true,
                ),
            ));
        } else {
            rows.push(row_of(
                s,
                "Other network…",
                None,
                button_ink(s, "Join", s.ink, Message::HiddenOpen(true)),
            ));
        }
        out.extend(group(s, Some("Wi-Fi"), current));
        out.extend(group(s, Some("Other networks"), rows));
        let saved_rows: Vec<Option<crate::ui::core::View>> = n
            .saved
            .iter()
            .filter(|k| matches(&k.ssid) || matches("saved"))
            .map(|k| {
                let asking = st.forget_net.as_deref() == Some(k.ssid.as_str());
                Some(
                    plain_row(
                        row()
                            .w_full()
                            .gap(tok::L)
                            .center_cross()
                            .child(el().grow().child(label(k.ssid.clone(), text::BODY, s.ink)))
                            .child(switch(
                                s,
                                k.auto,
                                &k.ssid,
                                Message::AutoJoinNet(k.ssid.clone(), !k.auto),
                            ))
                            .child(el().w(FORGET_W).center().child(button_ink(
                                s,
                                if asking { "Forget?" } else { "Forget" },
                                if asking { s.bad } else { s.ink },
                                Message::ForgetNet(k.ssid.clone()),
                            ))),
                        46.0,
                    )
                    .key(format!("saved-{}", k.ssid)),
                )
            })
            .collect();
        if !saved_rows.is_empty() {
            let mut saved = vec![Some(
                row()
                    .w_full()
                    .pad(tok::XL, tok::L, tok::XL, tok::XXS)
                    .center_cross()
                    .child(el().grow())
                    .child(label("Join automatically", text::CAPTION, s.ink_dim))
                    .child(el().w(FORGET_W + tok::L)),
            )];
            saved.extend(saved_rows);
            out.extend(group(s, Some("Saved networks"), saved));
        }
    }
    if let Some(w) = &n.wired {
        let status = if w.connected {
            match w.speed {
                0 => "Connected".to_string(),
                sp if sp >= 1000 && sp % 1000 == 0 => format!("Connected · {} Gb/s", sp / 1000),
                sp => format!("Connected · {sp} Mb/s"),
            }
        } else if w.plugged {
            "Cable in, not connected".to_string()
        } else {
            "Cable unplugged".to_string()
        };
        let mut rows = vec![copy_row(s, "Ethernet", status)];
        if let Some(d) = &w.details {
            rows.extend(detail_rows(s, d));
        }
        if !w.mac.is_empty() {
            rows.push(copy_row(s, "Hardware address", w.mac.clone()));
        }
        out.extend(group(s, Some("Ethernet"), rows));
    }
    if let Some((_, name)) = &st.ip_for {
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
        let mut rows = vec![
            copy_row(s, "Connection", name.clone()),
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
            let base = e.clone();
            rows.push(row_of(
                s,
                "Address",
                None,
                field(
                    s,
                    "192.168.1.50/24",
                    &e.address,
                    move |t| {
                        let mut x = base.clone();
                        x.address = t;
                        Message::IpEdit(x)
                    },
                    Some(Message::IpApply),
                    false,
                ),
            ));
            let base = e.clone();
            rows.push(row_of(
                s,
                "Router",
                None,
                field(
                    s,
                    "192.168.1.1",
                    &e.router,
                    move |t| {
                        let mut x = base.clone();
                        x.router = t;
                        Message::IpEdit(x)
                    },
                    Some(Message::IpApply),
                    false,
                ),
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
            let base = e.clone();
            rows.push(row_of(
                s,
                "Servers",
                None,
                field(
                    s,
                    "1.1.1.1, 9.9.9.9",
                    &e.dns,
                    move |t| {
                        let mut x = base.clone();
                        x.dns = t;
                        Message::IpEdit(x)
                    },
                    Some(Message::IpApply),
                    false,
                ),
            ));
        }
        if *e != IpEdit::from(&st.ip_saved) {
            rows.push(Some(
                row()
                    .w_full()
                    .padding(tok::XL, tok::M)
                    .gap(tok::M)
                    .end()
                    .center_cross()
                    .child(button_ink(
                        s,
                        "Revert",
                        s.ink,
                        Message::IpEdit(IpEdit::from(&st.ip_saved)),
                    ))
                    .child(button(s, "Apply", Kind::Primary, Message::IpApply)),
            ));
        }
        out.extend(group(s, Some("IP settings"), rows));
    }
    if n.has_wifi {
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
                rows.push(copy_row(s, "Name", h.name.clone()));
                rows.push(copy_row(s, "Password", h.password.clone()));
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
                    "8 characters or more",
                    &pass,
                    move |t| Message::HotspotEdit(name.clone(), t),
                    Some(Message::HotspotOn(true)),
                    false,
                ),
            ));
        } else {
            rows.push(row_of(
                s,
                "Hotspot",
                Some("Shares Ethernet over Wi-Fi: plug in a cable first"),
                el(),
            ));
        }
        out.extend(group(s, Some("Hotspot"), rows));
    }
    let mut vpn = Vec::new();
    if let Some(on) = cx.vpn.warp {
        vpn.push(row_of(
            s,
            "Cloudflare WARP",
            None,
            switch(s, on, "warp", chg(Change::Warp(!on))),
        ));
    }
    if let Some(on) = cx.vpn.tailscale {
        vpn.push(row_of(
            s,
            "Tailscale",
            None,
            switch(s, on, "tailscale", chg(Change::Tailscale(!on))),
        ));
    }
    out.extend(group(s, Some("VPN"), vpn));
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}
