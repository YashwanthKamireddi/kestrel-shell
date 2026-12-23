//! The Desk's Quick section (DESIGN-SYSTEM §13, §2.4): the quick toggles (`[desk] tiles`, in
//! their order) as one table, two to a line so no name is cut, each a two-line tile: its mark
//! (the accent while its thing is on), its name over its state (the network joined, or the
//! cable; the device and its charge; until when Do not disturb holds), and, where it has a
//! page, the chevron that opens it (DESIGN-v2 §11 B3). No dead space (a report 2026-12-15): a
//! tile with a page switches on its mark and opens its page anywhere else (its words, its
//! space, its chevron: macOS's Control Center splits its modules the same way); a tile with
//! none switches anywhere on it. Ctrl+K or a right click opens its menu under its line. A choice of three is no switch, so the power
//! mode is not a tile: it is the Desk's Power line (DESIGN-SYSTEM §10 #6).

#![deny(clippy::disallowed_methods)]

use super::super::*;
use crate::theme::{Height, Ink, Mark, Role, Space, Surface};
use crate::ui::control::Kind;
use crate::ui::core::{self as k, View, rgba, send};
use crate::ui::{Kit, Shape, Well};

/// Every tile kestrel has, in its own order (DESIGN-SYSTEM §13): its id (`[desk] tiles`) and
/// its one name (Command's switch rows say the same, `name`). WARP, Tailscale and EasyEffects
/// show only where they are installed, Mirror screens only while a second screen is plugged in.
/// Mirror screens was "Present", which said nothing of what it does (a question 2026-12-18):
/// every screen shows the built-in one's picture, as Windows' Duplicate and macOS' Mirror
/// Displays, with Do not disturb on and Night light off until it ends. Its id stays "present"
/// (config, verbs).
pub const TILES: [(&str, &str); 12] = [
    ("wifi", "Wi-Fi"),
    ("bluetooth", "Bluetooth"),
    ("dnd", "Do not disturb"),
    ("night-light", "Night light"),
    ("caffeine", "Caffeine"),
    ("airplane", "Airplane mode"),
    ("mic", "Microphone"),
    ("warp", "WARP"),
    ("tailscale", "Tailscale"),
    ("game", "Game mode"),
    ("present", "Mirror screens"),
    ("effects", "EasyEffects"),
];

/// The tiles chosen, in their order: `[desk] tiles`, or every tile.
pub fn chosen(cx_tiles: Option<&[String]>) -> Vec<&'static str> {
    let Some(tiles) = cx_tiles else {
        return TILES.iter().map(|(id, _)| *id).collect();
    };
    tiles
        .iter()
        .filter_map(|t| TILES.iter().find(|(id, _)| id == t).map(|(id, _)| *id))
        .collect()
}

/// A tile's one name (`TILES`).
pub fn name(id: &str) -> &'static str {
    TILES.iter().find(|(i, _)| *i == id).map_or("", |(_, n)| *n)
}

/// A quick toggle: what it shows and what it does.
pub struct Spec {
    /// Its id (`TILES`).
    pub id: &'static str,
    pub icon: Icon,
    pub title: &'static str,
    /// What it is set to, on its second line: the network joined, the device connected and its
    /// charge, until when it holds; else on or off.
    pub state: String,
    pub on: bool,
    pub press: Message,
    pub details: Option<DeskPage>,
    /// More it can do from its menu (Ctrl+K), after switching it and its page.
    pub more: Vec<super::Act>,
}

fn on_off(on: bool) -> String {
    if on { "On" } else { "Off" }.to_string()
}

/// Until when a toggle with a time holds (Do not disturb, Caffeine), as the user's clock reads it;
/// "On" while it holds until turned off.
fn until(on: bool, at: Option<u64>, format: crate::ui::fmt::ClockFormat) -> String {
    match at {
        Some(t) if on => until_words(t, format),
        _ => on_off(on),
    }
}

/// The Wi-Fi tile's state: the cable when one is in use (a cable is the Wi-Fi tile's second
/// line, DESIGN-SYSTEM §10 #5), the network joined or being joined, else not connected or off.
fn wifi_state(n: &network::State) -> String {
    if n.link == network::Link::Wired {
        return "Ethernet".into();
    }
    if !n.wifi_enabled {
        return "Off".into();
    }
    match &n.ssid {
        Some(_) if n.connecting => "Connecting…".into(),
        Some(ssid) => ssid.clone(),
        None => "Not connected".into(),
    }
}

/// The Bluetooth tile's state: the device connected and its charge (one format, the Bluetooth
/// page's), how many when several are, else on or off.
fn bluetooth_state(cx: &Cx<'_>) -> String {
    let b = &cx.bt;
    if !b.powered {
        return "Off".into();
    }
    let connected: Vec<&crate::services::bluetooth::Device> = b.connected().collect();
    match connected.as_slice() {
        [] => "On".into(),
        // The device by name when its name and charge fit the tile's line; else "Connected"
        // and the charge, the name on its page (cut, "Ada's AirPods…" lost the charge, the
        // one fact the line is for: a report 2026-12-15).
        [d] => {
            let charge = super::super::charge(cx, d);
            let named = match &charge {
                Some(c) => format!("{} · {}", d.name, c.as_str()),
                None => d.name.clone(),
            };
            if ui::fit(&named, Role::Caption.size(), state_w()) == named {
                return named;
            }
            match charge {
                Some(c) => format!("Connected · {}", c.as_str()),
                None => "Connected".into(),
            }
        }
        many => format!("{} connected", many.len()),
    }
}

/// The room of a tile's state line: the cell less its sides, its mark, the chevron and the
/// gaps between them (`cell`).
fn state_w() -> f32 {
    CELL_W
        - 2.0 * Space::Inset.px()
        - Height::Control.px()
        - Role::Body.icon()
        - 2.0 * Space::Inset.px()
}

/// The chosen tiles (`[desk] tiles`), in their order. The view draws these and the keyboard
/// acts on them, so the two always agree.
pub fn tiles(cx: &Cx<'_>) -> Vec<Spec> {
    let mut v = every(cx);
    let order = chosen(cx.config.desk.tiles.as_deref());
    v.retain(|t| order.contains(&t.id));
    v.sort_by_key(|t| order.iter().position(|id| *id == t.id));
    v
}

/// Tile `id`'s state line as the tile says it ("Home", "Until 2:30 PM", "AirPods · 80%",
/// "Off"), chosen in `[desk] tiles` or not: Command's switch rows say it in the same words
/// (DESIGN-SYSTEM §9 rule 9: one format per thing). None for a tile not there now (Present
/// with one screen).
pub fn state(cx: &Cx<'_>, id: &str) -> Option<String> {
    every(cx).into_iter().find(|t| t.id == id).map(|t| t.state)
}

/// A tile's glyph now, chosen in `[desk] tiles` or not (Command's switch rows draw it).
pub fn icon(cx: &Cx<'_>, id: &str) -> Option<Icon> {
    every(cx).into_iter().find(|t| t.id == id).map(|t| t.icon)
}

/// Every tile there is now, in kestrel's own order (`TILES`).
fn every(cx: &Cx<'_>) -> Vec<Spec> {
    let n = &cx.net;
    let b = &cx.bt;
    let format = cx.config.clock.format;
    let spec = |id: &'static str, icon: Icon, state: String, on: bool, press: Message| Spec {
        id,
        icon,
        title: name(id),
        state,
        on,
        press,
        details: None,
        more: Vec::new(),
    };
    let joined = n.ssid.clone().filter(|_| !n.connecting && n.wifi_enabled);
    let mut wifi = spec(
        "wifi",
        // The radio off says so even on a cable; else the bar's and the lock's glyph
        // (`wifi_icon`): joined to nothing it drew full bars (CONSISTENCY-2026-12-16 A6).
        if n.wifi_enabled {
            super::super::wifi_icon(n)
        } else {
            Icon::WifiOff
        },
        wifi_state(n),
        n.wifi_enabled,
        // Always Wi-Fi, even on a cable: the cable is only said (CRITIQUE A13).
        Message::Wifi(!n.wifi_enabled),
    );
    wifi.details = n.has_wifi.then_some(DeskPage::Wifi);
    if let Some(ssid) = joined {
        wifi.more = vec![
            super::Act::new(Icon::Info, "Details", wrap(Message::NetworkInfo(ssid))),
            super::Act::new(Icon::WifiOff, "Disconnect", wrap(Message::Disconnect)),
        ];
    }
    let mut bt = spec(
        "bluetooth",
        // A device connected: the bar's glyph for it.
        match (b.powered, b.connected().next().is_some()) {
            (false, _) => Icon::BluetoothOff,
            (true, true) => Icon::BluetoothConnected,
            (true, false) => Icon::Bluetooth,
        },
        bluetooth_state(cx),
        b.powered,
        Message::Bluetooth(!b.powered),
    );
    bt.details = b.available.then_some(DeskPage::Bluetooth);
    let dnd_until = crate::state::get(|st| st.toggles.dnd_until);
    let mut dnd = spec(
        "dnd",
        if cx.dnd { Icon::BellOff } else { Icon::Bell },
        until(cx.dnd, dnd_until, format),
        cx.dnd,
        Message::Dnd,
    );
    dnd.details = Some(DeskPage::DoNotDisturb);
    let mut night = spec(
        "night-light",
        Icon::Sunset,
        on_off(cx.night_light),
        cx.night_light,
        Message::NightLight,
    );
    night.details = Some(DeskPage::NightLight);
    let caffeine_until = crate::state::get(|st| st.toggles.caffeine_until);
    let mut caffeine = spec(
        "caffeine",
        Icon::Coffee,
        until(cx.caffeine, caffeine_until, format),
        cx.caffeine,
        Message::Caffeine,
    );
    caffeine.details = Some(DeskPage::Caffeine);
    let airplane = cx.airplane();
    let mut v = vec![
        wifi,
        bt,
        dnd,
        night,
        caffeine,
        spec(
            "airplane",
            Icon::Plane,
            on_off(airplane),
            airplane,
            Message::Airplane,
        ),
    ];
    // The microphone (the default one), on while it hears: one press mutes it for every app,
    // as end-4's "Audio input", caelestia's and noctalia's tiles and ChromeOS's mic button.
    // Its second line says "Muted", not "Off": the device is there, only silenced.
    if let Some(m) = cx.audio.source() {
        let mut t = spec(
            "mic",
            if m.muted { Icon::MicOff } else { Icon::Mic },
            if m.muted { "Muted" } else { "On" }.to_string(),
            !m.muted,
            Message::SourceMute,
        );
        t.details = Some(DeskPage::Sound);
        v.push(t);
    }
    if let Some(on) = cx.vpn.warp {
        let mut t = spec("warp", Icon::Cloud, on_off(on), on, Message::Warp(!on));
        t.details = Some(DeskPage::Warp);
        v.push(t);
    }
    if let Some(on) = cx.vpn.tailscale {
        let mut t = spec(
            "tailscale",
            Icon::Network,
            on_off(on),
            on,
            Message::Tailscale(!on),
        );
        t.details = Some(DeskPage::Tailscale);
        v.push(t);
    }
    v.push(spec(
        "game",
        Icon::Gamepad2,
        on_off(cx.game_mode),
        cx.game_mode,
        Message::GameMode,
    ));
    // Mirror screens (Present, P17): on while the screens show one picture.
    if cx.hypr.connected >= 2 {
        let on = cx.hypr.mirrored;
        v.push(spec(
            "present",
            Icon::ScreenShare,
            on_off(on),
            on,
            Message::Present,
        ));
    }
    // EasyEffects (the microphone's noise removal), where it is installed: started and quit
    // here, as it is never started at login (a choice).
    if cx.effects_installed {
        let (on, state) = match cx.effects {
            None if crate::services::easyeffects::starting() => (true, "Starting…".to_string()),
            None => (false, on_off(false)),
            Some(e) => (!e.bypassed, on_off(!e.bypassed)),
        };
        let mut t = spec("effects", Icon::AudioLines, state, on, Message::Effects);
        t.details = Some(DeskPage::EasyEffects);
        v.push(t);
    }
    v
}

/// Cells to a line of the table: two, so every name fits at `body` (DESIGN-SYSTEM §2.4).
const COLUMNS: usize = 2;
/// A cell: half the table, less the rule between the two.
const CELL_W: f32 = ((super::INNER - tok::HAIR) / COLUMNS as f32) as i32 as f32;

/// The table: lines of `COLUMNS` tiles parted by rules, inside one box with a rule's edge,
/// concentric with the sheet. None with no tile chosen (the section hides).
pub fn table(model: &Model<'_>) -> Option<View> {
    let cx = &model.cx;
    let s = cx.scheme;
    let specs = tiles(cx);
    if specs.is_empty() {
        return None;
    }
    let edge = rgba(s.ink.scale_alpha(tok::RULE));
    let lines: Vec<Vec<Spec>> = specs
        .into_iter()
        .fold(Vec::new(), |mut v: Vec<Vec<Spec>>, t| {
            match v.last_mut().filter(|l| l.len() < COLUMNS) {
                Some(l) => l.push(t),
                None => v.push(vec![t]),
            }
            v
        });
    let open = model.desk.menu();
    let mut table = ui::stack(Space::None)
        .w_full()
        .shaped(Shape::On(Surface::Sheet))
        .border(tok::HAIR, edge)
        .clip();
    for (n, line) in lines.into_iter().enumerate() {
        if n > 0 {
            table = table.child(k::rule(s));
        }
        let mut r = ui::row(Space::None).w_full();
        let count = line.len();
        let mut menu = None;
        for (i, t) in line.into_iter().enumerate() {
            if i > 0 {
                r = r.child(k::rule_down(s));
            }
            r = r.child(cell(s, &t));
            if open == Some(format!("tile-{}", t.id).as_str()) {
                menu = Some(acts(t));
            }
        }
        // A short last line keeps the columns' rule, its empty cell blank.
        for _ in count..COLUMNS {
            r = r.child(k::rule_down(s)).child(blank());
        }
        table = table.child(r);
        // A tile's open menu, under its line across the table (the cells keep their places).
        if let Some(a) = menu {
            let close = wrap(Message::Menu(None));
            table = table.child(k::rule(s)).child(
                ui::stack(Space::None)
                    .w_full()
                    .inset(Space::Tight, Space::Tight)
                    .key("tile-menu")
                    .children(a.into_iter().enumerate().map(|(n, a)| {
                        let then = [a.press.clone(), close.clone()];
                        crate::ui::core::act_row(s, a.icon, &a.words, a.keys, false, k::Lit::Rest)
                            .key(format!("act-{n}"))
                            .on_press(move |o: &mut k::Outbox| {
                                o.messages.extend(then.iter().cloned());
                            })
                    })),
            );
        }
    }
    Some(table)
}

/// An empty cell, a tile's size.
#[expect(
    clippy::disallowed_methods,
    reason = "a cell is half the table (CELL_W), so the two columns line up"
)]
fn blank() -> View {
    ui::row(Space::None).w(CELL_W).tall(Height::Row2)
}

/// One tile: its mark on its well (the accent while on), its name (never cut: the table is
/// sized for it) over its state, and, where it has a page, the chevron that opens it. With a
/// page, a press on the mark switches it and a press anywhere else on the tile (Enter from the
/// keyboard) opens the page; with none, a press anywhere switches it.
#[expect(
    clippy::disallowed_methods,
    reason = "a cell is half the table (CELL_W), so the two columns line up"
)]
fn cell(s: Scheme, t: &Spec) -> View {
    // Every tile's mark is one switch's look, with a page or without (DESIGN-SYSTEM §6, the
    // approved desk.png): on, the accent's fill (`Primary`) under its on-accent glyph; off, the
    // tonal well of the Desk's other pressable marks (`sections::level_mark`) under a secondary
    // glyph; one well size. Before, a tile with a page drew its mark as `Ghost`, which cleared
    // the well: on showed its on-accent glyph alone (dark on the glass and on black), off a bare
    // glyph, while the tiles with no page (Airplane mode, Present) kept the quiet well, so off
    // read as more on than on (reports 2026-12-15).
    let switch = if t.on { Kind::Primary } else { Kind::Tonal };
    let mark = k::kind(
        ui::mark(s, t.icon, Well::Medium, Mark::on(t.on)).shaped(Shape::Sized(Height::Control)),
        s,
        switch,
    );
    // With a page, the mark is the switch (its own target) and the tile the page's door.
    let (mark, press) = match t.details {
        Some(d) => (
            mark.key("switch").on_press(send(wrap(t.press.clone()))),
            Message::Page(d),
        ),
        None => (mark, t.press.clone()),
    };
    let chevron = t
        .details
        .is_some()
        .then(|| ui::icon(s, Icon::ChevronRight, Role::Body, Ink::Tertiary).key("page"));
    let key = format!("tile-{}", t.id);
    k::kind(
        ui::row(Space::Inset)
            .w(CELL_W)
            .tall(Height::Row2)
            .inset(Space::Inset, Space::None)
            .center_cross(),
        s,
        Kind::Ghost,
    )
    .key(key.clone())
    .child(mark)
    .child(
        ui::stack(Space::None)
            .grow()
            .child(ui::text(s, t.title, Role::Body, Ink::Primary))
            .child(ui::text_cut(
                s,
                t.state.clone(),
                Role::Caption,
                Ink::Secondary,
            )),
    )
    .children(chevron)
    .on_press(send(wrap(press)))
    // Its menu (Ctrl+K, a right click), drawn under its line by `table`, the cells in place.
    .on_right_press(send(wrap(Message::Menu(Some(key)))))
}

/// A switch's words in every menu (a tile's, the bar's): "Turn off Wi-Fi", "Turn on Do not
/// disturb". A tile's said "Turn Wi-Fi off" beside the bar's "Turn off Wi-Fi"
/// (CONSISTENCY-2026-12-16 A5).
pub fn switch_words(name: &str, on: bool) -> String {
    format!("Turn {} {name}", if on { "off" } else { "on" })
}

/// A tile's actions: what Enter does on it first (its page where it has one, else switching
/// it), then the other, then what more it does.
pub fn acts(t: Spec) -> Vec<super::Act> {
    let switch = super::Act::new(t.icon, switch_words(t.title, t.on), wrap(t.press));
    let mut v = match t.details {
        Some(d) => vec![super::Act::page(d).keys(&["\u{21b5}"]), switch],
        None => vec![switch.keys(&["\u{21b5}"])],
    };
    v.extend(t.more);
    v
}
