//! The control centre's wifi page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

// --- On kestrel's own core ---------------------------------------------------------------------

fn to_app(m: Message) -> crate::app::Message {
    crate::app::Message::Panel(crate::panels::Message::Control(m))
}

/// `section` on the core: a small heading over a part of a list.
fn section_core(s: Scheme, t: &str) -> crate::ui::core::View {
    kestrel_ui::el()
        .w_full()
        .pad(tok::L, tok::L, tok::L, tok::XS)
        .child(crate::ui::core::label_w(
            t.to_string(),
            text::SMALL,
            s.ink_dim,
            theme::SEMIBOLD,
        ))
}

/// `info_button` on the core.
fn info_core(s: Scheme, m: Message) -> crate::ui::core::View {
    use crate::ui::core as k;
    k::kind(
        kestrel_ui::el()
            .padding(tok::S, tok::S)
            .radius(tok::FULL)
            .child(k::icon(Icon::Info, tok::ICON_M, s.ink_dim)),
        s,
        crate::ui::control::Kind::Ghost,
    )
    .on_press(k::send(to_app(m)))
}

/// `wifi_page` on the core.
pub(super) fn wifi_core(st: &State, cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el};
    let s = cx.scheme;
    let n = &cx.net;
    let header = k::subpage_header(
        s,
        "Wi-Fi",
        to_app(Message::Page(Page::Main)),
        k::switch(
            s,
            n.wifi_enabled,
            "wifi",
            send(to_app(Message::Wifi(!n.wifi_enabled))),
        ),
    );
    let mut list = col().w_full().gap(tok::XXS);
    if !n.wifi_enabled {
        list = list.child(
            el().w_full()
                .padding(tok::NONE, tok::XXL)
                .center()
                .child(k::icon(Icon::WifiOff, tok::ICON_XL, s.ink_faint)),
        );
    } else if n.networks.is_empty() {
        list = list.child(
            col()
                .w_full()
                .padding(tok::NONE, tok::XXL)
                .gap(tok::M)
                .center_cross()
                .child(k::icon(Icon::Search, tok::ICON_XL, s.ink_faint))
                .child(k::label("Looking for networks…", text::SMALL, s.ink_dim)),
        );
    }
    // Every network the page has shown, in its order (`State::wifi_seen`); one the last scan
    // missed keeps its row, never shown as in use.
    let seen: Vec<network::Network> = super::in_order(&st.wifi_seen, &st.wifi_order, |w| &w.ssid)
        .into_iter()
        .map(|w| {
            let mut w = w.clone();
            if !n.networks.iter().any(|f| f.ssid == w.ssid) {
                w.active = false;
            }
            w
        })
        .collect();
    for net in seen.iter().filter(|_| n.wifi_enabled).take(12) {
        let busy = cx.in_progress(&net.ssid);
        let sub = if let Some(want) = busy {
            Some(
                if want {
                    "Connecting…"
                } else {
                    "Disconnecting…"
                }
                .to_string(),
            )
        } else if net.active {
            Some("Connected".to_string())
        } else if let Some(e) = cx.net_error(&net.ssid) {
            Some(e.to_string())
        } else if net.known {
            Some("Saved".to_string())
        } else {
            None
        };
        let trailing = if net.active || net.known {
            info_core(s, Message::NetworkInfo(net.ssid.clone()))
        } else if net.secure {
            k::icon(Icon::Lock, tok::ICON_S, s.ink_faint)
        } else {
            el()
        };
        list = list.child(
            k::list_row(
                s,
                k::icon(
                    strength_icon(net.strength),
                    tok::ICON,
                    if busy.is_some() || net.active {
                        s.accent
                    } else {
                        s.ink
                    },
                ),
                net.ssid.clone(),
                sub,
                trailing,
                net.active,
                Some(to_app(Message::Join(net.clone()))),
            )
            .key(format!("net-{}", net.ssid)),
        );
        // Its password, asked for under it (the keyboard goes there at once).
        if let Some((ssid, _, value)) = &st.password
            && *ssid == net.ssid
        {
            list = list.child(
                el().key(format!("pw-{}", net.ssid))
                    .w_full()
                    .padding(tok::NONE, tok::XS)
                    .child(k::input(
                        s,
                        "Password",
                        value,
                        true,
                        |o, v| o.messages.push(to_app(Message::Password(v))),
                        Some(to_app(Message::SubmitPassword)),
                        true,
                    )),
            );
        }
    }
    if n.wifi_enabled {
        let away: Vec<&network::Saved> = n
            .saved
            .iter()
            .filter(|kn| !st.wifi_seen.iter().any(|w| w.ssid == kn.ssid))
            .collect();
        if !away.is_empty() {
            list = list.child(section_core(s, "Saved"));
            for kn in away {
                list = list.child(
                    k::list_row(
                        s,
                        k::icon(Icon::Wifi, tok::ICON, s.ink_faint),
                        kn.ssid.clone(),
                        None,
                        info_core(s, Message::NetworkInfo(kn.ssid.clone())),
                        false,
                        Some(to_app(Message::NetworkInfo(kn.ssid.clone()))),
                    )
                    .key(format!("saved-{}", kn.ssid)),
                );
            }
        }
        list = list.child(k::list_row(
            s,
            k::icon(Icon::Plus, tok::ICON, s.ink_dim),
            "Other network…",
            None,
            el(),
            false,
            Some(to_app(Message::Page(Page::Hidden))),
        ));
    }
    vec![("header".into(), header), ("list".into(), list)]
}

/// `network_page` on the core.
pub(super) fn network_core(st: &State, cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let n = &cx.net;
    let ssid = st.network.clone().unwrap_or_default();
    let header = k::subpage_header(s, ssid.clone(), to_app(Message::Page(Page::Wifi)), el());
    let detail = |what: &str, value: String| {
        k::kind(
            row()
                .w_full()
                .h(32.0)
                .padding(tok::L, tok::NONE)
                .center_cross()
                .radius(tok::R_ROW())
                .child(
                    el().grow()
                        .child(k::label(what.to_string(), text::SMALL, s.ink_dim)),
                )
                .child(k::label(value.clone(), text::SMALL, s.ink)),
            s,
            Kind::Ghost,
        )
        .on_press(send(to_app(Message::CopyIp(value))))
    };
    let mut body = col().w_full().gap(tok::XXS);
    let active = n.ssid.as_deref() == Some(ssid.as_str());
    if active && let Some(d) = &n.details {
        if let Some(ip) = &d.ipv4 {
            body = body.child(detail("IP address", ip.clone()));
        }
        if let Some(ip) = &d.ipv6 {
            body = body.child(detail("IPv6 address", ip.clone()));
        }
        if let Some(g) = &d.gateway {
            body = body.child(detail("Router", g.clone()));
        }
        if !d.dns.is_empty() {
            body = body.child(detail("DNS", d.dns.join(", ")));
        }
        if d.frequency > 0 {
            let band = if d.frequency >= 5900 {
                "6 GHz"
            } else if d.frequency >= 4900 {
                "5 GHz"
            } else {
                "2.4 GHz"
            };
            body = body.child(detail("Band", band.to_string()));
        }
        if d.speed > 0 {
            body = body.child(detail("Speed", format!("{} Mbit/s", d.speed)));
        }
        body = body.child(detail("Security", d.security.clone()));
        if !d.mac.is_empty() {
            body = body.child(detail("Hardware address", d.mac.clone()));
        }
    }
    let saved = n.saved.iter().find(|kn| kn.ssid == ssid);
    if let Some(kn) = saved {
        body = body.child(
            row()
                .w_full()
                .padding(tok::L, tok::L)
                .center_cross()
                .child(
                    el().grow()
                        .child(k::label("Join automatically", text::BODY, s.ink)),
                )
                .child(k::switch(
                    s,
                    kn.auto,
                    "auto",
                    send(to_app(Message::AutoJoin(!kn.auto))),
                )),
        );
    }
    let pill = |words: &str, m: Message| {
        k::pill(
            s,
            k::label_w(words.to_string(), text::SMALL, s.ink, theme::MEDIUM),
            Kind::Tonal,
        )
        .on_press(send(to_app(m)))
    };
    let mut buttons = row()
        .w_full()
        .padding(tok::XS, tok::M)
        .gap(tok::M)
        .child(el().grow());
    if active {
        buttons = buttons.child(pill("Disconnect", Message::Disconnect));
    }
    if saved.is_some() {
        buttons = buttons.child(if st.forget_net {
            k::kind(
                el().padding(tok::L, tok::S)
                    .radius(tok::FULL)
                    .child(k::label_w("Forget?", text::SMALL, s.base, theme::MEDIUM)),
                s,
                Kind::Danger,
            )
            .on_press(send(to_app(Message::ForgetNetwork)))
        } else {
            pill("Forget", Message::ForgetNetwork)
        });
    }
    vec![
        ("header".into(), header),
        ("details".into(), body),
        ("buttons".into(), buttons),
    ]
}

/// `hidden_page` on the core: the name (the keyboard starts there), the password, Join.
pub(super) fn hidden_core(st: &State, cx: &Cx<'_>) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{el, row};
    let s = cx.scheme;
    let (name, pw) = &st.hidden;
    let header = k::subpage_header(s, "Other network", to_app(Message::Page(Page::Wifi)), el());
    let can = !name.trim().is_empty();
    let join_words = k::label_w(
        "Join",
        text::SMALL,
        if can {
            s.on_accent
        } else {
            s.ink.scale_alpha(tok::DISABLED * s.opacity)
        },
        theme::SEMIBOLD,
    );
    let join = if can {
        k::pill(s, join_words, crate::ui::control::Kind::Primary)
            .on_press(send(to_app(Message::JoinHidden)))
    } else {
        k::pill(s, join_words, crate::ui::control::Kind::Still).fill(rgba(
            s.ink.scale_alpha(crate::ui::DISABLED_FILL * s.opacity),
        ))
    };
    vec![
        ("header".into(), header),
        (
            "name".into(),
            k::input(
                s,
                "Network name",
                name,
                false,
                |o, v| o.messages.push(to_app(Message::HiddenName(v))),
                Some(to_app(Message::JoinHidden)),
                true,
            ),
        ),
        (
            "password".into(),
            k::input(
                s,
                "Password",
                pw,
                true,
                |o, v| o.messages.push(to_app(Message::HiddenPassword(v))),
                Some(to_app(Message::JoinHidden)),
                false,
            ),
        ),
        (
            "join".into(),
            row()
                .w_full()
                .padding(tok::XS, tok::M)
                .child(el().grow())
                .child(join),
        ),
    ]
}
