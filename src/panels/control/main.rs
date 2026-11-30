//! The control centre's main page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// The button at a level row's start (mute), and the room its on-fill copy keeps for it.
const ICON_BOX: f32 = 32.0;

/// What sits at a level's end: nothing, or the button opening its page, inside the track at
/// its right end (as macOS's Control Centre puts the output button inside the sound slider), so
/// every level is the full width and lines up with the tiles above it. Beside the track, the
/// button left a gap at the brightness level's end and stuck out past the tiles (a
/// screenshot 2026-11-28).
pub(super) enum Trail {
    Bare,
    Open(Box<Message>),
}

/// Every tile kestrel has, in its own order: its id (`[control] tiles`) and name.
pub const TILES: [(&str, &str); 10] = [
    ("wifi", "Wi-Fi"),
    ("bluetooth", "Bluetooth"),
    ("airplane", "Airplane mode"),
    ("dnd", "Do not disturb"),
    ("night-light", "Night light"),
    ("caffeine", "Caffeine"),
    ("power", "Power mode"),
    ("game", "Game mode"),
    ("warp", "WARP"),
    ("tailscale", "Tailscale"),
];

/// The tiles chosen, in their order: `[control] tiles`, or every tile.
pub fn chosen(cx_tiles: &[String]) -> Vec<&'static str> {
    if cx_tiles.is_empty() {
        return TILES.iter().map(|(id, _)| *id).collect();
    }
    cx_tiles
        .iter()
        .filter_map(|t| TILES.iter().find(|(id, _)| id == t).map(|(id, _)| *id))
        .collect()
}

/// A quick-settings tile: what it shows and what it does.
pub(super) struct Spec {
    /// Its id (`TILES`).
    pub(super) id: &'static str,
    pub(super) icon: Icon,
    pub(super) title: String,
    pub(super) status: String,
    pub(super) on: bool,
    pub(super) press: Message,
    pub(super) details: Option<Message>,
}

/// Every tile, in order. The view draws these and the keyboard acts on them, so the two
/// always agree.
pub(super) fn tiles(cx: &Cx<'_>) -> Vec<Spec> {
    let n = &cx.net;
    let (wifi_title, wifi_status) = match n.link {
        network::Link::Wired => ("Ethernet".to_string(), "Connected".to_string()),
        _ if !n.wifi_enabled => ("Wi-Fi".to_string(), "Off".to_string()),
        _ => (
            "Wi-Fi".to_string(),
            n.ssid.clone().unwrap_or_else(|| {
                if n.connecting {
                    "Connecting…".into()
                } else {
                    "Not connected".into()
                }
            }),
        ),
    };
    let b = &cx.bt;
    let bt_busy = b.devices.iter().find_map(|d| cx.in_progress(&d.path));
    let bt_status = if !b.powered {
        "Off".to_string()
    } else if let Some(want) = bt_busy {
        if want {
            "Connecting…"
        } else {
            "Disconnecting…"
        }
        .to_string()
    } else {
        let names: Vec<&str> = b.connected().map(|d| d.name.as_str()).collect();
        match names.len() {
            0 => "On".into(),
            1 => names[0].to_string(),
            k => format!("{k} devices"),
        }
    };
    let on_off = |on: bool| if on { "On" } else { "Off" }.to_string();
    let mut v = vec![
        Spec {
            id: "wifi",
            icon: wifi_icon(n),
            title: wifi_title,
            status: wifi_status,
            on: n.wifi_enabled || n.link == network::Link::Wired,
            press: Message::Wifi(!n.wifi_enabled),
            details: n.has_wifi.then_some(Message::Page(Page::Wifi)),
        },
        Spec {
            id: "bluetooth",
            icon: if b.powered {
                Icon::Bluetooth
            } else {
                Icon::BluetoothOff
            },
            title: "Bluetooth".into(),
            status: bt_status,
            on: b.powered,
            press: Message::Bluetooth(!b.powered),
            details: b.available.then_some(Message::Page(Page::Bluetooth)),
        },
        Spec {
            id: "airplane",
            icon: Icon::Plane,
            title: "Airplane mode".into(),
            status: on_off(crate::state::get(|s| s.toggles.airplane.is_some())),
            on: crate::state::get(|s| s.toggles.airplane.is_some()),
            press: Message::Airplane,
            details: None,
        },
        Spec {
            id: "dnd",
            icon: if cx.dnd { Icon::BellOff } else { Icon::Bell },
            title: "Do not disturb".into(),
            status: if !cx.dnd {
                "Off".into()
            } else {
                match crate::state::get(|s| s.toggles.dnd_until) {
                    Some(t) => format!("Until {}", until_text(t)),
                    None => "On".into(),
                }
            },
            on: cx.dnd,
            press: Message::Dnd,
            details: Some(Message::Page(Page::Quiet)),
        },
        Spec {
            id: "night-light",
            icon: Icon::Sunset,
            title: "Night light".into(),
            status: if cx.night_light {
                format!("{} K", cx.config.night_light_temperature)
            } else {
                "Off".into()
            },
            on: cx.night_light,
            press: Message::NightLight,
            details: Some(Message::Page(Page::NightLight)),
        },
        Spec {
            id: "caffeine",
            icon: Icon::Coffee,
            title: "Caffeine".into(),
            status: if !cx.caffeine {
                "Off".into()
            } else {
                match crate::state::get(|s| s.toggles.caffeine_until) {
                    Some(t) => format!("Until {}", until_text(t)),
                    None => "Staying awake".into(),
                }
            },
            on: cx.caffeine,
            press: Message::Caffeine,
            details: Some(Message::Page(Page::Awake)),
        },
    ];
    if let Some(prof) = cx.power.profile {
        v.push(Spec {
            id: "power",
            icon: match prof {
                power::Profile::PowerSaver => Icon::Leaf,
                power::Profile::Balanced => Icon::Gauge,
                power::Profile::Performance => Icon::Rocket,
            },
            title: "Power mode".into(),
            status: prof.label().to_string(),
            on: prof != power::Profile::Balanced,
            press: Message::Profile,
            details: Some(Message::Page(Page::Power)),
        });
    }
    v.push(Spec {
        id: "game",
        icon: Icon::Gamepad2,
        title: "Game mode".into(),
        status: if cx.game_mode { "Effects off" } else { "Off" }.into(),
        on: cx.game_mode,
        press: Message::GameMode,
        details: None,
    });
    if let Some(on) = cx.vpn.warp {
        v.push(Spec {
            id: "warp",
            icon: Icon::Cloud,
            title: "WARP".into(),
            status: if on { "Connected" } else { "Off" }.into(),
            on,
            press: Message::Warp(!on),
            details: Some(Message::Page(Page::Warp)),
        });
    }
    if let Some(on) = cx.vpn.tailscale {
        v.push(Spec {
            id: "tailscale",
            icon: Icon::Network,
            title: "Tailscale".into(),
            status: on_off(on),
            on,
            press: Message::Tailscale(!on),
            details: Some(Message::Page(Page::Tailscale)),
        });
    }
    // Only the chosen ones, in their order.
    let order = chosen(&cx.config.control.tiles);
    v.retain(|t| order.contains(&t.id));
    v.sort_by_key(|t| order.iter().position(|id| *id == t.id));
    v
}

// --- On kestrel's own core ---------------------------------------------------------------------

/// A control-centre message as the shell takes it.
fn to_app(m: Message) -> crate::app::Message {
    crate::app::Message::Panel(crate::panels::Message::Control(m))
}

/// `level_row_to` on the core, `width` wide with its trail: the mute button on a pill track,
/// the fill from the track's height to its width (red past 100 % when the volume may go above
/// it). No number on it, as macOS's, iOS's and GNOME's quick settings: the fill is the reading
/// (the keys' pop-up and Settings › Sound give the number). The pick from a picture,
/// 2026-11-28, after a number in or beside the track read badly in three tries.
#[allow(clippy::too_many_arguments)]
pub(super) fn level_core(
    s: Scheme,
    i: Icon,
    value: f32,
    top: f32,
    width: f32,
    on_change: fn(f32) -> Message,
    on_icon: Message,
    details: Trail,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{el, row};
    const H: f32 = 32.0;
    // As the island's bar (`modules::kit::level_bar`): the fill to 100 %, a boost past it in
    // red over the fill from its start; nothing jumps at 100 %.
    let top = top.max(1.0);
    let on_track = value.clamp(0.0, 1.0);
    let boost = crate::modules::kit::boost_share(value, top);
    let w = width;
    let fill_w = H + (w - H) * on_track;
    let fill_c = s.accent;
    let over = row()
        .layer()
        .center_cross()
        .child(
            k::kind(
                el().size(ICON_BOX, ICON_BOX)
                    .center()
                    .radius(tok::FULL)
                    .child(k::icon(i, tok::ICON, s.on_accent)),
                s,
                Kind::OnAccent,
            )
            .on_press(send(to_app(on_icon))),
        )
        .child(el().grow());
    // The page button, at the track's end: dark on the fill once the fill reaches it.
    let over = match &details {
        Trail::Bare => over,
        Trail::Open(d) => {
            let on_fill = fill_w >= w - ICON_BOX / 2.0;
            over.child(
                k::kind(
                    el().size(ICON_BOX, ICON_BOX)
                        .center()
                        .radius(tok::FULL)
                        .child(k::icon(
                            Icon::ChevronRight,
                            tok::ICON,
                            if on_fill { s.on_accent } else { s.ink_dim },
                        )),
                    s,
                    if on_fill { Kind::OnAccent } else { Kind::Ghost },
                )
                .on_press(send(to_app((**d).clone()))),
            )
        }
    };
    let track = el()
        .size(w, H)
        .radius(H / 2.0)
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
        .child(
            el().size(fill_w, H)
                .radius(H / 2.0)
                .clip()
                .fill(rgba(fill_c))
                .child(match boost {
                    Some(b) => el()
                        .beneath()
                        .size(H + (w - H) * b, H)
                        .radius(H / 2.0)
                        .fill(rgba(s.bad)),
                    None => el().beneath(),
                }),
        )
        .child(over)
        // The pointer's place along the track, the fill's end under it.
        .on_drag(move |o: &mut k::Outbox, f| {
            // The fill's end under the pointer, exactly: grabbing it at its end leaves the
            // level where it is (it jumped half a cap ahead on the press: a recording).
            let at = ((f * w - H) / (w - H).max(1.0)).clamp(0.0, 1.0);
            o.messages.push(to_app(on_change(at)));
        })
        // The keys step it from where it is (up to the boost, when there is one); the
        // keyboard on it lightens the track.
        .focus_fill(rgba(s.ink.scale_alpha(2.0 * tok::TONAL * s.opacity)))
        .on_adjust(move |o: &mut k::Outbox, step| {
            o.messages
                .push(to_app(on_change((value + step).clamp(0.0, top))));
        });
    row().w(width).center_cross().child(track)
}

/// The main page on kestrel's own core: the header, the tiles and the levels.
pub(super) fn main_core(cx: &Cx<'_>, width: f32) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, send};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let p = &cx.power;
    let summary = if p.has_battery {
        let detail = if p.full {
            "Fully charged".to_string()
        } else if p.time_left > 0 {
            if p.charging {
                format!("{} until full", duration(p.time_left))
            } else {
                format!("{} left", duration(p.time_left))
            }
        } else if p.charging {
            "Charging".to_string()
        } else if p.held {
            "Charging on hold".to_string()
        } else {
            "On battery".to_string()
        };
        row()
            .gap(tok::M)
            .center_cross()
            .child(k::icon(
                battery_icon(p),
                tok::ICON,
                if p.percent < 15.0 && !p.charging && !p.held {
                    s.bad
                } else {
                    s.ink
                },
            ))
            .child(k::figures(
                format!("{:.0}%", p.percent),
                text::BODY,
                s.ink,
                theme::MEDIUM,
            ))
            .child(k::label(detail, text::SMALL, s.ink_dim))
    } else {
        row().child(k::label_w(
            "Quick settings",
            text::BODY,
            s.ink,
            theme::SEMIBOLD,
        ))
    };
    let button = |i: Icon, m: Message| k::icon_button(s, i, send(to_app(m)));
    let header = row()
        .w_full()
        .pad(
            tok::NONE,
            tok::NONE,
            ui::TILE_INSET - (tok::BAR_ITEM - tok::ICON) / 2.0,
            tok::NONE,
        )
        .gap(tok::XXS)
        .center_cross()
        .child(
            el().grow()
                .pad(ui::TILE_INSET, tok::NONE, tok::NONE, tok::NONE)
                .child(summary),
        )
        .child(button(Icon::Settings, Message::Toggle("settings")))
        .child(button(Icon::Camera, Message::Toggle("capture")))
        .child(button(Icon::Image, Message::Toggle("wallpaper")))
        .child(button(Icon::Lock, Message::Lock));
    let specs = tiles(cx);
    let mut grid = col().w_full().gap(tok::M);
    let mut it = specs.into_iter().map(|t| {
        k::tile(
            s,
            ui::Tile {
                icon: t.icon,
                title: t.title,
                status: t.status,
                on: t.on,
                press: to_app(t.press),
                details: t.details.map(to_app),
            },
        )
    });
    while let Some(first) = it.next() {
        let second = it.next().unwrap_or_else(|| el().grow());
        grid = grid.child(row().w_full().gap(tok::M).child(first).child(second));
    }
    // The levels, at the tiles' edges: they kept the padding of a card whose fill went
    // (2026-11-12, "no grey card boxes"), so they started 12 px in from the tiles.
    let inner = width;
    let mut levels = col().w_full().gap(tok::M);
    if let Some(d) = cx.audio.sink() {
        let top = cx.boost_top();
        levels = levels.child(level_core(
            s,
            level_icon(Some(d)),
            if d.muted { 0.0 } else { d.volume.min(top) },
            top,
            inner,
            Message::SinkVolume,
            Message::SinkMute,
            Trail::Open(Box::new(Message::Page(Page::Output))),
        ));
    }
    // The microphone is on the sound page (the volume's chevron), not a level of its own here
    // (the owner's call 2026-11-25: one place for sound).
    let (level, set): (f32, fn(f32) -> Message) = match cx.light {
        Light::Backlight(v) => (v, Message::Brightness),
        Light::Monitor(v) => (v, Message::DdcBrightness),
        Light::Dim(v) => (v, Message::Dim),
    };
    levels = levels.child(level_core(
        s,
        Icon::Sun,
        level,
        1.0,
        inner,
        set,
        Message::BrightnessDone,
        Trail::Bare,
    ));
    vec![
        ("header".to_string(), header),
        ("tiles".to_string(), grid),
        ("levels".to_string(), levels),
    ]
}
