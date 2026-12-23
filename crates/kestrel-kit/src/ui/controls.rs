//! The kit's standalone controls (DESIGN-SYSTEM §4, §6, §13): a button, a segmented control
//! and the one dialog foot. Every dialog, tool strip and editor builds its buttons from these,
//! so a Cancel is the same quiet button everywhere and stands on the left of the one primary
//! (Share had none; Files' was Ghost, Open with's Tonal).

// The kit is where the core's own measures are made (clippy.toml).
#![allow(clippy::disallowed_methods)]

use crate::theme::{Height, Ink, Machine, Role, Scheme, Space, tok};
use crate::ui::control::Kind;
use crate::ui::core::{View, kind, rgba, send};
use crate::ui::{Icon, Kit, Shape};

/// What one choice of a segmented control shows.
pub enum Seg<M> {
    /// Its words.
    Words(String),
    /// A glyph alone, in a square (a tool whose glyph is its name: the markup's pen).
    Glyph(Icon),
    /// A glyph and its words.
    Both(Icon, String),
    /// A mark drawn by its caller, in a square (a colour's swatch, a line's width).
    Mark(Box<View<M>>),
}

/// Two to seven choices, one chosen, each `h` tall: a segmented control (macOS's, GNOME's
/// linked buttons). The chosen one is `Kind::Chosen`'s fill, never the accent (DESIGN.md
/// principle 2), its words and glyph `Primary`, the others' `Secondary`; the group has the
/// outline a quiet control has, its corners by its height.
pub fn segments<M: Clone + 'static>(
    s: Scheme,
    h: Height,
    items: Vec<(Seg<M>, bool, M)>,
) -> View<M> {
    crate::ui::row(Space::None)
        .tall(h)
        .center_cross()
        .shaped(Shape::Sized(h))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .children(items.into_iter().enumerate().map(|(i, (seg, on, m))| {
            let ink = if on { Ink::Primary } else { Ink::Secondary };
            let base = crate::ui::row(Space::Tight)
                .key(format!("seg-{i}"))
                .tall(h)
                .center()
                .shaped(Shape::Sized(h));
            let square = |b: View<M>| b.w(h.px());
            let e = match seg {
                Seg::Words(w) => base
                    .inset(Space::Related, Space::None)
                    .child(crate::ui::text(s, w, Role::Body, ink)),
                Seg::Glyph(g) => square(base).child(crate::ui::icon(s, g, Role::Body, ink)),
                Seg::Both(g, w) => base
                    .inset(Space::Related, Space::None)
                    .child(crate::ui::icon(s, g, Role::Body, ink))
                    .child(crate::ui::text(s, w, Role::Body, ink)),
                Seg::Mark(v) => square(base).child(*v),
            };
            kind(e, s, if on { Kind::Chosen } else { Kind::Ghost }).on_press(send(m))
        }))
}

/// A button, `Control` tall (a dialog's, a strip's): `button_at`'s.
pub fn button<M: Clone + 'static>(
    s: Scheme,
    words: &str,
    k: Kind,
    key: Option<&str>,
    ready: bool,
    press: M,
) -> View<M> {
    button_at(s, Height::Control, words, k, key, ready.then_some(press))
}

/// A button `h` tall with its corners by its height: its words in `Body` (the primary's
/// `BodyStrong` on the accent), and the key that presses it beside them when it has one (Esc,
/// ↵). A quiet kind has the outline that makes it read as a button at rest. Without a press,
/// its disabled look. The one word button: Settings, the Desk's pages, the notifications'
/// cards and their list each drew their own, one without an outline, one in secondary ink
/// (CONSISTENCY-2026-12-16 C1).
pub fn button_at<M: Clone + 'static>(
    s: Scheme,
    h: Height,
    words: &str,
    k: Kind,
    key: Option<&str>,
    press: Option<M>,
) -> View<M> {
    let ready = press.is_some();
    let filled = matches!(k, Kind::Primary | Kind::Danger);
    let (role, ink) = match (ready, filled) {
        (false, _) => (Role::Body, Ink::Disabled),
        (true, true) => (Role::BodyStrong, Ink::OnAccent),
        (true, false) => (Role::Body, Ink::Primary),
    };
    let key_ink = match (ready, filled) {
        (false, _) => Ink::Disabled,
        (true, true) => Ink::OnAccent,
        (true, false) => Ink::Tertiary,
    };
    let e = crate::ui::row(Space::Related)
        .key(words.to_lowercase())
        .tall(h)
        .inset(Space::Inset, Space::None)
        .center_cross()
        .shaped(Shape::Sized(h))
        .child(crate::ui::text(s, words, role, ink))
        .children(key.map(|key| crate::ui::machine(s, key, Machine::Caption, key_ink)));
    let Some(press) = press else {
        return e.fill(rgba(s.ink.scale_alpha(crate::ui::DISABLED_FILL)));
    };
    let e = match k {
        Kind::Primary | Kind::Danger | Kind::Tonal | Kind::Chosen => kind(e, s, k),
        _ => kind(e, s, Kind::Ghost).border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE))),
    };
    e.on_press(send(press))
}

/// A dialog's Cancel: the quiet button, with Esc (which closes every panel, so it does the
/// same).
pub fn cancel<M: Clone + 'static>(s: Scheme, words: &str, press: M) -> View<M> {
    button(s, words, Kind::Ghost, Some("Esc"), true, press)
}

/// A dialog's one primary: the accent, with ↵ when Enter does it.
pub fn primary<M: Clone + 'static>(
    s: Scheme,
    words: &str,
    enter: bool,
    ready: bool,
    press: M,
) -> View<M> {
    button(
        s,
        words,
        Kind::Primary,
        enter.then_some("\u{21b5}"),
        ready,
        press,
    )
}

/// One dialog foot (DESIGN-SYSTEM §7, §13): what leads it (a size, the secondary actions) at
/// the start; Cancel, then the one primary, at the trailing end, as macOS's and GNOME's
/// dialogs set them.
pub fn foot<M: 'static>(
    lead: Vec<View<M>>,
    cancel: Option<View<M>>,
    primary: Option<View<M>>,
) -> View<M> {
    crate::ui::row(Space::Related)
        .key("foot")
        .w_full()
        .center_cross()
        .children(lead)
        .child(kestrel_ui::el().grow())
        .children(cancel)
        .children(primary)
}

/// A square quiet button holding one glyph (back, forward, open, copy, eject), `h` tall, its
/// corners by its height; without a press, its glyph in the disabled ink and nothing to press.
pub fn glyph_button<M: Clone + 'static>(
    s: Scheme,
    i: Icon,
    h: Height,
    press: Option<M>,
) -> View<M> {
    let ink = if press.is_some() {
        Ink::Primary
    } else {
        Ink::Disabled
    };
    let b = crate::ui::row(Space::None)
        .tall(h)
        .w(h.px())
        .center()
        .shaped(Shape::Sized(h))
        .child(crate::ui::icon(s, i, Role::Body, ink));
    match press {
        Some(m) => kind(b, s, Kind::Ghost).on_press(send(m)),
        None => b,
    }
}
