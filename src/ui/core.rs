//! The kit on kestrel's own core (`kestrel_ui`, docs/design/CORE.md): what every view is built
//! from. One set of tokens, state tones (`control::Kind::tones`) and type.

use kestrel_ui::{El, Motion, TextRun, text};

use crate::app::Message;
use crate::theme::Scheme;
use crate::ui::Icon;
use crate::ui::control::Kind;

/// What a press asks the shell to do.
#[derive(Default)]
pub struct Outbox {
    pub messages: Vec<Message>,
    /// The box of the element whose handler runs, in its surface's coordinates (a bar button:
    /// the panel it opens grows out of it). Set by the bar's host.
    pub at: kestrel_runtime::Rectangle,
}

/// A view on the core.
pub type View = El<Outbox>;

/// A colour as the core takes it (straight RGBA).
pub fn rgba(c: crate::theme::Color) -> [f32; 4] {
    [c.r, c.g, c.b, c.a]
}

/// An icon from the shell's icon font, in a box its size square: the glyphs are drawn centred
/// on their em square (Material Symbols' 24 grid), so the box's middle is the icon's. Laid out
/// as a line of text (1.3 × its size, a 21 px box for 16 px) its middle fell on a half pixel
/// and its baseline was rounded down: every bar icon sat a pixel low in its button.
pub fn icon(i: Icon, px: f32, color: crate::theme::Color) -> View {
    let mut run = TextRun::new(i.glyph().to_string(), px, 400);
    run.family = Some(crate::ui::icon::FAMILY.into());
    run.leading = Some(1.0);
    text(run, rgba(color))
}

/// A line of text in the shell's face, at its default weight.
pub fn label(s: impl Into<String>, px: f32, color: crate::theme::Color) -> View {
    label_w(s, px, color, crate::theme::MEDIUM)
}

/// A number that changes in place (the time) at `weight`, with tabular digits: it keeps its
/// width, so nothing beside it moves as it changes.
pub fn figures(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    weight: crate::theme::Weight,
) -> View {
    text(
        crate::theme::text::run(s, px, weight).tabular(),
        rgba(color),
    )
}

/// A line of text at `weight`.
pub fn label_w(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    weight: crate::theme::Weight,
) -> View {
    text(crate::theme::text::run(s, px, weight), rgba(color))
}

/// A round button holding one icon: clear, the scheme's hover and raised
/// press tones.
pub fn icon_button(s: Scheme, i: Icon, press: impl Fn(&mut Outbox) + 'static) -> View {
    use crate::theme::tok;
    kestrel_ui::el()
        .size(tok::BAR_ITEM, tok::BAR_ITEM)
        .center()
        .radius(tok::BAR_ITEM / 2.0)
        .fill([0.0; 4])
        .hover_fill(rgba(s.hover()))
        .press_fill(rgba(s.raised_press))
        .focus_fill(rgba(s.raised_press))
        .child(icon(i, tok::ICON, s.ink))
        .on_press(press)
}

/// A panel section: keyed, fading where it rests when it goes. It arrives with the panel, at
/// once: sections arriving one after another left the card empty for its first frames (a
/// flicker at every opening, a recording 2026-11-23); rising into place read as shaking.
pub fn section(e: View, key: &str) -> View {
    e.key(key).away(kestrel_ui::Away::FADE)
}

/// The one panel heading: its title (HEADING, SemiBold) and what acts on the whole panel at
/// its end, on one centre line, one height. `inset` is how far in the panel's rows start
/// from its padding (a grid's pictures inside their tiles), so the title lines up with them.
/// Six panels had three title sizes and four insets (2026-11-25).
pub fn panel_header(
    s: Scheme,
    title: impl Into<String>,
    inset: f32,
    trailing: impl IntoIterator<Item = View>,
) -> View {
    use crate::theme::{text as type_, tok};
    kestrel_ui::row()
        .w_full()
        .h(tok::H_SMALL)
        .padding(inset, tok::NONE)
        .gap(tok::M)
        .center_cross()
        .child(kestrel_ui::el().grow().child(label_w(
            title,
            type_::HEADING,
            s.ink,
            crate::theme::SEMIBOLD,
        )))
        .children(trailing)
}

/// Pushes `m` to the shell when pressed.
pub fn send(m: Message) -> impl Fn(&mut Outbox) + 'static {
    move |o: &mut Outbox| o.messages.push(m.clone())
}

/// `e` drawn in one of the kit's styles: its fill at rest, under the pointer and held, the
/// change easing in; the keyboard's place in the press tone, shown at once. Only its tones
/// move (`El::tones`): its box changes with the layout, as everything beside it does.
pub fn kind(e: View, s: Scheme, k: Kind) -> View {
    let (rest, hover, press) = k.tones(s);
    e.fill(rgba(rest))
        .hover_fill(rgba(hover))
        .press_fill(rgba(press))
        .focus_fill(rgba(press))
}

/// Prepares `class`'s icon at `px` (looked up in the icon theme and decoded), so `app_icon`
/// later only finds it kept. Blocking: for a background thread.
pub fn warm_app_icon(class: &str, px: f32) {
    use crate::services::{apps, icons};
    if let Some(p) = icons::lookup(&apps::icon_for_class(class)) {
        crate::ui::warm_picture(&p, px);
    }
}

/// An app's icon from its desktop entry, `px` across; `fallback` from the
/// icon font if it has none.
pub fn app_icon(s: Scheme, class: &str, px: f32, fallback: Icon) -> View {
    app_picture(s, app_icon_picture(class, px), px, fallback)
}

/// `class`'s icon at `px`, looked up and decoded (kept after the first time). Blocking: for
/// a background thread, or a view whose icon was prepared (`warm_app_icon`).
pub fn app_icon_picture(class: &str, px: f32) -> Option<crate::ui::Picture> {
    use crate::services::{apps, icons};
    icons::lookup(&apps::icon_for_class(class)).and_then(|p| crate::ui::sharp_file(&p, px))
}

/// An app's icon already prepared, drawn as `app_icon` draws it; `fallback` from the icon
/// font without one.
pub fn app_picture(s: Scheme, pic: Option<crate::ui::Picture>, px: f32, fallback: Icon) -> View {
    match pic {
        Some(p) => kestrel_ui::image(p).size(px, px).opacity(s.opacity),
        None => icon(fallback, (px * 0.85).round(), s.ink_dim),
    }
}

/// The small pill button (`Control::pill`): `content` on the kit's pill, `k` its style.
pub fn pill(s: Scheme, content: View, k: Kind) -> View {
    use crate::ui::control::{PILL_PAD_X, PILL_PAD_Y, PILL_ROUND};
    kind(
        kestrel_ui::row()
            .padding(PILL_PAD_X, PILL_PAD_Y)
            .center_cross()
            .radius(PILL_ROUND)
            .child(content),
        s,
        k,
    )
}

/// A tray app's icon at `px` (`modules::tray_picture`, as the bar draws it).
pub fn tray_icon(s: Scheme, item: &crate::services::tray::Item, px: f32) -> View {
    use crate::modules::tray::TrayPicture;
    let pic = match crate::modules::tray::tray_picture(item) {
        TrayPicture::File(p) => crate::ui::sharp_file(&p, px),
        TrayPicture::Pixels(p) => crate::ui::pixels_at(p, px),
        TrayPicture::None => None,
    };
    match pic {
        Some(p) => kestrel_ui::image(p).size(px, px).opacity(s.opacity),
        None => icon(Icon::AppWindow, px, s.ink_dim),
    }
}

/// The on/off switch: the knob slides across on a quick spring with no overshoot when it
/// changes (a 16 px travel: SPRING_OPEN's 0.3 s read as soft).
pub fn switch(s: Scheme, on: bool, key: &str, press: impl Fn(&mut Outbox) + 'static) -> View {
    // Off: a hover step under a gauge's track, reaching it under the pointer.
    let (off, off_hover) = {
        use crate::theme::tok::{HOVER, TRACK};
        (
            s.ink.scale_alpha((TRACK - HOVER) * s.opacity),
            s.ink.scale_alpha(TRACK * s.opacity),
        )
    };
    let spring = crate::motion::tuning()
        .spring(crate::theme::tok::SPRING_CLOSE)
        .map_or(Motion::EaseOut(std::time::Duration::ZERO), Motion::spring);
    let mut track = kestrel_ui::row()
        .key(key)
        .size(36.0, 20.0)
        .padding(3.0, 3.0)
        .center_cross()
        .radius(10.0)
        .fill(rgba(if on { s.accent } else { off }))
        .hover_fill(rgba(if on { s.accent } else { off_hover }))
        .press_fill(rgba(if on { s.accent } else { off_hover }))
        // Its colour plays; its box goes with the layout (only the knob travels).
        .tones(spring);
    if on {
        track = track.end();
    }
    track
        .child(
            kestrel_ui::el()
                .key("knob")
                .size(14.0, 14.0)
                .radius(7.0)
                .fill(rgba(if on { s.on_accent } else { s.ink_dim }))
                .motion(spring),
        )
        .on_press(press)
}

/// A 1 px hairline with room around it: `x` at the sides, `y` above and below.
pub fn divider(s: Scheme, x: f32, y: f32) -> View {
    kestrel_ui::el()
        .w_full()
        .padding(x, y)
        .child(kestrel_ui::el().w_full().h(1.0).fill(rgba(s.line)))
}

/// A slider `width` × `height`: a pill track and a pill fill that is the track's
/// height at 0 and its width at 1; pressing or dragging sets the value through `change`.
pub fn slider(
    value: f32,
    width: f32,
    height: f32,
    (track, fill): (crate::theme::Color, crate::theme::Color),
    change: impl Fn(&mut Outbox, f32) + 'static,
) -> View {
    let v = value.clamp(0.0, 1.0);
    // One change, shared by the pointer's and the keys' handlers.
    let change = std::rc::Rc::new(change);
    kestrel_ui::el()
        .size(width, height)
        .radius(height / 2.0)
        .fill(rgba(track))
        .child(
            kestrel_ui::el()
                .size(height + (width - height) * v, height)
                .radius(height / 2.0)
                .fill(rgba(fill)),
        )
        // The keyboard on it: a lighter track, as a button's tone when the keyboard is on it.
        .focus_fill(rgba(track.scale_alpha(2.0)))
        // The pointer's place along the track as a value, the fill's end under it; the keys
        // step it from where it is.
        .on_drag({
            let change = change.clone();
            move |o, f| {
                let at = (f * width - height / 2.0) / (width - height).max(1.0);
                change(o, at.clamp(0.0, 1.0));
            }
        })
        .on_adjust(move |o, step| change(o, (v + step).clamp(0.0, 1.0)))
}

/// A key as a small cap.
pub fn keycap(s: Scheme, k: impl Into<String>) -> View {
    kestrel_ui::el()
        .padding(crate::theme::tok::S, crate::theme::tok::XXS)
        .radius(5.0)
        .fill(rgba(s.raised_hi))
        .child(label(k, crate::theme::text::CAPTION, s.ink))
}

/// How a scrolled list moves to where a wheel notch or the keys put it (`El::glide`: a
/// touchpad and a dragged bar move it 1:1): critically damped, so a fast wheel reads as one
/// glide and it stops where it is going, never past it and back.
pub fn scroll_motion() -> Motion {
    crate::motion::tuning()
        .spring(crate::theme::tok::SPRING_SCROLL)
        .map_or(Motion::EaseOut(std::time::Duration::ZERO), Motion::spring)
}

/// How a swiped card let go flies out or comes back (`El::swipe_motion`): a gesture with
/// momentum, so the one place a settle past the mark belongs.
pub fn swipe_motion() -> Motion {
    crate::motion::tuning()
        .spring(crate::theme::tok::SPRING_SNAP)
        .map_or(Motion::EaseOut(std::time::Duration::ZERO), Motion::spring)
}

/// Text wrapped at `width` (between words, or inside a word too long for a line), its lines
/// `leading` × its size apart.
pub fn paragraph(
    s: impl Into<String>,
    px: f32,
    color: crate::theme::Color,
    width: f32,
    leading: f32,
) -> View {
    text(
        crate::theme::text::run(s, px, crate::theme::MEDIUM).wrapped(width, leading),
        rgba(color),
    )
}

/// The one search field: a 44 px capsule with the search icon and the
/// text; `change` gets each new text, `submit` is Enter.
pub fn search_field(
    s: Scheme,
    hint: &str,
    value: &str,
    change: impl Fn(&mut Outbox, String) + 'static,
    submit: Option<Message>,
) -> View {
    use crate::theme::{text as type_, tok};
    let mut field = kestrel_ui::field(
        value,
        type_::run("", type_::HEADING, crate::theme::MEDIUM),
        hint,
        kestrel_ui::FieldLook {
            text: rgba(s.ink),
            placeholder: rgba(s.ink_faint),
            caret: rgba(s.ink),
            selection: rgba(s.accent.scale_alpha(tok::SELECTION * s.opacity)),
        },
        change,
    );
    if let Some(m) = submit {
        field = field.on_submit(send(m));
    }
    // The field sits in a column (its padding's box), which stretches it across; growing
    // there would grow its height from nothing (the text sat under the capsule's middle).
    kestrel_ui::row()
        .w_full()
        .h(44.0)
        .padding(tok::L, tok::NONE)
        .gap(tok::XS)
        .center_cross()
        .radius(22.0)
        .fill(quiet(s))
        .border(1.0, quiet(s))
        .child(icon(Icon::Search, tok::ICON_M, s.ink_dim))
        .child(
            kestrel_ui::el()
                .grow()
                .padding(tok::L, tok::NONE)
                .child(field),
        )
}

/// A quick-settings tile: its round icon (a press toggles), title and status; a
/// press elsewhere opens its details (or toggles, without).
pub fn tile(s: Scheme, t: crate::ui::Tile<Message>) -> View {
    use crate::theme::{text as type_, tok};
    use crate::ui::{TILE_H, TILE_INSET, TILE_W, fit};
    const DOT: f32 = 38.0;
    let text_w = TILE_W - 10.0 - DOT - 12.0 - 12.0;
    // The circle: the accent's state layer when on; off, an icon's circle on a tonal card
    // (FILL_STRONG) with the state layer over it.
    let ink = |a: f32| s.ink.scale_alpha(a * s.opacity);
    let (dot_bg, dot_hover, dot_press, dot_fg) = if t.on {
        let (rest, hover, press) = Kind::Primary.tones(s);
        (rest, hover, press, s.on_accent)
    } else {
        (
            ink(tok::FILL_STRONG),
            ink(tok::FILL_STRONG + tok::HOVER),
            ink(tok::FILL_STRONG + tok::PRESS),
            s.ink,
        )
    };
    let circle = kestrel_ui::el()
        .size(DOT, DOT)
        .center()
        .radius(DOT / 2.0)
        .fill(rgba(dot_bg))
        .hover_fill(rgba(dot_hover))
        .press_fill(rgba(dot_press))
        .focus_fill(rgba(dot_press))
        .child(icon(t.icon, tok::ICON_M, dot_fg))
        .on_press(send(t.press.clone()));
    // The card: the kit's tonal control.
    let (tile_rest, tile_hover, tile_press) = Kind::Tonal.tones(s);
    let words = kestrel_ui::col()
        .grow()
        .gap(1.0)
        .child(label_w(
            fit(&t.title, type_::BODY, text_w),
            type_::BODY,
            s.ink,
            crate::theme::MEDIUM,
        ))
        .child(label(
            fit(&t.status, type_::CAPTION, text_w),
            type_::CAPTION,
            if t.on { s.ink } else { s.ink_dim },
        ));
    kestrel_ui::row()
        .grow()
        .h(TILE_H)
        .pad(TILE_INSET, 0.0, 12.0, 0.0)
        .gap(12.0)
        .center_cross()
        .radius(TILE_H / 2.0)
        .fill(rgba(tile_rest))
        .hover_fill(rgba(tile_hover))
        .press_fill(rgba(tile_press))
        .focus_fill(rgba(tile_press))
        .child(circle)
        .child(words)
        .on_press(send(t.details.unwrap_or(t.press)))
}

/// A list row: leading, title (the accent when selected) with an optional
/// line under it, trailing; no box behind it, the pointer lifts it faintly.
pub fn list_row(
    s: Scheme,
    leading: View,
    title: impl Into<String>,
    subtitle: Option<String>,
    trailing: View,
    selected: bool,
    press: Option<Message>,
) -> View {
    use crate::theme::{text as type_, tok};
    let mut texts = kestrel_ui::col().grow().gap(1.0).child(label(
        title,
        type_::BODY,
        if selected { s.accent } else { s.ink },
    ));
    if let Some(sub) = subtitle {
        texts = texts.child(label(sub, type_::CAPTION, s.ink_dim));
    }
    let r = kestrel_ui::row()
        .w_full()
        .h(44.0)
        .padding(12.0, tok::NONE)
        .gap(12.0)
        .center_cross()
        .radius(tok::R_ROW())
        .fill([0.0; 4])
        .hover_fill(rgba(s.hover()))
        .press_fill(rgba(s.raised_press))
        .focus_fill(rgba(s.raised_press))
        .child(leading)
        .child(texts)
        .child(trailing);
    match press {
        Some(m) => r.on_press(send(m)),
        None => r,
    }
}

/// A sub-page header: back, the title, an optional trailing control.
pub fn subpage_header(s: Scheme, title: impl Into<String>, back: Message, trailing: View) -> View {
    use crate::theme::{text as type_, tok};
    kestrel_ui::row()
        .w_full()
        .h(tok::BAR_ITEM + 4.0)
        .gap(8.0)
        .center_cross()
        .child(icon_button(s, Icon::ArrowLeft, send(back)))
        .child(kestrel_ui::el().grow().child(label_w(
            title,
            type_::BODY,
            s.ink,
            crate::theme::SEMIBOLD,
        )))
        .child(trailing)
}

/// The kit's plain text field: a quiet capsule; `secret` shows dots; `submit` is Enter; `focus` takes the keyboard on arrival.
pub fn input(
    s: Scheme,
    hint: &str,
    value: &str,
    secret: bool,
    change: impl Fn(&mut Outbox, String) + 'static,
    submit: Option<Message>,
    focus: bool,
) -> View {
    use crate::theme::{text as type_, tok};
    let look = kestrel_ui::FieldLook {
        text: rgba(s.ink),
        placeholder: rgba(s.ink_faint),
        caret: rgba(s.ink),
        selection: rgba(s.accent.scale_alpha(tok::SELECTION * s.opacity)),
    };
    let run = type_::run("", type_::BODY, crate::theme::MEDIUM);
    let mut f = if secret {
        kestrel_ui::secret_field(value, run, hint, look, change)
    } else {
        kestrel_ui::field(value, run, hint, look, change)
    }
    .grow();
    if let Some(m) = submit {
        f = f.on_submit(send(m));
    }
    if focus {
        f = f.focus_on_arrival();
    }
    kestrel_ui::row()
        .w_full()
        .padding(tok::L, tok::M)
        .center_cross()
        .radius(22.0)
        .fill(quiet(s))
        .border(1.0, quiet(s))
        .child(f)
}

/// A field's fill and its edge: the state layer's tonal ink.
fn quiet(s: Scheme) -> [f32; 4] {
    rgba(s.ink.scale_alpha(crate::theme::tok::TONAL * s.opacity))
}

/// The fields' quiet capsule (`input`, `search_field`), `h` tall: a row to put a field in.
pub fn field_capsule(s: Scheme, h: f32) -> View {
    kestrel_ui::row()
        .w_full()
        .h(h)
        .center_cross()
        .radius(crate::theme::tok::FULL)
        .fill(quiet(s))
        .border(1.0, quiet(s))
}
