//! The WARP and Tailscale tiles' pages, on the kit in the Desk's page frame (`desk::framed`):
//! the switch at the page's head, what the connection is doing as its first row, then its
//! headed parts (WARP's mode and details; Tailscale's addresses, settings, exit node and
//! devices), and Tailscale's Log out apart at the foot (the destructive action away from the
//! frequent ones, DESIGN-SYSTEM §12 #6).

#![deny(clippy::disallowed_methods)]

use super::column::{choice, lead_glyph, line, words};
use super::wifi::{button, switch};
use super::*;
use crate::panels::Message as Msg;
use crate::theme::{Height, Ink, Mark, Role, Space};
use crate::ui::Well;
use crate::ui::control::Kind;
use crate::ui::core::{self as k, Lit, View, send};

fn wrap(m: Message) -> Msg {
    crate::panels::Message::Desk(m)
}

/// What the connection is doing: its mark (the accent while it carries traffic), its state over
/// what that means.
fn summary(s: Scheme, i: Icon, on: bool, title: String, sub: String) -> View {
    line(Height::Row2)
        .key("summary")
        .child(ui::mark(s, i, Well::Medium, Mark::on(on)))
        .child(words(s, title, sub, Ink::Secondary))
}

/// A fact: its name, its value at the row's end.
fn fact(s: Scheme, name: &str, value: String) -> View {
    line(Height::Row)
        .child(
            ui::row(Space::None)
                .grow()
                .child(ui::text(s, name, Role::Body, Ink::Primary)),
        )
        .child(ui::text_cut(s, value, Role::Body, Ink::Secondary))
}

/// A setting that is a switch: its name, the switch at the end.
fn setting(s: Scheme, name: &str, on: bool, m: Message) -> View {
    line(Height::Row)
        .child(
            ui::row(Space::None)
                .grow()
                .child(ui::text(s, name, Role::Body, Ink::Primary)),
        )
        .child(switch(s, on, name, wrap(m)))
}

/// Cloudflare WARP's page: its switch at the head; what it is doing; its mode; its details.
pub(super) fn warp_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let on = cx.vpn.warp.unwrap_or(false);
    let head = switch(s, on, "warp", wrap(Message::Warp(!on)));
    let name = "Cloudflare WARP".to_string();
    let mut body = ui::stack(Space::None).w_full();
    let Some(w) = st.warp.clone().filter(|_| on) else {
        let state = if on { "Starting…" } else { "Off" };
        return (
            name,
            Some(head),
            body.child(summary(
                s,
                Icon::Cloud,
                false,
                state.into(),
                "Your connection is direct".into(),
            )),
        );
    };
    let connected = w.status.starts_with("Connected");
    let sub = if !w.reason.is_empty() && !connected {
        w.reason.clone()
    } else if connected {
        "Traffic goes through Cloudflare".to_string()
    } else {
        "Your connection is direct".to_string()
    };
    body = body.child(summary(s, Icon::Cloud, connected, w.status.clone(), sub));
    body = body.child(crate::ui::Column::DESK.heading(s, "Mode", None));
    for (m, name, note) in [
        (
            "warp+doh",
            "WARP and DNS",
            "Everything through Cloudflare, DNS encrypted",
        ),
        ("warp", "WARP", "Everything through Cloudflare"),
        (
            "tunnel_only",
            "Tunnel only",
            "Through Cloudflare, your own DNS",
        ),
        ("doh", "DNS only", "Only DNS, encrypted (1.1.1.1)"),
    ] {
        let active = w.mode == m;
        body = body.child(
            choice(
                s,
                if active { Icon::CircleDot } else { Icon::Globe },
                name.to_string(),
                Some(note.to_string()),
                active,
                Some(wrap(Message::WarpMode(m.to_string()))),
            )
            .key(format!("mode-{m}")),
        );
    }
    if !w.account.is_empty() || !w.stats.is_empty() {
        body = body.child(crate::ui::Column::DESK.heading(s, "Details", None));
        if !w.account.is_empty() {
            body = body.child(fact(s, "Account", w.account.clone()));
        }
        for (key, v) in &w.stats {
            body = body.child(fact(s, key, v.clone()).key(format!("stat-{key}")));
        }
    }
    (name, Some(head), body)
}

/// Tailscale's page: its switch at the head; this device (signing in when it must); its
/// addresses (a press copies one); its settings; the exit node; the devices (a press copies
/// one's address, Ping beside an online one); Log out at the foot.
pub(super) fn tailscale_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    use crate::services::vpn::TsCommand;
    let s = cx.scheme;
    let on = cx.vpn.tailscale.unwrap_or(false);
    let head = switch(s, on, "tailscale", wrap(Message::Tailscale(!on)));
    let name = "Tailscale".to_string();
    let mut body = ui::stack(Space::None).w_full();
    let Some(net) = st.tailnet.as_ref().filter(|_| on) else {
        let state = if on { "Starting…" } else { "Off" };
        let why = st
            .ts_unread
            .clone()
            .filter(|_| on)
            .unwrap_or_else(|| "Not on your tailnet".into());
        return (
            name,
            Some(head),
            body.child(summary(s, Icon::Network, false, state.into(), why)),
        );
    };
    let ts = Message::Tailscale2;
    if net.state == "NeedsLogin" {
        let why = st
            .ts_error
            .clone()
            .unwrap_or_else(|| "Opens the Tailscale sign-in page".into());
        body = body
            .child(summary(s, Icon::Lock, false, "Sign in needed".into(), why))
            .child(
                line(Height::Row)
                    .key("login")
                    .child(ui::row(Space::None).grow())
                    .child(button(s, "Sign in", Kind::Primary, wrap(Message::Login))),
            );
        return (name, Some(head), body);
    }
    // tailscaled's states in the words of Tailscale's own tray (`client/systray`).
    let running = net.state == "Running";
    let state = match net.state.as_str() {
        "Running" => "Connected",
        "Starting" => "Connecting",
        "Stopped" => "Disconnected",
        "NeedsMachineAuth" => "Waiting for an admin to approve this device",
        other => other,
    };
    let sub = if net.tailnet.is_empty() {
        state.to_string()
    } else {
        format!("{state} · {}", net.tailnet)
    };
    body = body.child(summary(s, Icon::Network, running, net.name.clone(), sub));
    // Disconnected with the service up (`tailscale down`, or Disconnect in another app): the
    // page's switch only starts and stops the service, so connecting again is here.
    if net.state == "Stopped" {
        body = body.child(
            line(Height::Row)
                .key("connect")
                .child(ui::row(Space::None).grow().child(ui::text(
                    s,
                    "Not connected to the tailnet",
                    Role::Body,
                    Ink::Primary,
                )))
                .child(button(
                    s,
                    "Connect",
                    Kind::Primary,
                    wrap(ts(TsCommand::Connect)),
                )),
        );
    }
    // Why the last change failed, in ink beside its bad mark (DESIGN-SYSTEM §3.4).
    if let Some(e) = &st.ts_error {
        body = body.child(
            line(Height::Row)
                .key("error")
                .child(ui::mark(s, Icon::Ban, Well::Medium, Mark::Bad))
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    e.clone(),
                    Role::Body,
                    Ink::Primary,
                ))),
        );
    }
    for (label, ip) in [("IPv4 address", &net.ip), ("IPv6 address", &net.ip6)] {
        if ip.is_empty() {
            continue;
        }
        body = body.child(
            k::hairline(
                s,
                line(Height::Row)
                    .child(ui::row(Space::None).grow().child(ui::text(
                        s,
                        label,
                        Role::Body,
                        Ink::Primary,
                    )))
                    .child(ui::machine_cut(
                        s,
                        ip.clone(),
                        crate::theme::Machine::Body,
                        Ink::Secondary,
                    )),
                Lit::Rest,
            )
            .key(format!("copy-{label}"))
            .on_press(send(wrap(Message::CopyIp(ip.clone())))),
        );
    }
    body = body
        .child(crate::ui::Column::DESK.heading(s, "Settings", None))
        .child(setting(
            s,
            "MagicDNS",
            net.magic_dns,
            ts(TsCommand::MagicDns(!net.magic_dns)),
        ))
        .child(setting(
            s,
            "Tailscale SSH",
            net.ssh,
            ts(TsCommand::Ssh(!net.ssh)),
        ))
        .child(setting(
            s,
            "Shields up",
            net.shields_up,
            ts(TsCommand::ShieldsUp(!net.shields_up)),
        ));
    let exits: Vec<&crate::services::vpn::Peer> =
        net.peers.iter().filter(|p| p.exit_option).collect();
    if !exits.is_empty() {
        let none = !exits.iter().any(|p| p.exit_node);
        body = body
            .child(crate::ui::Column::DESK.heading(s, "Exit node", None))
            .child(
                choice(
                    s,
                    Icon::Laptop,
                    "None".into(),
                    Some("Internet goes out from here".into()),
                    none,
                    Some(wrap(ts(TsCommand::ExitNode(None)))),
                )
                .key("exit-none"),
            );
        for p in exits {
            body = body.child(
                choice(
                    s,
                    Icon::Server,
                    p.name.clone(),
                    Some(if p.online { "Online" } else { "Offline" }.to_string()),
                    p.exit_node,
                    p.online
                        .then(|| wrap(ts(TsCommand::ExitNode(Some(p.ip.clone()))))),
                )
                .key(format!("exit-{}", p.ip)),
            );
        }
    }
    if !net.peers.is_empty() {
        body = body.child(crate::ui::Column::DESK.heading(s, "Devices", None));
    }
    for p in net.peers.iter().take(8) {
        let i = match p.os.as_str() {
            "iOS" | "android" => Icon::Smartphone,
            "linux" | "windows" | "macOS" => Icon::Laptop,
            _ => Icon::Server,
        };
        let seen = if p.online {
            "Online".to_string()
        } else if p.last_seen.is_empty() {
            "Offline".to_string()
        } else {
            format!("Last seen {}", p.last_seen)
        };
        let end = match st.pings.get(&p.ip) {
            Some(r) => Some(ui::text(s, r.clone(), Role::Caption, Ink::Secondary)),
            None if p.online => {
                Some(button(s, "Ping", Kind::Ghost, wrap(Message::Ping(p.ip.clone()))).key("ping"))
            }
            None => None,
        };
        body = body.child(
            k::hairline(
                s,
                line(Height::Row2)
                    .child(lead_glyph(
                        s,
                        i,
                        if p.online {
                            Ink::Primary
                        } else {
                            Ink::Tertiary
                        },
                    ))
                    .child(words(
                        s,
                        p.name.clone(),
                        format!("{seen} · {}", p.ip),
                        Ink::Secondary,
                    ))
                    .children(end),
                Lit::Rest,
            )
            .key(format!("dev-{}", p.ip))
            .on_press(send(wrap(Message::CopyIp(p.ip.clone())))),
        );
    }
    body = body.child(k::rule(s)).child(
        line(Height::Row)
            .key("logout")
            .child(ui::row(Space::None).grow().child(ui::text(
                s,
                "Log out of this tailnet",
                Role::Body,
                Ink::Primary,
            )))
            .child(button(
                s,
                "Log out",
                Kind::Ghost,
                wrap(ts(TsCommand::Logout)),
            )),
    );
    (name, Some(head), body)
}
