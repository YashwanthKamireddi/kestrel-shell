//! AirPods, while connected: a circle whose edge fills to the lower bud's charge.

use super::kit::*;

pub fn view(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    pods(app, o, s, open).into_iter().collect()
}

/// The charge ring's stroke.
const RING: f32 = 2.5;

/// AirPods, while connected (`modules::airpods`): a circle whose edge is a slim ring filled to
/// the lower bud's charge, headphones inside.
fn pods(app: &App, o: &Output, s: Scheme, open: Option<PanelKind>) -> Option<View> {
    crate::panels::pods::device(&app.bt)?;
    // A button's size: its pill is then a circle the size of the music bubble (asked for the
    // pill's height, the pill came out wider than tall, an egg beside a circle).
    let d = tok::BAR_ITEM;
    let charge = app.pods.as_ref().and_then(|p| {
        Some(crate::services::airpods::Charge {
            level: p.level()?,
            charging: p.charging(),
        })
    });
    let (value, tint) = match charge {
        Some(c) => (f32::from(c.level) / 100.0, crate::panels::pods::tint(s, c)),
        None => (0.0, s.ink_faint),
    };
    // A button's size, as the music bubble's cover: the pill's glass shows around it.
    let size = d;
    // A band of the pill's black keeps the ring apart from the wallpaper.
    let gauge = el()
        .size(size, size)
        .radius(tok::FULL)
        .fill(rgba(crate::theme::surface(s)))
        .child(
            kestrel_ui::ring(
                value,
                size,
                RING,
                rgba(tint),
                rgba(s.ink.scale_alpha(tok::TRACK * s.opacity)),
            )
            .key("ring"),
        );
    Some(
        states(
            s,
            el().size(d, d).center().radius(d / 2.0).child(gauge).child(
                el().layer()
                    .center()
                    .child(icon(Icon::Headphones, tok::ICON_S, s.ink)),
            ),
            open == Some(PanelKind::Pods),
        )
        .on_press(toggle(PanelKind::Pods, o.id)),
    )
}
