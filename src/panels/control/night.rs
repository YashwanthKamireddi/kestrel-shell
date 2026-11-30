//! The control centre's night page.

use super::*;
use crate::theme::tok;
// Explicit: the prelude has a `column!` of its own (the source line).

/// `night_page` on the core, `width` wide: the warmth slider from candle to daylight and the
/// sunset-to-sunrise switch.
pub(super) fn night_core(
    st: &State,
    cx: &Cx<'_>,
    width: f32,
) -> Vec<(String, crate::ui::core::View)> {
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{col, el, row};
    let s = cx.scheme;
    let to_app = |m: Message| crate::app::Message::Panel(crate::panels::Message::Control(m));
    let on = cx.night_light;
    let header = k::subpage_header(
        s,
        "Night light",
        to_app(Message::Page(Page::Main)),
        k::switch(s, on, "night", send(to_app(Message::NightLight))),
    );
    let kelvin = st.kelvin.unwrap_or(cx.config.night_light_temperature);
    let v = ((kelvin as f32 - WARMEST) / (COOLEST - WARMEST)).clamp(0.0, 1.0);
    const H: f32 = 32.0;
    let w = width - 2.0 * tok::XS;
    let warm = crate::theme::Color::WARM;
    let bar = el()
        .size(w, H)
        .radius(H / 2.0)
        .fill(rgba(s.ink.scale_alpha(tok::TONAL * s.opacity)))
        .child(
            el().size(H + (w - H) * v, H)
                .radius(H / 2.0)
                .fill(rgba(s.fade(warm))),
        )
        .child(
            row()
                .layer()
                .center_cross()
                .child(el().size(H, H).center().child(k::icon(
                    Icon::Sunset,
                    tok::ICON,
                    s.on_accent,
                )))
                .child(el().grow())
                .child(k::label(
                    format!("{kelvin} K"),
                    text::SMALL,
                    if v > 0.82 { s.on_accent } else { s.ink_dim },
                ))
                .child(el().w(tok::L)),
        )
        .on_drag(move |o: &mut k::Outbox, f| {
            // The fill's end under the pointer, exactly (as the levels' sliders).
            let at = ((f * w - H) / (w - H).max(1.0)).clamp(0.0, 1.0);
            o.messages.push(to_app(Message::Warmth(at)));
        })
        .on_drag_end(send(to_app(Message::WarmthDone)))
        // The keys step it (and set it, as a drag's end does).
        .focus_fill(rgba(s.ink.scale_alpha(2.0 * tok::TONAL * s.opacity)))
        .on_adjust(move |o: &mut k::Outbox, step| {
            o.messages
                .push(to_app(Message::Warmth((v + step).clamp(0.0, 1.0))));
            o.messages.push(to_app(Message::WarmthDone));
        });
    let ends = row()
        .w_full()
        .child(k::label("Warmer", text::CAPTION, s.ink_faint))
        .child(el().grow())
        .child(k::label("Cooler", text::CAPTION, s.ink_faint));
    let mut parts = vec![
        ("header".to_string(), header),
        (
            "warmth".to_string(),
            col()
                .w_full()
                .padding(tok::XS, tok::XS)
                .gap(tok::S)
                .child(bar)
                .child(ends),
        ),
    ];
    // Sunset to sunrise: only with the weather's times to follow.
    if let Some(w) = cx.weather.filter(|w| !w.sunset.is_empty()) {
        let auto = cx.config.night_light_schedule;
        parts.push((
            "schedule".to_string(),
            k::list_row(
                s,
                k::icon(Icon::Sunset, tok::ICON, s.ink_dim),
                "Sunset to sunrise",
                Some(format!("{} – {}", w.sunset, w.sunrise)),
                k::switch(s, auto, "schedule", send(to_app(Message::Schedule(!auto)))),
                false,
                Some(to_app(Message::Schedule(!auto))),
            ),
        ));
    }
    parts
}
