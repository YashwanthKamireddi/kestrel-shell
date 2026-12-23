//! What a shell surface shows, as the renderer takes it (`render`): a card (a panel's box, its
//! corners, material and shadow, `shell::hang::card`) and a still picture (the wallpaper, the
//! frame's strips, `shell::frame`). Data only: the shell's drawing makes them, the renderer
//! draws them.

use kestrel_scene::Rect;
use kestrel_scene::tiny_skia::Pixmap;

/// Where a card is on its surface (`App::panel_card`): the panel's own box, its corners, its
/// fill and whether the compositor blurs behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Card {
    pub rect: Rect,
    pub radius: f32,
    pub fill: [f32; 4],
    pub blur: bool,
    /// Closed: hidden at once (the surface goes, or is kept for the next panel).
    pub closing: bool,
    /// Its shadow, for a shell surface lifted over apps (`theme::material`); none: flat.
    pub lift: Option<Lift>,
}

/// A card's shadow (tokens `LIFT_*`): the box that casts it (in the surface's coordinates: the
/// card's sheet), its corners, and how far in from each side it is cast.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Lift {
    pub cast: Rect,
    /// The casting box's corners (top left, top right, bottom right, bottom left): the sheet's
    /// own, square where it joins the bar or the frame. One radius for all four left a sliver
    /// of shadow at each square corner, seen through the glass as a second curve beside the
    /// real one (reports 2026-12-15).
    pub radius: [f32; 4],
    /// How far in from each side (top, right, bottom, left) the shadow is cast: a side joined
    /// to the bar or the frame casts none there, fading in away from it.
    pub inset: [f32; 4],
}

/// What a still surface shows: its picture (None: nothing) and where the compositor blurs
/// behind it (the frame's strips: the band's glass on the frosted material, nothing on black);
/// None for a surface that never blurs (no blur object is made for it).
pub struct Still<'a> {
    pub picture: Option<std::borrow::Cow<'a, Pixmap>>,
    pub blur: Option<Vec<kestrel_scene::Px>>,
}

impl<'a> Still<'a> {
    /// A picture with nothing blurred behind it (the wallpaper; nothing at all for a surface
    /// that only reserves space or takes clicks).
    pub fn plain(picture: Option<std::borrow::Cow<'a, Pixmap>>) -> Still<'a> {
        Still {
            picture,
            blur: None,
        }
    }
}
