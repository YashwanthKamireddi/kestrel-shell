//! The bar's design language on kestrel's own core: what every module's view is drawn from
//! (the bar's one button height, shape and states, the pills' look, opening a panel under the
//! button pressed), and what the module files share.

pub use super::Model;
pub use super::Screen;
pub use crate::panels::Message;
pub use crate::panels::registry::Route;
pub use crate::panels::{PanelKind, desk};
pub use crate::theme::{self, Scheme, tok};
pub use crate::ui::Icon;
pub use crate::ui::core::{Outbox, View, icon, rgba};
pub use kestrel_ui::{el, row};

/// A pill's height: the bar less 3 px above and below.
pub const PILL_H: f32 = tok::BAR - 6.0;

/// The bar's button states (`Control::bar`): none at all, frosted or black (no film, no boxes,
/// design call 2026-11-13). On black the items sat dimmed to 84 % until aimed at: every figure
/// and glyph read dull (the user's report 2026-12-03, "I don't want any dullness"); now they are at
/// full strength always, and how strong each reads is its attention level's ink (`Level`).
/// Every bar button takes the pointer up to the screen's top edge (`El::reach_top`, U11) and
/// the whole band's height, and halfway across the `Tight` gap to its neighbours
/// (`El::reach_sides`): no press between two items lands on nothing.
pub fn states(_s: Scheme, body: View, _active: bool) -> View {
    body.reach_top()
        .reach_sides(crate::theme::Space::Tight.px() / 2.0)
}

/// What a bar item has to say now (DESIGN-v2 §3, attention levels), declared by its module
/// from its state (`modules::Info::level`): the bar draws only what is above `Hidden`, so a
/// quiet machine has a quiet bar (Omarchy's Waybar hides a module with nothing to say;
/// macOS's menu bar shows Bluetooth only when asked).
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Level {
    /// Normal, nothing to know: not drawn (Bluetooth on with nothing connected, no updates,
    /// no port open, no container up).
    Hidden,
    /// Always useful at a glance, read without being looked for: full `ink` (the network, the
    /// battery, the volume, the power button), as macOS's and Windows' status icons are; it was
    /// `ink_dim` until the user's review 2026-12-24 ("why do these look dull?").
    Ambient,
    /// Changed and worth knowing: full `ink` (a device connected, a dev server up, the
    /// network gone, the sound muted).
    Notable,
    /// Asks for an action: full `ink` and a count; its place is the island
    /// (`app::attention`), and the accent stays for "on" (DESIGN-v2 §11, B1).
    NeedsYou,
}

impl Level {
    /// The ink a module's words, figures and plain glyphs are drawn in at this level
    /// (`ui::text`, `ui::figures`, `ui::icon`): `Primary` for everything drawn. A change still
    /// shows by its own glyph (muted, disconnected, a battery running out) and in the island.
    pub fn text(self) -> crate::theme::Ink {
        match self {
            Level::Hidden => crate::theme::Ink::Secondary,
            Level::Ambient | Level::Notable | Level::NeedsYou => crate::theme::Ink::Primary,
        }
    }
}

/// A module that always has something to show (the workspaces, the power button): ambient.
pub fn ambient(_bar: &Model<'_>, _o: &Screen<'_>) -> Level {
    Level::Ambient
}

/// A bar button holding `content` (`modules::chip`): the bar's one height, padding and shape.
pub fn chip(s: Scheme, content: View, active: bool) -> View {
    states(
        s,
        row()
            .h(tok::BAR_ITEM)
            .padding(tok::L, 0.0)
            .center_cross()
            .radius(tok::FULL)
            .child(content),
        active,
    )
}

/// A round bar button holding `content` (`glyph_chip`).
pub fn round(s: Scheme, content: View, active: bool) -> View {
    states(
        s,
        el().size(tok::BAR_ITEM, tok::BAR_ITEM)
            .center()
            .radius(tok::FULL)
            .child(content),
        active,
    )
}

/// A round bar button holding glyph `i` beside the bar's body text (DESIGN-SYSTEM §5: 16), in
/// `ink`.
pub fn glyph_chip(s: Scheme, i: Icon, ink: crate::theme::Ink, active: bool) -> View {
    round(
        s,
        crate::ui::icon(s, i, crate::theme::Role::Body, ink),
        active,
    )
}

/// Glyph `i` as a mark in a state's colour (a battery running out, a microphone in use, a
/// reading too high), sized as the bar's body text's glyphs. Marks only: words beside it stay in
/// ink (DESIGN-SYSTEM §3.4), so the meaning never rests on colour alone.
pub fn tinted(i: Icon, color: crate::theme::Color) -> View {
    icon(i, crate::theme::Role::Body.icon(), color)
}

/// A bar button led by a glyph (the bell with its count, the privacy item): its ends have the
/// air its glyph has above and below, so a lone glyph is a circle and more is a capsule, one
/// element in every state (a button made anew when a count came lost its hover).
pub fn capsule(s: Scheme, content: View, active: bool) -> View {
    let air = (tok::BAR_ITEM - crate::theme::Role::Body.icon()) / 2.0;
    states(
        s,
        row()
            .h(tok::BAR_ITEM)
            .min_w(tok::BAR_ITEM)
            .padding(air, 0.0)
            .center()
            .radius(tok::FULL)
            .child(content),
        active,
    )
}

/// The one press of a bar item that opens something: where it leads (its module's
/// `Info::opens`, or its part's), toggled under the item pressed (its box is the outbox's
/// `at`).
pub fn opens(route: Route, out: kestrel_runtime::OutputId) -> impl Fn(&mut Outbox) + 'static {
    move |b: &mut Outbox| b.messages.push(Message::Open(route, out, b.at))
}

pub fn send(m: Message) -> impl Fn(&mut Outbox) + 'static {
    crate::ui::core::send(m)
}

/// A wheel as the kit's controls read it: lines, or touchpad pixels at 40 a line.
pub fn lines(w: kestrel_ui::Wheel) -> f32 {
    match w {
        kestrel_ui::Wheel::Lines(y) => y,
        kestrel_ui::Wheel::Pixels(y) => y / 40.0,
    }
}

/// A floating pill's look, the shell's material (`theme::material::shell`): frosted, the
/// compositor's blur under its tint with a faint rim; on black, the bar's black.
pub fn frost(s: Scheme, e: View, radius: f32) -> View {
    let e = e.radius(radius);
    let g = crate::theme::material::shell(s);
    if g.blur {
        e.blur()
            .fill(rgba(g.fill))
            .border(1.0, rgba(s.ink.scale_alpha(tok::FILL)))
    } else {
        e.fill(rgba(g.fill))
    }
}

/// A player's cover at `size` (`media::art_plain`): the picture, or a music note on a raised
/// square when there is none; `dim` its opacity (paused: half).
pub fn art(
    s: Scheme,
    p: &crate::services::mpris::Player,
    size: f32,
    radius: f32,
    dim: f32,
) -> View {
    // Square pixels, rounded by the scene as it draws (its 8 x 8 samples per pixel give a
    // smoother edge than a round mask baked into the picture at one sample).
    let pic = crate::panels::media::art_pixmap(p, size, 0.0);
    crate::ui::cover(s, pic, size, radius).opacity(dim)
}

/// The weather's glyph for the bar, in ink: the one picture of the sky everywhere.
pub fn weather_glyph(w: &crate::services::web::Weather, s: Scheme) -> View {
    icon(crate::ui::weather_icon(w), tok::ICON, s.ink)
}
