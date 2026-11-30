//! The blur region of a frame: the presented shapes of its blurred layers as whole-pixel
//! rectangles (a `wl_region` has no curves). A rounded shape is inscribed with horizontal
//! slabs, adapted from iced_layershell's `blur_region.rs` (MIT), for one radius on all corners.

use crate::compositor::DrawCmd;
use crate::geom::{Px, Rect};

/// Opacity counted as fully shown (a fade's last steps land within float error of 1).
const WHOLE: f32 = 0.999;

/// The region a frame's blurred layers cover, as presented (mid-motion included).
///
/// Only fully shown layers: a compositor blurs a region fully or not at all, so a fading layer
/// blurred would be a sharp-edged frosted box with almost no fill on it (a panel's card fading
/// in or out showed exactly that). Its frost comes once it is whole and goes as it starts to go.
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

/// `r` with corner radii `radius` (clockwise from the top left, fitted as drawn), as
/// rectangles inside it: the straight middle, then each corner band in slabs, every slab as
/// wide as both its side curves allow over its whole height.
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
    let mut band = |y0: f32, y1: f32| {
        if y1 <= y0 {
            return;
        }
        let steps = ((y1 - y0).ceil() as u32).clamp(4, 32);
        let slab = (y1 - y0) / steps as f32;
        for i in 0..steps {
            let (a, b) = (y0 + i as f32 * slab, y0 + (i + 1) as f32 * slab);
            let left = inset(a, tl, bl).max(inset(b, tl, bl));
            let right = inset(a, tr, br).max(inset(b, tr, br));
            let w = r.w - left - right;
            if w > 0.0 {
                whole(Rect::new(r.x + left, r.y + a, w, slab), out);
            }
        }
    };
    band(0.0, top);
    band(r.h - bottom, r.h);
}

/// A concave corner (`Content::Fillet`) as slabs: each row from the filled corner's side to
/// where the quarter circle cuts it, never past the curve.
fn fillet(r: Rect, corner: crate::scene::Corner, out: &mut impl FnMut(Px)) {
    let s = r.w.min(r.h);
    if s <= 0.0 {
        return;
    }
    let (sx, sy) = corner.signs();
    let steps = (s.ceil() as u32).clamp(4, 32);
    let slab = s / steps as f32;
    for i in 0..steps {
        // Rows counted from the filled edge: the cut is nearest there.
        let (d0, d1) = (i as f32 * slab, (i + 1) as f32 * slab);
        // Width filled at distance d from the filled edge, along the row (circle centred s, s).
        let filled = |d: f32| s - (s * s - (s - d) * (s - d)).max(0.0).sqrt();
        let w = filled(d0).min(filled(d1));
        if w <= 0.0 {
            continue;
        }
        let x = if sx < 0.0 { r.x } else { r.x + r.w - w };
        let y = if sy < 0.0 { r.y + d0 } else { r.y + r.h - d1 };
        whole(Rect::new(x, y, w, slab), out);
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
    fn a_pill_stays_inside_its_curve_and_reaches_its_ends() {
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
