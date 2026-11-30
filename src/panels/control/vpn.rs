//! The control centre's vpn page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

// --- On kestrel's own core ---------------------------------------------------------------------

fn to_app(m: Message) -> crate::app::Message {
    crate::app::Message::Panel(crate::panels::Message::Control(m))
}

fn heading_core(s: Scheme, title: &str) -> crate::ui::core::View {
    kestrel_ui::el()
        .w_full()
        .padding(tok::S, tok::S)
        .child(crate::ui::core::label_w(
            title.to_string(),
            text::SMALL,
            s.ink_dim,
            theme::SEMIBOLD,
        ))
}

fn fact_core(
    s: Scheme,
    name: impl Into<String>,
    value: impl Into<String>,
) -> crate::ui::core::View {
    use crate::ui::core as k;
    kestrel_ui::row()
        .w_full()
        .padding(tok::S, tok::XS)
        .child(
            kestrel_ui::el()
                .grow()
                .child(k::label(name, text::SMALL, s.ink_dim)),
        )
        .child(k::label(value, text::SMALL, s.ink))
}

fn setting_core(s: Scheme, name: &str, on: bool, m: Message) -> crate::ui::core::View {
    use crate::ui::core::{self as k, send};
    kestrel_ui::row()
        .w_full()
        .padding(tok::S, tok::S)
        .center_cross()
        .child(
            kestrel_ui::el()
                .grow()
                .child(k::label(name.to_string(), text::BODY, s.ink)),
        )
        .child(k::switch(s, on, name, send(to_app(m))))
}

fn summary_core(s: Scheme, i: Icon, on: bool, title: String, sub: String) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::{col, el, row};
    row()
        .w_full()
        .padding(tok::XS, tok::XS)
        .gap(tok::L)
        .center_cross()
        .child(
            el().size(44.0, 44.0)
                .center()
                .radius(tok::FULL)
                .fill(rgba(if on {
                    s.accent
                } else {
                    s.ink.scale_alpha(tok::FILL * s.opacity)
                }))
                .child(k::icon(
                    i,
                    tok::ICON_XL,
                    if on { s.on_accent } else { s.ink_dim },
                )),
        )
        .child(
            col()
                .gap(tok::XXS)
                .child(k::label_w(title, text::BODY, s.ink, theme::SEMIBOLD))
                .child(k::label(sub, text::CAPTION, s.ink_dim)),
        )
}

/// A checked row of a choice list.
fn choice_core(
    s: Scheme,
    i: Icon,
    name: String,
    note: Option<String>,
    on: bool,
    m: Option<Message>,
) -> crate::ui::core::View {
    use crate::ui::core as k;
    k::list_row(
        s,
        k::icon(i, tok::ICON, if on { s.accent } else { s.ink_dim }),
        name,
        note,
        if on {
            k::icon(Icon::Check, tok::ICON, s.accent)
        } else {
            kestrel_ui::el()
        },
        on,
        m.map(to_app),
    )
}

/// `warp_page` on the core.
pub(super) fn warp_core(st: &State, cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    use kestrel_ui::col;
    let s = cx.scheme;
    let on = cx.vpn.warp.unwrap_or(false);
    let header = k::subpage_header(
        s,
        "Cloudflare WARP",
        to_app(Message::Page(Page::Main)),
        k::switch(s, on, "warp", send(to_app(Message::Warp(!on)))),
    );
    let mut parts = vec![("header".to_string(), header)];
    let Some(w) = st.warp.clone().filter(|_| on) else {
        parts.push((
            "summary".into(),
            summary_core(
                s,
                Icon::Cloud,
                false,
                if on {
                    "Starting…".into()
                } else {
                    "Off".into()
                },
                "Your connection is direct".into(),
            ),
        ));
        return parts;
    };
    let connected = w.status.starts_with("Connected");
    let mut sub = if connected {
        "Traffic goes through Cloudflare".to_string()
    } else {
        "Your connection is direct".to_string()
    };
    if !w.reason.is_empty() && !connected {
        sub = w.reason.clone();
    }
    parts.push((
        "summary".into(),
        summary_core(s, Icon::Cloud, connected, w.status.clone(), sub),
    ));
    let modes = col().w_full().gap(tok::XXS).children(
        [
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
        ]
        .map(|(m, name, note)| {
            let active = w.mode == m;
            choice_core(
                s,
                if active { Icon::CircleDot } else { Icon::Globe },
                name.to_string(),
                Some(note.to_string()),
                active,
                Some(Message::WarpMode(m.to_string())),
            )
        }),
    );
    parts.push((
        "modes".into(),
        col().w_full().child(heading_core(s, "Mode")).child(modes),
    ));
    if !w.account.is_empty() || !w.stats.is_empty() {
        let mut facts = col().w_full().child(heading_core(s, "Details"));
        if !w.account.is_empty() {
            facts = facts.child(fact_core(s, "Account", w.account.clone()));
        }
        for (key, v) in w.stats.iter().take(5) {
            facts = facts.child(fact_core(s, key.clone(), ui::fit(v, text::SMALL, 200.0)));
        }
        parts.push(("details".into(), facts));
    }
    parts
}

/// `tailscale_page` on the core.
pub(super) fn tailscale_core(st: &State, cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let on = cx.vpn.tailscale.unwrap_or(false);
    let header = k::subpage_header(
        s,
        "Tailscale",
        to_app(Message::Page(Page::Main)),
        k::switch(s, on, "tailscale", send(to_app(Message::Tailscale(!on)))),
    );
    let mut parts = vec![("header".to_string(), header)];
    let Some(net) = st.tailnet.as_ref().filter(|_| on) else {
        parts.push((
            "summary".into(),
            summary_core(
                s,
                Icon::Network,
                false,
                if on {
                    "Starting…".into()
                } else {
                    "Off".into()
                },
                "Not on your tailnet".into(),
            ),
        ));
        return parts;
    };
    let ts = |args: &[&str]| Message::Tailscale2(args.iter().map(|a| a.to_string()).collect());
    let running = net.state == "Running";
    if net.state == "NeedsLogin" {
        parts.push((
            "summary".into(),
            summary_core(
                s,
                Icon::Lock,
                false,
                "Sign in needed".into(),
                "Opens the Tailscale sign-in page".into(),
            ),
        ));
        parts.push((
            "login".into(),
            row().child(
                k::pill(
                    s,
                    k::label_w("Sign in", text::SMALL, s.on_accent, theme::SEMIBOLD),
                    Kind::Primary,
                )
                .on_press(send(to_app(Message::Login))),
            ),
        ));
        return parts;
    }
    let sub = if net.tailnet.is_empty() {
        net.state.clone()
    } else {
        format!(
            "{} · {}",
            if running {
                "Connected"
            } else {
                net.state.as_str()
            },
            net.tailnet
        )
    };
    let mut me = col().w_full().child(summary_core(
        s,
        Icon::Network,
        running,
        net.name.clone(),
        sub,
    ));
    if let Some(e) = &st.ts_error {
        me = me.child(el().padding(tok::S, tok::XXS).child(k::label(
            e.clone(),
            text::CAPTION,
            s.warn,
        )));
    }
    if !net.ip.is_empty() {
        me = me.child(
            k::kind(
                row()
                    .w_full()
                    .padding(tok::S, tok::XS)
                    .radius(tok::R_CONTROL())
                    .child(el().grow().child(k::label("IPv4", text::SMALL, s.ink_dim)))
                    .child(k::label(net.ip.clone(), text::SMALL, s.ink)),
                s,
                Kind::Ghost,
            )
            .on_press(send(to_app(Message::CopyIp(net.ip.clone())))),
        );
    }
    if !net.ip6.is_empty() {
        me = me.child(fact_core(s, "IPv6", ui::fit(&net.ip6, text::SMALL, 220.0)));
    }
    parts.push(("me".into(), me));
    parts.push((
        "settings".into(),
        col()
            .w_full()
            .child(heading_core(s, "Settings"))
            .child(setting_core(
                s,
                "MagicDNS",
                net.magic_dns,
                ts(&["set", &format!("--accept-dns={}", !net.magic_dns)]),
            ))
            .child(setting_core(
                s,
                "Tailscale SSH",
                net.ssh,
                ts(&["set", &format!("--ssh={}", !net.ssh)]),
            ))
            .child(setting_core(
                s,
                "Shields up",
                net.shields_up,
                ts(&["set", &format!("--shields-up={}", !net.shields_up)]),
            )),
    ));
    let exits: Vec<&crate::services::vpn::Peer> =
        net.peers.iter().filter(|p| p.exit_option).collect();
    if !exits.is_empty() {
        let none = !exits.iter().any(|p| p.exit_node);
        let mut list = col()
            .w_full()
            .gap(tok::XXS)
            .child(heading_core(s, "Exit node"))
            .child(choice_core(
                s,
                Icon::Laptop,
                "None".into(),
                Some("Internet goes out from here".into()),
                none,
                Some(ts(&["set", "--exit-node="])),
            ));
        for p in exits {
            list = list.child(
                choice_core(
                    s,
                    Icon::Server,
                    p.name.clone(),
                    Some(if p.online { "Online" } else { "Offline" }.to_string()),
                    p.exit_node,
                    p.online
                        .then(|| ts(&["set", &format!("--exit-node={}", p.ip)])),
                )
                .key(format!("exit-{}", p.ip)),
            );
        }
        parts.push(("exits".into(), list));
    }
    let mut devices = col()
        .w_full()
        .gap(tok::XXS)
        .child(heading_core(s, "Devices"));
    for p in net.peers.iter().take(8) {
        let i = match p.os.as_str() {
            "iOS" | "android" => Icon::Smartphone,
            "linux" | "windows" | "macOS" => Icon::Laptop,
            _ => Icon::Server,
        };
        let mut sub = if p.online {
            "Online".to_string()
        } else if p.last_seen.is_empty() {
            "Offline".to_string()
        } else {
            format!("Last seen {}", p.last_seen)
        };
        sub.push_str(&format!(" · {}", p.ip));
        let trailing = match st.pings.get(&p.ip) {
            Some(r) => k::label(r.clone(), text::CAPTION, s.ink_dim),
            None if p.online => k::pill(s, k::label("Ping", text::CAPTION, s.ink_dim), Kind::Tonal)
                .on_press(send(to_app(Message::Ping(p.ip.clone())))),
            None => el(),
        };
        devices = devices.child(
            k::list_row(
                s,
                k::icon(i, tok::ICON, if p.online { s.ink } else { s.ink_faint }),
                p.name.clone(),
                Some(sub),
                trailing,
                false,
                Some(to_app(Message::CopyIp(p.ip.clone()))),
            )
            .key(format!("dev-{}", p.ip)),
        );
    }
    parts.push(("devices".into(), devices));
    parts.push((
        "logout".into(),
        row()
            .w_full()
            .padding(tok::NONE, tok::XS)
            .child(el().grow())
            .child(
                k::pill(s, k::label("Log out", text::SMALL, s.ink_dim), Kind::Ghost)
                    .on_press(send(to_app(ts(&["logout"])))),
            ),
    ));
    parts
}
