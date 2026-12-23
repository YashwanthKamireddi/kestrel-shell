//! The Wi-Fi tile's page (DESIGN-SYSTEM §10 #5): the radio's switch, the networks in range (the
//! one list, `networks`, which Settings › Network embeds too: S11), the saved ones out of range,
//! and "Other network…"; a network's details (its addresses, Share, Disconnect, joining by
//! itself, and Forget apart from them, asked first: §12 #6); a hidden network typed in; the open
//! network as a QR code.

#![deny(clippy::disallowed_methods)]

use super::column::{field, field_look, line, square, words};
use super::*;
use crate::panels::Message as Msg;
use crate::theme::{Height, Ink, Mark, Role, Space, Surface};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, Lit, View, rgba, send};
use crate::ui::{Kit, Shape, Well, fmt};
use std::rc::Rc;

/// What a surface gives the one list of networks: the networks in its kept order (so a rescan
/// never moves a row under the pointer), the password being typed under one, and what its rows
/// send. Each surface keeps its own order and typing; the list, its rows and what they do are
/// one.
pub struct Networks<'a> {
    /// The networks to list, in order.
    pub shown: Vec<network::Network>,
    /// The network whose password is typed, and what is typed.
    pub password: Option<(&'a str, &'a str)>,
    /// A press on a network not joined.
    pub join: Rc<dyn Fn(network::Network) -> Msg>,
    /// The password typed, and Enter on it.
    pub typed: Rc<dyn Fn(String) -> Msg>,
    pub submit: Msg,
    /// A saved or joined network's details, where the surface has a page for them (the Desk);
    /// None where they are shown beside the list (Settings).
    pub details: Option<Rc<dyn Fn(String) -> Msg>>,
    /// "Other network…": joining one that does not announce its name.
    pub other: Msg,
}

/// The networks in range, each a row (its signal, its name over what it is doing: joining,
/// joined, why the last join failed, saved), its password asked under it, then "Other
/// network…". A press joins; the one joined is pressed for nothing.
pub fn networks(s: Scheme, cx: &Cx<'_>, n: Networks) -> Vec<View> {
    let mut rows = Vec::new();
    for net in &n.shown {
        rows.push(network_row(s, cx, net, &n));
        if let Some((ssid, typed)) = n.password
            && ssid == net.ssid
        {
            let change = n.typed.clone();
            let f = kestrel_ui::secret_field(
                typed,
                crate::theme::text::run("", Role::Body.size(), Role::Body.weight()),
                "Password",
                field_look(s),
                move |o: &mut k::Outbox, v| o.messages.push(change(v)),
            )
            .on_submit(send(n.submit.clone()))
            .focus_on_arrival();
            rows.push(
                line(Height::Row)
                    .key(format!("pw-{}", net.ssid))
                    .child(ui::row(Space::None).grow().child(ui::text(
                        s,
                        "Password",
                        Role::Body,
                        Ink::Primary,
                    )))
                    .child(field(s, FIELD_W, f)),
            );
        }
    }
    rows.push(
        k::hairline(
            s,
            line(Height::Row)
                .child(super::column::lead_glyph(s, Icon::Plus, Ink::Secondary))
                .child(ui::text(s, "Other network…", Role::Body, Ink::Primary)),
            Lit::Rest,
        )
        .key("other")
        .on_press(send(n.other.clone())),
    );
    rows
}

/// A password's field in a row: the room the longest typical one takes.
const FIELD_W: f32 = 200.0;

/// One network: its signal, its name over its state, the lock of a new secured one or its
/// details' button; pressed, it joins.
fn network_row(s: Scheme, cx: &Cx<'_>, net: &network::Network, n: &Networks) -> View {
    let failed = cx.net_error(&net.ssid);
    // `why`: the line says why the last join failed, in ink (an error's words are never a
    // state colour), never while a join is under way.
    let (note, why) = match cx.in_progress(&net.ssid) {
        Some(true) => (Some("Connecting…"), false),
        Some(false) => (Some("Disconnecting…"), false),
        None if net.active => (Some("Connected"), false),
        None if failed.is_some() => (failed, true),
        None if net.known => (Some("Saved"), false),
        None => (None, false),
    };
    let mut row = line(if note.is_some() {
        Height::Row2
    } else {
        Height::Row
    })
    .child(super::column::lead_glyph(
        s,
        strength_icon(net.strength),
        if net.active {
            Ink::Primary
        } else {
            Ink::Secondary
        },
    ));
    row = match note {
        Some(t) => row.child(words(
            s,
            net.ssid.clone(),
            t,
            if why { Ink::Primary } else { Ink::Secondary },
        )),
        None => row.child(ui::row(Space::None).grow().child(ui::text_cut(
            s,
            net.ssid.clone(),
            Role::Body,
            Ink::Primary,
        ))),
    };
    match &n.details {
        Some(d) if net.active || net.known => {
            row = row.child(info(s, d(net.ssid.clone())));
        }
        _ if net.secure && !net.known => {
            row = row.child(ui::icon(s, Icon::Lock, Role::Caption, Ink::Tertiary));
        }
        _ => {}
    }
    let row = k::hairline(s, row, Lit::Rest).key(format!("net-{}", net.ssid));
    if net.active {
        row
    } else {
        row.on_press(send((n.join)(net.clone())))
    }
}

/// A network's details' button: its info glyph.
fn info(s: Scheme, m: Msg) -> View {
    k::kind(
        square(Height::Control)
            .shaped(Shape::Sized(Height::Control))
            .child(ui::icon(s, Icon::Info, Role::Body, Ink::Secondary)),
        s,
        Kind::Ghost,
    )
    .key("info")
    .on_press(send(m))
}

/// The on/off switch (`ui::core::switch`, which draws the keyboard's edge itself).
pub fn switch(s: Scheme, on: bool, key: &str, m: Msg) -> View {
    k::switch(s, on, key, send(m))
}

/// The kit's empty and waiting states, as the Desk's pages name them.
pub use crate::ui::{empty, waiting};

/// The Desk's Wi-Fi page: its switch at its head, the networks in range in the page's kept
/// order (one a scan missed keeps its row, never shown as joined), the saved ones out of range.
pub(super) fn wifi_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let n = &cx.net;
    let head = switch(
        s,
        n.wifi_enabled,
        "wifi",
        wrap(Message::Wifi(!n.wifi_enabled)),
    );
    let mut body = ui::stack(Space::None).w_full();
    if !n.wifi_enabled {
        return (
            "Wi-Fi".into(),
            Some(head),
            body.child(empty(s, Icon::WifiOff)),
        );
    }
    // Looking until the scan asked for is done; then none in range is a plainly empty list.
    if n.networks.is_empty() {
        body = body.child(if st.scan_from == Some(n.last_scan) {
            waiting(s, Icon::Search, "Looking for networks…")
        } else {
            empty(s, Icon::Wifi)
        });
    }
    // The first twelve, and every saved or joined one past them (one past twelve showed
    // nowhere: the Saved list below is only of those out of range).
    let shown: Vec<network::Network> = in_order(&st.wifi_seen, &st.wifi_order, |w| &w.ssid)
        .into_iter()
        .enumerate()
        .filter(|(i, w)| *i < 12 || w.known || w.active)
        .map(|(_, w)| {
            let mut w = w.clone();
            if !n.networks.iter().any(|f| f.ssid == w.ssid) {
                w.active = false;
            }
            w
        })
        .collect();
    let password = st
        .password
        .as_ref()
        .map(|(ssid, _, typed)| (ssid.as_str(), typed.as_str()));
    body = body.children(networks(
        s,
        cx,
        Networks {
            shown,
            password,
            join: Rc::new(|net| wrap(Message::Join(net))),
            typed: Rc::new(|t| wrap(Message::Password(t))),
            submit: wrap(Message::SubmitPassword),
            details: Some(Rc::new(|ssid| wrap(Message::NetworkInfo(ssid)))),
            other: wrap(Message::Page(DeskPage::OtherNetwork)),
        },
    ));
    let away: Vec<&network::Saved> = n
        .saved
        .iter()
        .filter(|kn| !st.wifi_seen.iter().any(|w| w.ssid == kn.ssid))
        .collect();
    if !away.is_empty() {
        body = body.child(crate::ui::Column::DESK.heading(s, "Saved", None));
        for kn in away {
            body = body.child(
                k::hairline(
                    s,
                    line(Height::Row)
                        .child(super::column::lead_glyph(s, Icon::Wifi, Ink::Tertiary))
                        .child(ui::row(Space::None).grow().child(ui::text_cut(
                            s,
                            kn.ssid.clone(),
                            Role::Body,
                            Ink::Primary,
                        )))
                        .child(ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary)),
                    Lit::Rest,
                )
                .key(format!("saved-{}", kn.ssid))
                .on_press(send(wrap(Message::NetworkInfo(kn.ssid.clone())))),
            );
        }
    }
    (DeskPage::Wifi.name().into(), Some(head), body)
}

/// A detail that copies itself when pressed: its name, its value (machine text for an address).
fn copy_row(s: Scheme, name: &str, value: String, machine: bool) -> View {
    let shown = if machine {
        ui::machine(
            s,
            value.clone(),
            crate::theme::Machine::Body,
            Ink::Secondary,
        )
    } else {
        ui::text(s, value.clone(), Role::Body, Ink::Secondary)
    };
    k::hairline(
        s,
        line(Height::Row)
            .child(
                ui::row(Space::None)
                    .grow()
                    .child(ui::text(s, name, Role::Body, Ink::Primary)),
            )
            .child(shown),
        Lit::Rest,
    )
    .key(format!("copy-{name}"))
    .on_press(send(wrap(Message::CopyIp(value))))
}

/// A button, `Small` beside its row's words: the kit's (`ui::button_at`).
pub fn button(s: Scheme, words: &str, kind: Kind, m: Msg) -> View {
    ui::button_at(s, Height::Small, words, kind, None, Some(m))
}

/// A network's details: its addresses and link (each copied by a press), joining by itself,
/// Share and Disconnect; and, apart at the far end, Forget, asked first (DESIGN-SYSTEM §12 #6:
/// the destructive action away from the frequent ones).
pub(super) fn network_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let n = &cx.net;
    let ssid = st.network.clone().unwrap_or_default();
    let mut body = ui::stack(Space::None).w_full();
    let active = n.ssid.as_deref() == Some(ssid.as_str());
    if active && let Some(d) = &n.details {
        for (name, value) in [
            ("IP address", d.ipv4.clone()),
            ("IPv6 address", d.ipv6.clone()),
            ("Router", d.gateway.clone()),
            ("DNS", (!d.dns.is_empty()).then(|| d.dns.join(", "))),
        ] {
            if let Some(v) = value {
                body = body.child(copy_row(s, name, v, true));
            }
        }
        if let Some(b) = fmt::wifi_band(d.frequency) {
            body = body.child(copy_row(s, "Band", b.as_str().to_string(), false));
        }
        if d.speed > 0 {
            let speed = fmt::bit_rate(f64::from(d.speed) * 1e6);
            body = body.child(copy_row(s, "Speed", speed.as_str().to_string(), false));
        }
        if !d.security.is_empty() {
            body = body.child(copy_row(s, "Security", d.security.clone(), false));
        }
        if !d.mac.is_empty() {
            body = body.child(copy_row(s, "Hardware address", d.mac.clone(), true));
        }
    }
    let saved = n.saved.iter().find(|kn| kn.ssid == ssid);
    if let Some(kn) = saved {
        body = body.child(
            line(Height::Row)
                .child(ui::row(Space::None).grow().child(ui::text(
                    s,
                    "Join automatically",
                    Role::Body,
                    Ink::Primary,
                )))
                .child(switch(
                    s,
                    kn.auto,
                    "auto",
                    wrap(Message::AutoJoin(!kn.auto)),
                )),
        );
    }
    // Why it could not be shared (polkit said no, an account network), in ink.
    if let Some(e) = &st.share_error {
        body = body.child(
            line(Height::Row)
                .child(ui::mark(s, Icon::Ban, Well::Small, Mark::Bad))
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    e.clone(),
                    Role::Body,
                    Ink::Primary,
                ))),
        );
    }
    let mut acts = line(Height::Row).child(ui::row(Space::None).grow());
    if active && n.details.as_ref().is_some_and(|d| !d.connection.is_empty()) {
        acts = acts.child(button(s, "Share", Kind::Ghost, wrap(Message::Share)));
    }
    if active {
        acts = acts.child(button(
            s,
            "Disconnect",
            Kind::Ghost,
            wrap(Message::Disconnect),
        ));
    }
    body = body.child(acts.key("acts"));
    if saved.is_some() {
        body = body.child(k::rule(s)).child(
            line(Height::Row)
                .key("forget")
                .child(ui::row(Space::None).grow().child(ui::text(
                    s,
                    "Forget this network",
                    Role::Body,
                    Ink::Primary,
                )))
                .child(if st.forget_net {
                    button(
                        s,
                        &format!("Forget {ssid}?"),
                        Kind::Danger,
                        wrap(Message::ForgetNetwork),
                    )
                } else {
                    button(s, "Forget", Kind::Ghost, wrap(Message::ForgetNetwork))
                }),
        );
    }
    (ssid, None, body)
}

/// A hidden network: its name (the keyboard starts there), its password, Join.
pub(super) fn hidden_page(st: &State, cx: &Cx<'_>) -> (String, Option<View>, View) {
    let s = cx.scheme;
    let (name, pw) = &st.hidden;
    let run = || crate::theme::text::run("", Role::Body.size(), Role::Body.weight());
    let name_field = kestrel_ui::field(
        name,
        run(),
        "Network name",
        field_look(s),
        |o: &mut k::Outbox, v| o.messages.push(wrap(Message::HiddenName(v))),
    )
    .on_submit(send(wrap(Message::JoinHidden)))
    .focus_on_arrival();
    let pw_field = kestrel_ui::secret_field(
        pw,
        run(),
        "Password",
        field_look(s),
        |o: &mut k::Outbox, v| o.messages.push(wrap(Message::HiddenPassword(v))),
    )
    .on_submit(send(wrap(Message::JoinHidden)));
    let row_of = |words: &str, f: View| {
        line(Height::Row)
            .child(
                ui::row(Space::None)
                    .grow()
                    .child(ui::text(s, words, Role::Body, Ink::Primary)),
            )
            .child(field(s, FIELD_W, f))
    };
    // With no name yet, Join can't be pressed: drawn disabled, no states (`Kind::Still`).
    let join = if name.trim().is_empty() {
        k::kind(
            ui::row(Space::None)
                .tall(Height::Small)
                .inset(Space::Inset, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Small))
                .child(ui::text(s, "Join", Role::Body, Ink::Disabled)),
            s,
            Kind::Still,
        )
        .fill(rgba(s.ink.scale_alpha(crate::ui::DISABLED_FILL)))
    } else {
        button(s, "Join", Kind::Primary, wrap(Message::JoinHidden))
    };
    let mut body = ui::stack(Space::None)
        .w_full()
        .child(row_of("Network name", name_field).key("name"))
        .child(row_of("Password", pw_field).key("password"))
        .child(
            line(Height::Row)
                .key("join")
                .child(ui::row(Space::None).grow())
                .child(join),
        );
    // The join under way, or why it failed (in ink beside its bad mark, DESIGN-SYSTEM §3.4).
    let ssid = name.trim();
    if st.joining_hidden && cx.in_progress(ssid) == Some(true) {
        body = body.child(waiting(s, Icon::Wifi, "Connecting…").key("state"));
    } else if let Some(why) = cx.net_error(ssid).filter(|_| st.joining_hidden) {
        body = body.child(
            line(Height::Row)
                .key("state")
                .child(ui::mark(s, Icon::Ban, Well::Medium, Mark::Bad))
                .child(ui::row(Space::None).grow().child(ui::text_cut(
                    s,
                    why.to_string(),
                    Role::Body,
                    Ink::Primary,
                ))),
        );
    }
    (DeskPage::OtherNetwork.name().into(), None, body)
}

/// The share card's code at most this wide (px), in whole pixels a module.
const CODE_SIDE: usize = 200;
/// The light margin round a code that scanners need (the QR standard's quiet zone, modules).
const QUIET: usize = 4;

/// `code` as a picture shown at its own size, so every module is whole, sharp pixels: the
/// largest whole number of pixels a module that fits `CODE_SIDE`, dark modules `base` on `ink`
/// (scanners want dark on light), with its quiet zone. Made in memory, never saved.
pub fn code_picture(code: &crate::services::qr::Code, s: Scheme) -> Option<crate::ui::Picture> {
    let modules = code.width + 2 * QUIET;
    let px = (CODE_SIDE / modules).max(1);
    let side = modules * px;
    let byte = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    let (dark, light) = (s.base, s.ink);
    let dark = [byte(dark.r), byte(dark.g), byte(dark.b), 255];
    let light = [byte(light.r), byte(light.g), byte(light.b), 255];
    let mut rgba = Vec::with_capacity(side * side * 4);
    for y in 0..side {
        let my = (y / px).wrapping_sub(QUIET);
        for x in 0..side {
            let mx = (x / px).wrapping_sub(QUIET);
            rgba.extend_from_slice(if code.at(mx, my) { &dark } else { &light });
        }
    }
    crate::ui::picture_rgba(side as u32, side as u32, rgba)
}

/// The open network as a QR code (`State::share`), on a card at its own size. Back goes to
/// its details (and the code goes). No words under it (no hint text: DESIGN.md principle 9).
pub(super) fn share_page(st: &State, cx: &Cx<'_>) -> Option<(String, Option<View>, View)> {
    let s = cx.scheme;
    let (ssid, picture) = st.share.as_ref()?;
    let card = ui::row(Space::None)
        .w_full()
        .inset(Space::Inset, Space::Group)
        .center()
        .shaped(Shape::On(Surface::Sheet))
        .fill(rgba(s.ink.scale_alpha(tok::TONAL)))
        .child(kestrel_ui::image(picture.clone()).shaped(Shape::Sized(Height::Control)));
    Some((ssid.clone(), None, card.key("code")))
}
