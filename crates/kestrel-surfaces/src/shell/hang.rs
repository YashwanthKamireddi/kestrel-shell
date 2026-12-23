//! What hangs from the bar, in one rule (DESIGN-v2 §2.3, §12 rule 2: a surface opens attached
//! to what opened it, never at a fixed corner). Every panel hung from a bar item (the power
//! menu, the system pop-up, the tray, privacy, ports, containers, the Desk from any of its
//! items), a panel opened by a key from its own place (the Desk at the bar's right end, the
//! others at their item or the bar's middle), the island's banner and its card:
//!
//! - **Full style: joined.** The sheet stands on the band at its item's x, square at the top,
//!   with the frame's concave corners (its inner radius) where it leaves the band, and no edge
//!   of its own: one shape with the bar and the frame, in their one material (black, or the
//!   glass tint over the compositor's blur). Near the screen's side it is the frame's side
//!   widened: flush with the frame, the window area's corner turning under it. Its free
//!   bottom corners are a sheet's.
//! - **Floating styles (bubbles):** a sheet at the bubbles' gap under the bubble it came from,
//!   centred under it and kept at the bubbles' margin from the screen's sides; its hairline
//!   edge drawn here, its material the card's.
//!
//! Either way it is the shell over the apps (`theme::material`), its shadow below (`lift`).
//! Joined, the shadow alone sets it apart: the bar and the frame it is one shape with carry no
//! edge, so a light edge on the sheet alone started at the band's corners and stopped at the
//! frame (and ran straight past the window area's corner turning at its floor), two stray
//! lines down its sides (a report 2026-12-15). Floating, it is a thing of its own, outlined.
//!
//! The geometry (`place`) is the one source for the surface's box, its input, its card and
//! its view, and for which of the frame's own corners it covers (`Hang::covers`).

#![deny(clippy::disallowed_methods)]

use crate::config::Frame;
use crate::theme::{Scheme, Surface, tok};
use crate::ui::core::{View, rgba};
use kestrel_scene::{Corner, Rect};
use kestrel_ui::{col, el};

/// A hung sheet's side: free on the band (a concave corner above where it leaves the band, a
/// sheet's corner below), or against the frame's side (the window area's corner turns under it).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Free,
    Frame,
}

/// How a sheet joins the bar and the frame (full style).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Join {
    /// The frame's inner radius: its concave corners'.
    pub r: f32,
    pub left: Side,
    pub right: Side,
    /// It reaches the frame's bottom (taller would not fit): its bottom is the frame's.
    pub floor: bool,
    /// The frame's thickness: beside a side it shares with the frame and under its floor, the
    /// sheet draws the frame's strip itself, one shape with it (`view`); the frame's own strips
    /// leave that stretch out (`Covers`). Two surfaces side by side are blurred apart, and a
    /// line showed where the sheet met the frame (a report 2026-12-16).
    pub edge: f32,
}

/// Where a hung sheet stands: its box on the screen, and how it joins (None: floating).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hang {
    pub x: f32,
    pub top: f32,
    pub w: f32,
    pub h: f32,
    pub join: Option<Join>,
}

/// What of the frame a hung sheet draws itself (`Join::edge`): the frame leaves it out while
/// the sheet shows (on the glass two fills make a darker line). Its corners: top left and right
/// under the band, bottom left and right over the frame's bottom; the left and right strips
/// down to `left_to` / `right_to` (screen px from the top, 0: none); the bottom strip across
/// `bottom` (screen px, empty: none).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Covers {
    pub top_left: bool,
    pub top_right: bool,
    pub bottom_left: bool,
    pub bottom_right: bool,
    pub left_to: u32,
    pub right_to: u32,
    pub bottom: (u32, u32),
}

/// The screen frame in effect: none in game mode (a game gets every pixel) and none with the
/// floating styles (nothing is drawn around the screen).
pub fn frame(config: &crate::config::Config, game_mode: bool) -> Frame {
    if game_mode || config.bar.style.floating() {
        Frame {
            thickness: 0.0,
            radius: 0.0,
        }
    } else {
        config.frame()
    }
}

/// The floating sheets' top: the bubbles' gap under the bar.
fn floating_top() -> f32 {
    tok::BAR + crate::ui::shape::FLOAT_GAP
}

/// How far a hung sheet keeps from the screen's sides: flush with the frame (joined), or the
/// bubbles' margin.
fn edge(floating: bool, frame: Frame) -> f32 {
    if floating {
        crate::shell::bar::PILL_MARGIN
    } else {
        frame.thickness
    }
}

/// The tallest a hung sheet may be on a screen `screen_h` tall: down to the frame (joined), or
/// to the bubbles' margin.
pub fn room(floating: bool, frame: Frame, screen_h: f32) -> f32 {
    if floating {
        (screen_h - floating_top() - edge(true, frame)).max(1.0)
    } else {
        (screen_h - tok::BAR - frame.thickness).max(1.0)
    }
}

/// The widest a hung sheet may be on a screen `screen_w` wide: between the frame's sides
/// (joined), or the bubbles' margins.
pub fn breadth(floating: bool, frame: Frame, screen_w: f32) -> f32 {
    (screen_w - 2.0 * edge(floating, frame)).max(1.0)
}

/// Where a sheet `w` × `h` hangs under the bar item `item` (its left edge and width on the
/// screen: in the floating styles the bubble round the button, `App::item_of`) on a screen
/// `screen` big, with the bar floating or not and the frame in effect (`App::frame`: none in
/// game mode). Joined: centred on the item, held against the side when it would come near it
/// (no sliver of wallpaper between it and the frame, and a joined sheet's corner never meets
/// the band's). Floating: lined up with the bubble's edge nearer its side of the screen
/// (centred under a bubble across the middle), kept on screen. Never taller than `room`.
pub fn place(
    floating: bool,
    frame: Frame,
    screen: kestrel_runtime::Size,
    item: (f32, f32),
    w: f32,
    h: f32,
) -> Hang {
    let e = edge(floating, frame);
    let w = w.min(breadth(floating, frame, screen.width));
    let room = room(floating, frame, screen.height);
    let h = h.min(room).max(1.0);
    let (start, wide) = item;
    if floating {
        // Centred under what opened it, then kept on screen: an item near a side comes out
        // against that side, one in the middle sits under itself (aligning to the item's far
        // edge put Weather's sheet under the clock beside it: a report 2026-12-15).
        let x = start + wide / 2.0 - w / 2.0;
        return Hang {
            x: x.round().clamp(e, (screen.width - e - w).max(e)),
            top: floating_top(),
            w,
            h,
            join: None,
        };
    }
    let r = frame.radius;
    // Near a side it joins it: closer than its own corner and the band's corner beside it.
    let near = e + (2.0 * r + tok::JOIN).max(tok::JOIN + SIDE_BAND);
    let x = (start + wide / 2.0 - w / 2.0).round();
    let (x, left, right) = if x < near {
        (e, Side::Frame, Side::Free)
    } else if x + w > screen.width - near {
        (screen.width - e - w, Side::Free, Side::Frame)
    } else {
        (x, Side::Free, Side::Free)
    };
    Hang {
        x,
        top: tok::BAR,
        w,
        h,
        join: Some(Join {
            r,
            left,
            right,
            floor: h >= room - r,
            edge: frame.thickness,
        }),
    }
    .floored(room)
}

/// How close to a side a sheet joins it, past a join's width (as before the join: `JOIN + 24`
/// from the side).
const SIDE_BAND: f32 = 24.0;

/// Where what hangs from the island (a notification's banner, its flash's card), `w` × `h`,
/// stands: under the island at the screen's middle, as any sheet hangs under its item (joined,
/// on the band; floating, at the bubbles' gap under it). It never lies over the bar, so nothing
/// in the bar hides or moves while it shows and it comes and goes in one frame (DESIGN-v2 §12
/// rule 5: laid over the floating island, the island and its neighbours left the bar a frame
/// before the card's own surface first drew, a flicker).
pub fn from_island(
    floating: bool,
    frame: Frame,
    screen: kestrel_runtime::Size,
    w: f32,
    h: f32,
) -> Hang {
    place(floating, frame, screen, (screen.width / 2.0, 0.0), w, h)
}

impl Hang {
    /// A joined sheet that reaches near the frame's bottom goes all the way (a sliver of window
    /// area under it, too short for its corners, would read as a gap).
    fn floored(mut self, room: f32) -> Hang {
        if let Some(j) = self.join
            && j.floor
        {
            self.h = room;
        }
        self
    }

    /// The box its surface's card takes, in screen coordinates: the sheet, and the concave
    /// corners beside and under it (joined).
    pub fn outer(&self) -> Rect {
        let Some(j) = self.join else {
            return Rect::new(self.x, self.top, self.w, self.h);
        };
        // Beside it: a concave corner where it leaves the band, or the frame's strip it draws.
        let side = |s: Side| if s == Side::Free { j.r } else { j.edge };
        let (l, rr) = (side(j.left), side(j.right));
        Rect::new(
            self.x - l,
            self.top,
            self.w + l + rr,
            self.h + self.under(j),
        )
    }

    /// How far its card reaches under the sheet: the window area's corner turning under it
    /// beside the frame (`r`), or the frame's bottom strip under its floor.
    fn under(&self, j: Join) -> f32 {
        if j.floor {
            j.edge
        } else if j.left == Side::Frame || j.right == Side::Frame {
            j.r
        } else {
            0.0
        }
    }

    /// The frame's own corners it lies over (joined only).
    pub fn covers(&self) -> Covers {
        let Some(j) = self.join else {
            return Covers::default();
        };
        let (l, r) = (j.left == Side::Frame, j.right == Side::Frame);
        let o = self.outer();
        let down = (o.y + o.h).ceil() as u32;
        Covers {
            top_left: l,
            top_right: r,
            bottom_left: l && j.floor,
            bottom_right: r && j.floor,
            left_to: if l { down } else { 0 },
            right_to: if r { down } else { 0 },
            bottom: if j.floor {
                (o.x.floor() as u32, (o.x + o.w).ceil() as u32)
            } else {
                (0, 0)
            },
        }
    }

    /// Where the sheet is in its card (`outer`): its left edge.
    fn inner_x(&self) -> f32 {
        self.x - self.outer().x
    }
}

/// The card under a hung sheet's view (`render::Card`), in its surface's coordinates (the
/// surface's top left corner at (`x0`, `y0`) on the screen): joined, clear (the view draws the
/// material and the corners, `view`); floating, the sheet's material and corners. Lifted:
/// its sheet casts its shadow (`lift`).
pub fn card(h: &Hang, x0: f32, y0: f32, look: ([f32; 4], bool)) -> crate::shell::surface::Card {
    let o = h.outer();
    let rect = Rect::new(o.x - x0, o.y - y0, o.w, o.h);
    let lift = Some(lift(h, x0, y0));
    match h.join {
        Some(_) => crate::shell::surface::Card {
            rect,
            radius: tok::NONE,
            fill: [0.0; 4],
            blur: false,
            closing: false,
            lift,
        },
        None => crate::shell::surface::Card {
            rect,
            radius: Surface::Sheet.radius(),
            fill: look.0,
            blur: look.1,
            closing: false,
            lift,
        },
    }
}

/// A hung sheet's own corners (top left, top right, bottom right, bottom left): floating, a
/// sheet's all round; joined, square at the band, and at the bottom round only where it is
/// free of the frame and above its floor. One source for its shape and its shadow's.
fn corners(h: &Hang) -> [f32; 4] {
    let r = Surface::Sheet.radius();
    let Some(j) = h.join else {
        return [r; 4];
    };
    let round = |side: Side| {
        if side == Side::Free && !j.floor {
            r
        } else {
            0.0
        }
    };
    [0.0, 0.0, round(j.right), round(j.left)]
}

/// A hung sheet's shadow: cast by the sheet in its own shape (`corners`). Joined, it casts none
/// where it is one shape with the bar or the frame: drawn in from the band, from a side it
/// shares with the frame and from the frame's floor (`Lift::inset`), it fades in away from
/// them, so the glass of the concave corners there is never darkened and no straight line
/// cuts it (a room cut at the corners' foot left a step in the shadow beside each join:
/// reports 2026-12-15).
fn lift(h: &Hang, x0: f32, y0: f32) -> crate::shell::surface::Lift {
    let cast = Rect::new(h.x - x0, h.top - y0, h.w, h.h);
    let inset = match h.join {
        None => [0.0; 4],
        Some(j) => {
            // Past a join's corner and the blur's reach (about 2.5 sigma; sigma is half the
            // blur), less or more the fall that moves the shadow down.
            let fade = j.r + 1.25 * tok::LIFT_BLUR;
            let side = |s: Side| if s == Side::Frame { fade } else { 0.0 };
            let floor = if j.floor { fade + tok::LIFT_FALL } else { 0.0 };
            [
                (fade - tok::LIFT_FALL).max(0.0),
                side(j.right),
                floor,
                side(j.left),
            ]
        }
    };
    crate::shell::surface::Lift {
        cast,
        radius: corners(h),
        inset,
    }
}

/// `body` hung on the bar's own surface (docs/design/CHROME-2026-12-16.md): its sheet and joins
/// (`view`) with its shadow under them (`lift`), at its place on the screen; one shape with the
/// bar, blurred with it in one pass.
#[expect(
    clippy::disallowed_methods,
    reason = "a hung sheet's box is its place's (`place`), its shadow its lift's"
)]
pub fn on_bar(key: &'static str, s: Scheme, look: ([f32; 4], bool), h: &Hang, body: View) -> View {
    let o = h.outer();
    let l = lift(h, o.x, o.y);
    let [tl, tr, br, bl] = l.radius;
    let shade = el()
        .layer()
        .key("shade")
        .at(l.cast.x, l.cast.y)
        .size(l.cast.w, l.cast.h)
        .corners(tl, tr, br, bl)
        .fill([0.0; 4])
        .shadow(tok::LIFT_BLUR, tok::LIFT_FALL, tok::LIFT_SHADOW)
        .shadow_inset(l.inset);
    // Its own key (the panel, the banner, the island's card): sharing one, two sheets shown at
    // once were matched as one by the commit, and the banner's words drew over the Desk.
    el().layer()
        .key(key)
        .at(o.x, o.y)
        .size(o.w, o.h)
        .child(shade)
        .child(view(s, look, h, body).layer())
}

/// Its input region in its surface (the surface's top left corner at (`x0`, `y0`)): the sheet
/// alone. A press on its corners is a press outside it.
pub fn input(h: &Hang, x0: f32, y0: f32) -> (i32, i32, i32, i32) {
    (
        (h.x - x0).round() as i32,
        (h.top - y0).round() as i32,
        h.w.ceil() as i32,
        h.h.ceil() as i32,
    )
}

/// `body` (what the panel shows, `w` wide) as it hangs: joined, on the sheet in the bar's
/// material (`look`: `App::card_look`) with the frame's corners beside and under it, no edge
/// (one shape with the frame); floating, on the card with the sheet's hairline edge.
#[expect(
    clippy::disallowed_methods,
    reason = "a hung sheet's box is its place's (`place`), the corners the frame's radius"
)]
pub fn view(s: Scheme, look: ([f32; 4], bool), h: &Hang, body: View) -> View {
    let Some(j) = h.join else {
        return col()
            .w(h.w)
            .radius(Surface::Sheet.radius())
            .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
            .child(body);
    };
    let (fill, frosted) = look;
    let glass = |e: View| if frosted { e.blur() } else { e };
    let o = h.outer();
    let sx = h.inner_x();
    let r = j.r;
    let [tl, tr, br, bl] = corners(h);
    let sheet = glass(
        col()
            .size(h.w, h.h)
            .corners(tl, tr, br, bl)
            .fill(fill)
            .child(body),
    )
    .key("sheet");
    let mut root = el().size(o.w, o.h).pad(sx, 0.0, 0.0, 0.0).child(sheet);
    if r > 0.0 {
        let corner = |c: Corner, x: f32, y: f32, key: &'static str| {
            glass(kestrel_ui::fillet(c, r, fill).layer().key(key).at(x, y))
        };
        // Where it leaves the band: the window area's top corners beside it.
        if j.left == Side::Free {
            root = root.child(corner(Corner::TopRight, 0.0, 0.0, "join-l"));
            if j.floor {
                root = root.child(corner(Corner::BottomRight, 0.0, h.h - r, "floor-l"));
            }
        }
        if j.right == Side::Free {
            root = root.child(corner(Corner::TopLeft, sx + h.w, 0.0, "join-r"));
            if j.floor {
                root = root.child(corner(Corner::BottomLeft, sx + h.w, h.h - r, "floor-r"));
            }
        }
        // The frame's strips it shares, one shape with it (`Join::edge`): beside a side it shares
        // with the frame down to the window area's corner turning under it, and under its floor.
        if j.edge > 0.0 {
            let strip = |x: f32, y: f32, w: f32, h: f32, key: &'static str| {
                glass(el().layer().key(key).at(x, y).size(w, h).fill(fill))
            };
            let down = h.h + if j.floor { 0.0 } else { r };
            if j.left == Side::Frame {
                root = root.child(strip(0.0, 0.0, j.edge, down, "edge-l"));
            }
            if j.right == Side::Frame {
                root = root.child(strip(sx + h.w, 0.0, j.edge, down, "edge-r"));
            }
            if j.floor {
                root = root.child(strip(0.0, h.h, o.w, j.edge, "edge-b"));
            }
        }
        // Against the frame, above its floor: the window area's corner turns under it.
        if !j.floor {
            if j.left == Side::Frame {
                root = root.child(corner(Corner::TopLeft, sx, h.h, "under-l"));
            }
            if j.right == Side::Frame {
                root = root.child(corner(Corner::TopRight, sx + h.w - r, h.h, "under-r"));
            }
        }
    }
    root
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: kestrel_runtime::Size = kestrel_runtime::Size::new(1920.0, 1080.0);
    const FRAME: Frame = Frame {
        thickness: 4.0,
        radius: 20.0,
    };

    /// Joined: on the band at its button's x, its corners beside it; near a side, flush with
    /// the frame, its corner turning under it; floating: at the bubbles' gap and margin.
    #[test]
    fn a_hung_sheet_stands_on_the_band_at_its_button() {
        let mid = place(false, FRAME, SCREEN, (960.0, 0.0), 320.0, 200.0);
        assert_eq!(
            (mid.x, mid.top, mid.w, mid.h),
            (800.0, tok::BAR, 320.0, 200.0)
        );
        let j = mid.join.expect("joined");
        assert_eq!((j.left, j.right, j.floor), (Side::Free, Side::Free, false));
        assert_eq!(mid.outer(), Rect::new(780.0, tok::BAR, 360.0, 200.0));
        assert_eq!(mid.covers(), Covers::default());
        let right = place(false, FRAME, SCREEN, (1900.0, 0.0), 320.0, 200.0);
        assert_eq!(
            right.x + right.w,
            1916.0,
            "flush with the frame's right side"
        );
        assert_eq!(right.outer(), Rect::new(1576.0, tok::BAR, 344.0, 220.0));
        assert!(right.covers().top_right && !right.covers().bottom_right);
        let tall = place(false, FRAME, SCREEN, (1900.0, 0.0), 400.0, 5000.0);
        assert_eq!(tall.h, 1080.0 - tok::BAR - 4.0, "down to the frame");
        assert!(tall.covers().bottom_right);
        let float = place(true, FRAME, SCREEN, (1880.0, 32.0), 320.0, 200.0);
        assert_eq!(float.join, None);
        assert_eq!(float.x + float.w, 1920.0 - crate::shell::bar::PILL_MARGIN);
        assert_eq!(float.top, tok::BAR + crate::ui::shape::FLOAT_GAP);
    }
}
