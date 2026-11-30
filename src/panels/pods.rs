//! AirPods, opened from their circle in the bar: each bud's and the case's charge, and a way
//! to disconnect.

use crate::services::airpods::Charge;
use crate::services::bluetooth;
use crate::theme::Color;
use crate::theme::tok;
use crate::theme::{self, Scheme, text};
use crate::ui::{self, Icon};

pub const WIDTH: f32 = crate::theme::tok::PANEL_S;

/// The connected AirPods, if any.
pub fn device(bt: &bluetooth::State) -> Option<&bluetooth::Device> {
    bt.connected()
        .find(|d| crate::services::airpods::is_airpods(&d.modalias, &d.icon))
}

/// The colour for a charge: the theme's accent; green charging, amber then red when low.
pub fn tint(s: Scheme, c: Charge) -> Color {
    if c.charging {
        s.good
    } else if c.level <= 15 {
        s.bad
    } else if c.level <= 30 {
        s.warn
    } else {
        s.accent
    }
}

/// What the AirPods panel asks for.
#[derive(Clone, Debug)]
pub enum Message {
    Disconnect(String),
}

pub fn update(m: Message) -> super::action::Action<Message> {
    let Message::Disconnect(path) = m;
    super::action::Action::Change(crate::app::Change::Device {
        path,
        connect: false,
    })
}

/// The AirPods panel on kestrel's own core: the header, then each part's charge, arriving in
/// turn.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::core::{self as k, section, send};
    use kestrel_ui::{col, el};
    let (_, cx) = super::cx::of(app);
    let s = cx.scheme;
    let pods_msg = |m: Message| App::Panel(super::Message::Pods(m));
    let name = device(cx.bt).map_or("AirPods", |d| d.name.as_str());
    let failed = device(cx.bt).and_then(|d| {
        cx.device_error
            .filter(|(p, _)| *p == d.path)
            .map(|(_, why)| why.clone())
    });
    let status = match failed {
        // Why a disconnect failed, when it did (said, not left to guess).
        Some(why) => k::label(why, text::CAPTION, s.bad),
        None => k::label(
            if device(cx.bt).is_some_and(|d| cx.in_progress(&d.path) == Some(false)) {
                "Disconnecting…"
            } else {
                "Connected"
            },
            text::CAPTION,
            s.ink_dim,
        ),
    };
    let mut button = k::pill(
        s,
        k::label("Disconnect", text::CAPTION, s.ink),
        crate::ui::control::Kind::Tonal,
    );
    if let Some(d) = device(cx.bt) {
        button = button.on_press(send(pods_msg(Message::Disconnect(d.path.clone()))));
    }
    let header = kestrel_ui::row()
        .w_full()
        .gap(tok::L)
        .center_cross()
        .child(
            col()
                .grow()
                .gap(tok::HAIR)
                .child(k::label_w(
                    ui::fit(name, text::BODY, 200.0),
                    text::BODY,
                    s.ink,
                    theme::SEMIBOLD,
                ))
                .child(status),
        )
        .child(button);
    let p = cx.pods.cloned().unwrap_or_default();
    let mut parts = vec![("header", header)];
    let nothing = p.headset.is_none() && p.left.is_none() && p.right.is_none() && p.case.is_none();
    if nothing {
        // No battery heard yet: said, on up to two lines (the core draws one line per run).
        let hint = ui::two_lines(
            "Battery not reported yet. Take a bud out or open the case near the laptop.",
            text::SMALL,
            WIDTH - 2.0 * tok::PANEL_PAD,
        );
        parts.push((
            "hint",
            col().w_full().children(
                hint.lines()
                    .map(|l| k::label(l.to_string(), text::SMALL, s.ink_dim)),
            ),
        ));
    } else if let Some(h) = p.headset {
        parts.push((
            "headset",
            part_core(s, Icon::Headphones, "Headphones", Some(h)),
        ));
    } else {
        parts.push(("left", part_core(s, Icon::EarbudLeft, "Left", p.left)));
        parts.push(("right", part_core(s, Icon::EarbudRight, "Right", p.right)));
        if p.case.is_some() {
            parts.push(("case", part_core(s, Icon::EarbudCase, "Case", p.case)));
        }
    }
    // The header a little further from the parts than they are from each other (`view`).
    let n = parts.len();
    col()
        .w_full()
        .padding(tok::PANEL_PAD, tok::PANEL_PAD)
        .gap(tok::L)
        .children(parts.into_iter().enumerate().map(|(i, (key, e))| {
            let e = if i == 0 && n > 1 {
                el().w_full().child(e).child(el().h(tok::XL - tok::L))
            } else {
                e
            };
            section(e, key)
        }))
}

/// `part` on the core.
fn part_core(s: Scheme, glyph: Icon, name: &str, charge: Option<Charge>) -> crate::ui::core::View {
    use crate::ui::core::{self as k, rgba};
    use kestrel_ui::{el, row};
    const TRACK: f32 = 110.0;
    const BAR: f32 = 6.0;
    let (fill, color) = match charge {
        Some(c) => (f32::from(c.level) / 100.0, tint(s, c)),
        None => (0.0, s.ink_faint),
    };
    let mut track = el()
        .w(TRACK)
        .h(BAR)
        .radius(tok::FULL)
        .fill(rgba(s.ink.scale_alpha(tok::FILL_STRONG * s.opacity)));
    if fill > 0.0 {
        track = track.child(
            el().w((TRACK * fill).round().max(BAR))
                .h(BAR)
                .radius(tok::FULL)
                .fill(rgba(s.fade(color))),
        );
    }
    let number = match charge {
        Some(c) => {
            let mut r = row().gap(tok::XXS).center_cross().child(k::label_w(
                format!("{}%", c.level),
                text::BODY,
                s.ink,
                theme::SEMIBOLD,
            ));
            if c.charging {
                r = r.child(k::icon(Icon::Zap, tok::ICON_XS, s.good));
            }
            r
        }
        None => row().child(k::label("–", text::BODY, s.ink_faint)),
    };
    let on = charge.is_some();
    row()
        .w_full()
        .gap(tok::L)
        .center_cross()
        .child(el().size(26.0, 26.0).center().child(k::icon(
            glyph,
            tok::ICON_L,
            if on { s.ink } else { s.ink_faint },
        )))
        .child(el().grow().child(k::label_w(
            name.to_string(),
            text::BODY,
            if on { s.ink } else { s.ink_dim },
            theme::MEDIUM,
        )))
        .child(track)
        .child(row().w(48.0).end().child(number))
}
