//! The bar's design language on kestrel's own core: what every module's view is drawn from
//! (the bar's one button height, shape and states, the pills' look, opening a panel under the
//! button pressed), and what the module files share.

pub(crate) use crate::app::{App, Message, Output};
pub(crate) use crate::panels::{PanelKind, control};
pub(crate) use crate::theme::{self, Scheme, text, tok};
pub(crate) use crate::ui::Icon;
pub(crate) use crate::ui::core::{Outbox, View, figures, icon, label, label_w, rgba};
pub(crate) use kestrel_runtime::Rectangle;
pub(crate) use kestrel_ui::{Motion, el, row};

/// A pill's height: the bar less 3 px above and below.
pub(crate) const PILL_H: f32 = tok::BAR - 6.0;

/// A spring from the motion tokens (none with motion off: at once).
pub(crate) fn spring(token: (f32, f32)) -> Option<Motion> {
    crate::motion::tuning().spring(token).map(Motion::spring)
}

pub(crate) fn with_motion(e: View, m: Option<Motion>) -> View {
    match m {
        Some(m) => e.motion(m),
        None => e,
    }
}

/// The bar's button states (`Control::bar`): frosted, none at all (no film, no boxes, design
/// call 2026-11-13); on black, it sits a little dimmed under the bar's black until aimed at, held
/// or its panel is open.
pub(crate) fn states(s: Scheme, body: View, active: bool) -> View {
    if theme::glass() || active {
        return body;
    }
    let e = body.opacity(1.0 - 0.16 * s.opacity).lit_opacity(1.0);
    with_motion(
        e,
        Some(Motion::EaseOut(std::time::Duration::from_secs_f32(
            crate::motion::secs(tok::HOVER_IN),
        ))),
    )
}

/// A bar button holding `content` (`modules::chip`): the bar's one height, padding and shape.
pub(crate) fn chip(s: Scheme, content: View, active: bool) -> View {
    states(
        s,
        row()
            .h(tok::BAR_ITEM)
            .padding(tok::L, 0.0)
            .center_cross()
            .radius(tok::BAR_ITEM / 2.0)
            .child(content),
        active,
    )
}

/// A round bar button holding `content` (`modules::icon_chip`).
pub(crate) fn round(s: Scheme, content: View, active: bool) -> View {
    states(
        s,
        el().size(tok::BAR_ITEM, tok::BAR_ITEM)
            .center()
            .radius(tok::BAR_ITEM / 2.0)
            .child(content),
        active,
    )
}

pub(crate) fn icon_chip(s: Scheme, i: Icon, color: crate::theme::Color, active: bool) -> View {
    round(s, icon(i, tok::ICON, color), active)
}

/// A status glyph that says when its state changes (SF Symbols' replace, the pick 2026-11-27):
/// keyed by `state`, so a new state's glyph grows in from half size with a small bounce while
/// the old one shrinks away quickly under it; a change inside one state (the Wi-Fi's signal,
/// the volume's level) just changes the glyph. What is on the bar at start is there at once.
pub(crate) fn symbol(app: &App, state: &str, i: Icon, color: crate::theme::Color) -> View {
    let g = icon(i, tok::ICON, color).key(format!("symbol-{state}"));
    if app.born.elapsed() < std::time::Duration::from_millis(1500) {
        return g;
    }
    let Some(bounce) = spring(tok::SPRING_SYMBOL) else {
        return g;
    };
    let out = std::time::Duration::from_secs_f32(crate::motion::secs(tok::MORPH_OUT));
    g.away(kestrel_ui::Away::FADE.scale(0.5))
        .enter(bounce)
        .leave(Motion::EaseOut(out))
}

/// `symbol` on a round bar button.
pub(crate) fn symbol_chip(
    app: &App,
    s: Scheme,
    state: &str,
    i: Icon,
    color: crate::theme::Color,
    active: bool,
) -> View {
    round(s, symbol(app, state, i, color), active)
}

/// Opens `kind` under the button pressed (its box is the outbox's `at`).
pub(crate) fn toggle(
    kind: PanelKind,
    out: kestrel_runtime::OutputId,
) -> impl Fn(&mut Outbox) + 'static {
    move |b: &mut Outbox| b.messages.push(Message::Toggle(kind, out, b.at))
}

/// Opens the control centre on `page` under the button pressed.
pub(crate) fn control_at(
    page: control::Page,
    out: kestrel_runtime::OutputId,
) -> impl Fn(&mut Outbox) + 'static {
    move |b: &mut Outbox| b.messages.push(Message::ControlAt(page, out, b.at))
}

pub(crate) fn send(m: Message) -> impl Fn(&mut Outbox) + 'static {
    crate::ui::core::send(m)
}

/// A wheel as the kit's controls read it: lines, or touchpad pixels at 40 a line.
pub(crate) fn lines(w: kestrel_ui::Wheel) -> f32 {
    match w {
        kestrel_ui::Wheel::Lines(y) => y,
        kestrel_ui::Wheel::Pixels(y) => y / 40.0,
    }
}

/// One line of text cut to `max` px with an ellipsis (`ui::fit`).
pub(crate) fn line(
    t: &str,
    px: f32,
    weight: crate::theme::Weight,
    color: crate::theme::Color,
    max: f32,
) -> View {
    label_w(crate::ui::fit(t, px, max), px, color, weight)
}

/// A floating pill's look : frosted, the compositor's
/// blur under a dark tint with a faint rim; on black, the bar's black.
pub(crate) fn frost(app: &App, e: View, radius: f32) -> View {
    let s = app.scheme;
    let e = e.radius(radius);
    match app.config.material {
        crate::config::Material::Frosted => e
            .blur()
            .fill(rgba(s.base.scale_alpha(tok::GLASS * s.opacity)))
            .border(1.0, rgba(s.ink.scale_alpha(tok::FILL * s.opacity))),
        crate::config::Material::Black => e.fill(rgba(s.base)),
    }
}

/// A player's cover at `size` (`media::art_plain`): the picture, or a music note on a raised
/// square when there is none; `dim` its opacity (paused: half).
pub(crate) fn art(
    s: Scheme,
    p: &crate::services::mpris::Player,
    size: f32,
    radius: f32,
    dim: f32,
) -> View {
    // Square pixels, rounded by the scene as it draws (its 8 x 8 samples per pixel give a
    // smoother edge than a round mask baked into the picture at one sample).
    let e = match crate::panels::media::art_pixmap(p, size, 0.0) {
        Some(pic) => kestrel_ui::image(pic).size(size, size).radius(radius),
        None => el()
            .size(size, size)
            .center()
            .radius(radius)
            .fill(rgba(s.raised))
            .child(icon(Icon::Music, size * 0.4, s.ink_faint)),
    };
    e.opacity(dim * s.opacity)
}

/// Where the notifications open: at the island, the centre of the bar, wherever the bell is.
pub(crate) fn at_island(o: &Output) -> Rectangle {
    Rectangle::new(
        kestrel_runtime::Point::new(o.size.width / 2.0, 0.0),
        kestrel_runtime::Size::new(0.0, tok::BAR),
    )
}

/// The island's level bar (`ui::level_bar`): the track, the fill in the accent to 100 %; a
/// boosted volume past 100 % is said in colour over it, the boost's share of the track in red
/// from its start (one scale, nothing jumps or moves: the scale used to change at 100 %, and
/// the fill jumped from full to two thirds as a scroll passed it; a notch at 100 % read as a
/// stray line: recordings 2026-11-25).
pub(crate) fn level_bar(s: Scheme, value: f32, top: f32, width: f32, height: f32) -> View {
    let on = value.clamp(0.0, 1.0);
    let fill = if value > 0.0 { s.accent } else { s.ink_faint };
    let bar = el()
        .size(width, height)
        .radius(height / 2.0)
        .fill(rgba(s.ink.scale_alpha(tok::FILL * s.opacity)))
        .child(
            el().key("fill")
                .size((width * on).max(height), height)
                .radius(height / 2.0)
                .fill(rgba(fill)),
        );
    match boost_share(value, top) {
        Some(b) => bar.child(
            el().key("boost")
                .layer()
                .size((width * b).max(height), height)
                .radius(height / 2.0)
                .fill(rgba(s.bad)),
        ),
        None => bar,
    }
}

/// How much of a level's track the boost past 100 % takes (0 to 1 of the way to `top`), when
/// there is one.
pub(crate) fn boost_share(value: f32, top: f32) -> Option<f32> {
    (top > 1.0 && value > 1.0 + 1e-4).then(|| ((value - 1.0) / (top - 1.0)).clamp(0.0, 1.0))
}

/// `level_bar` that the pointer drags and the keys step: `change` gets the new level. The
/// pointer sets 0 to 100 % along the track; the keys step past it to `top` (a boost is asked
/// for on purpose). The same bar, so a pop-up's pill and its card show one level the same way.
pub(crate) fn level_slider(
    s: Scheme,
    value: f32,
    top: f32,
    width: f32,
    height: f32,
    change: impl Fn(&mut crate::ui::core::Outbox, f32) + 'static,
) -> View {
    let change = std::rc::Rc::new(change);
    let top = top.max(1.0);
    level_bar(s, value, top, width, height)
        .on_drag({
            let change = change.clone();
            move |o, f| change(o, f.clamp(0.0, 1.0))
        })
        .on_adjust(move |o, step| change(o, (value + step).clamp(0.0, top)))
}

/// The weather's illustrated icon for the bar (`ui::weather_picture`), its white glyph if it
/// cannot be drawn.
pub(crate) fn weather_glyph(w: &crate::services::web::Weather, s: Scheme) -> View {
    match crate::ui::weather_picture(w.code, w.is_day, tok::WEATHER_BAR) {
        Some(p) => kestrel_ui::image(p)
            .size(tok::WEATHER_BAR, tok::WEATHER_BAR)
            .opacity(s.opacity),
        None => icon(crate::ui::weather_icon(w), tok::ICON, s.ink),
    }
}
