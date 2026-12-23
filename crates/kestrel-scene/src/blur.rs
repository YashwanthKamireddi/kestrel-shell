//! The blur region of a frame: the presented shapes of its blurred layers as whole-pixel
//! rectangles (a `wl_region` has no curves), one per pixel row along a curve, adapted from
//! iced_layershell's `blur_region.rs` (MIT). A pixel is in it when the shape covers at least
//! half of it, as near to the drawn curve as whole pixels allow. A pixel of tint left out lies
//! over the sharp, unblurred backdrop, and one of blur taken in shows the blur untinted beside
//! the shape: either way a thin line along the curve. Inscribed in coarse slabs, the region
//! left out up to a pixel and a half of fully tinted pixels inside each rounded corner and
//! concave join, a see-through line (a report 2026-12-15); taking in every pixel the curve
//! touched drew a light one outside it (rig, the same day). Half covered, neither is more than
//! half a pixel's worth.

use crate::compositor::DrawCmd;
use crate::geom::{Px, Rect};

/// Opacity counted as fully shown (a fade's last steps land within float error of 1).
const WHOLE: f32 = 0.999;

/// The region a frame's blurred layers cover, as presented.
///
/// Only fully shown layers: a compositor blurs a region fully or not at all, so a see-through
/// layer blurred would be a sharp-edged frosted box with almost no fill on it.
pub fn region(draw_list: &[DrawCmd]) -> Vec<Px> {
    let mut out = Vec::new();
    for c in draw_list.iter().filter(|c| c.blur && c.opacity >= WHOLE) {
        let mut add = |r: Px| {
            let r = r.intersect(&c.clip);
            if !r.is_empty() {
                out.push(r);
            }
        };
        match c.kind {
            crate::compositor::Kind::Fillet => {
                if let Some(corner) = c.corner {
                    fillet(c.rect, corner, &mut add);
                }
            }
            _ => rounded(c.rect, c.radius, &mut add),
        }
    }
    out
}

/// One shape's region, as `region` finds a drawn layer's: a box with corner radii `radius`
/// (clockwise from the top left), or a concave corner filled at `fillet`. For a picture drawn
/// without the scene (a still surface) whose shapes are known.
pub fn shape(r: Rect, radius: [f32; 4], fillet: Option<crate::scene::Corner>) -> Vec<Px> {
    let mut out = Vec::new();
    match fillet {
        Some(c) => self::fillet(r, c, &mut |p| out.push(p)),
        None => rounded(r, radius, &mut |p| out.push(p)),
    }
    out
}

/// `r` with corner radii `radius` (clockwise from the top left, fitted as drawn), as
/// rectangles: the straight middle, then each corner band a rectangle per pixel row, its ends
/// at the pixels the side curves cross at the row's middle, each in when its centre is in.
fn rounded(r: Rect, radius: [f32; 4], out: &mut impl FnMut(Px)) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let [tl, tr, br, bl] = crate::compositor::fit_radii(radius, r.w, r.h);
    if tl.max(tr).max(br).max(bl) <= 0.5 {
        whole(r, out);
        return;
    }
    // How far a side is inset at height `y` (from the top) by a top corner `top` and a bottom
    // corner `bottom`.
    // Corners follow the drawn shape's curve (`compositor::corner_power`).
    let n = |c: f32| crate::compositor::corner_power(c, r.w, r.h);
    let inset = |y: f32, top: f32, bottom: f32| {
        use crate::compositor::corner_inset;
        if y < top {
            corner_inset(top, n(top), top - y)
        } else if bottom > 0.0 && y > r.h - bottom {
            corner_inset(bottom, n(bottom), y - (r.h - bottom))
        } else {
            0.0
        }
    };
    let (top, bottom) = (tl.max(tr), bl.max(br));
    if r.h - bottom > top {
        whole(Rect::new(r.x, r.y + top, r.w, r.h - bottom - top), out);
    }
    // Each pixel row the band `y0..y1` (from the top) crosses: the shape's width at the row's
    // middle, its ends rounded to the nearest pixel edge.
    let mut band = |y0: f32, y1: f32| {
        if y1 <= y0 {
            return;
        }
        let (first, last) = ((r.y + y0).floor() as i32, (r.y + y1).ceil() as i32);
        for py in first..last {
            let a = (py as f32 - r.y).max(y0);
            let b = (py as f32 + 1.0 - r.y).min(y1);
            let mid = (a + b) / 2.0;
            let p = Px {
                x0: (r.x + inset(mid, tl, bl)).round() as i32,
                y0: py,
                x1: (r.x + r.w - inset(mid, tr, br)).round() as i32,
                y1: py + 1,
            };
            if !p.is_empty() {
                out(p);
            }
        }
    };
    band(0.0, top);
    band(r.h - bottom, r.h);
}

/// A concave corner (`Content::Fillet`) as a rectangle per pixel row: from the filled corner's
/// side to where the quarter circle's cut crosses the row's middle, rounded to a pixel edge.
fn fillet(r: Rect, corner: crate::scene::Corner, out: &mut impl FnMut(Px)) {
    let s = r.w.min(r.h);
    if s <= 0.0 {
        return;
    }
    let (sx, sy) = corner.signs();
    // Width filled at distance d from the filled edge, along the row (the continuous corner's
    // quarter centred s, s, as drawn: `compositor::draw_fillet`).
    let n = crate::compositor::CONTINUOUS;
    let filled = |d: f32| {
        let u = ((s - d) / s).clamp(0.0, 1.0);
        s - s * (1.0 - u.powf(n)).max(0.0).powf(1.0 / n)
    };
    // The corner's square, at the box's filled corner: its rows from the square's top, the
    // distance from the filled edge counted from the top (filled at the top) or the bottom.
    let y = if sy < 0.0 { r.y } else { r.y + r.h - s };
    let (first, last) = (y.floor() as i32, (y + s).ceil() as i32);
    for py in first..last {
        let (a, b) = ((py as f32 - y).max(0.0), (py as f32 + 1.0 - y).min(s));
        if b <= a {
            continue;
        }
        let mid = (a + b) / 2.0;
        let w = filled(if sy < 0.0 { mid } else { s - mid });
        if w <= 0.0 {
            continue;
        }
        let p = if sx < 0.0 {
            Px {
                x0: r.x.round() as i32,
                y0: py,
                x1: (r.x + w).round() as i32,
                y1: py + 1,
            }
        } else {
            Px {
                x0: (r.x + r.w - w).round() as i32,
                y0: py,
                x1: (r.x + r.w).round() as i32,
                y1: py + 1,
            }
        };
        if !p.is_empty() {
            out(p);
        }
    }
}

/// Rounded to the nearest pixel on every edge, so neighbouring slabs tile without gaps.
fn whole(r: Rect, out: &mut impl FnMut(Px)) {
    let p = Px {
        x0: r.x.round() as i32,
        y0: r.y.round() as i32,
        x1: (r.x + r.w).round() as i32,
        y1: (r.y + r.h).round() as i32,
    };
    if !p.is_empty() {
        out(p);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(r: Rect, radius: f32) -> Vec<Px> {
        let mut v = Vec::new();
        rounded(r, [radius; 4], &mut |p| v.push(p));
        v
    }

    #[test]
    fn a_square_box_is_itself() {
        assert_eq!(
            all(Rect::new(1.0, 2.0, 10.0, 5.0), 0.0),
            vec![Px {
                x0: 1,
                y0: 2,
                x1: 11,
                y1: 7
            }]
        );
    }

    #[test]
    fn a_shape_square_at_the_top_is_whole_there() {
        let mut v = Vec::new();
        rounded(
            Rect::new(0.0, 0.0, 100.0, 34.0),
            [0.0, 0.0, 17.0, 17.0],
            &mut |p| v.push(p),
        );
        // The top row spans the full width (square corners); the bottom row is inset.
        assert!(
            v.iter().any(|p| p.y0 == 0 && p.x0 == 0 && p.x1 == 100),
            "{v:?}"
        );
        let bottom = v.iter().filter(|p| p.y1 == 34).map(|p| p.x0).min().unwrap();
        assert!(bottom > 5, "{v:?}");
    }

    #[test]
    fn a_pill_follows_its_curve_and_reaches_its_ends() {
        let rs = all(Rect::new(0.0, 0.0, 100.0, 34.0), 17.0);
        // The middle row spans the whole width; the top row is inset (the curve).
        assert!(rs.iter().any(|r| r.x0 == 0 && r.x1 == 100), "{rs:?}");
        let top = rs.iter().filter(|r| r.y0 == 0).map(|r| r.x0).min().unwrap();
        assert!(top > 5, "the top corner is cut: {top}");
        // Never outside the box.
        assert!(
            rs.iter()
                .all(|r| r.x0 >= 0 && r.x1 <= 100 && r.y0 >= 0 && r.y1 <= 34)
        );
    }
}
