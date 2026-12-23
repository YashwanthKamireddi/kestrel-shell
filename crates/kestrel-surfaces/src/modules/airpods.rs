//! AirPods, while connected (notable): a circle whose edge fills to the lower bud's charge;
//! not connected, hidden. A press opens their page on the Desk, their home.

#![deny(clippy::disallowed_methods)]

use super::kit::*;
use crate::theme::{Ink, Role};
use crate::ui;

/// What a click opens: the Desk's AirPods (`Info::opens`).
pub const OPENS: Route = Route::Desk(desk::DeskPage::AirPods);

pub fn level(bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    if crate::panels::desk::column::pods::device(bar.cx.bt).is_some() {
        Level::Notable
    } else {
        Level::Hidden
    }
}

pub fn view(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Vec<View> {
    pods(bar, o, s, open).into_iter().collect()
}

/// The charge ring's stroke.
const RING: f32 = 2.5;

/// AirPods, while connected (`modules::airpods`): a circle whose edge is a slim ring filled to
/// the lower bud's charge, headphones inside at a caption's glyph size (the ring takes the
/// body's room).
#[expect(
    clippy::disallowed_methods,
    reason = "a gauge: its ring fills the bar's button (tok::BAR_ITEM, as the music bubble's \
              cover beside it)"
)]
fn pods(bar: &Model<'_>, o: &Screen<'_>, s: Scheme, open: Option<PanelKind>) -> Option<View> {
    crate::panels::desk::column::pods::device(bar.cx.bt)?;
    // A button's size: its pill is then a circle the size of the music bubble (asked for the
    // pill's height, the pill came out wider than tall, an egg beside a circle).
    let d = tok::BAR_ITEM;
    let charge = bar.cx.pods.and_then(|p| {
        Some(crate::services::airpods::Charge {
            level: p.level()?,
            charging: p.charging(),
        })
    });
    let (value, tint) = match charge {
        Some(c) => (
            f32::from(c.level) / 100.0,
            crate::panels::desk::column::pods::tint(s, c),
        ),
        None => (0.0, s.ink_faint),
    };
    // A band of the pill's black keeps the ring apart from the wallpaper.
    let gauge = el()
        .size(d, d)
        .radius(tok::FULL)
        .fill(rgba(crate::theme::surface(s)))
        .child(
            kestrel_ui::ring(
                value,
                d,
                RING,
                rgba(tint),
                rgba(s.ink.scale_alpha(tok::TRACK)),
            )
            .key("ring"),
        );
    Some(
        states(
            s,
            el().size(d, d)
                .center()
                .radius(tok::FULL)
                .child(gauge)
                .child(el().layer().center().child(ui::icon(
                    s,
                    // The AirPods' one glyph (`bt_page::device_icon`).
                    Icon::Earbuds,
                    Role::Caption,
                    Ink::Primary,
                ))),
            super::control_on(bar, open, crate::panels::desk::DeskPage::AirPods),
        )
        .on_press(opens(OPENS, o.id)),
    )
}
