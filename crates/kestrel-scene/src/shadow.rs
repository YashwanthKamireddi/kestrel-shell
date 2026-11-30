//! Soft drop shadows for rect and rounded-rect layers (elevation).
//!
//! A shadow is a blurred rounded box. Its blurred corners only depend on the corner radius and
//! the blur, so they are rendered once (a rounded box rasterised, then three box-blur passes
//! each way: the usual close stand-in for a Gaussian) and kept; any box is then drawn as nine
//! pieces: four corners, four edges (one-pixel strips stretched) and a solid middle. While a
//! box animates only those copies are made, never a blur.

use std::collections::HashMap;

use tiny_skia::{
    Color, FillRule, FilterQuality, Mask, Paint, PathBuilder, Pattern, Pixmap, Rect as SkRect,
    Shader, SpreadMode, Transform,
};

use crate::geom::Rect;

/// One corner radius and blur's pieces: a full blurred tile `2 * half` square, whose four
/// quarters are the corners and whose centre row and column are the edges.
struct Tile {
    pixmap: Pixmap,
    /// Half the tile: the corner piece's size (radius + 2 x blur, rounded up).
    half: u32,
}

/// The tiles in use, by (radius, blur) in whole pixels.
#[derive(Default)]
pub(crate) struct Shadows {
    tiles: HashMap<(u32, u32), Tile>,
}

/// How far a shadow of `blur` reaches past its box.
pub(crate) fn reach(blur: f32) -> f32 {
    (blur * 2.0).ceil()
}

impl Shadows {
    /// Draws the shadow of a box `rect` with corner `radius` (one for all corners: shadows
    /// round with the largest), blurred by `blur`, in black at `alpha`, inside `mask`.
    pub(crate) fn draw(
        &mut self,
        pixmap: &mut Pixmap,
        mask: &Mask,
        rect: Rect,
        radius: f32,
        blur: f32,
        alpha: f32,
    ) {
        if alpha <= 0.0 || rect.w <= 0.0 || rect.h <= 0.0 {
            return;
        }
        let r = radius.min(rect.w / 2.0).min(rect.h / 2.0).max(0.0).round() as u32;
        let b = blur.max(0.0).round() as u32;
        let Some(tile) = self.tile(r, b) else {
            return;
        };
        let h = tile.half as f32;
        let reach = reach(b as f32);
        // The shadow's outer box.
        let (x0, y0) = (rect.x - reach, rect.y - reach);
        let (x1, y1) = (rect.x + rect.w + reach, rect.y + rect.h + reach);
        // Corners may not overlap: a box smaller than two corners shows them cut down.
        let cw = h.min((x1 - x0) / 2.0);
        let ch = h.min((y1 - y0) / 2.0);
        let size = tile.half * 2;
        let opacity = alpha.min(1.0);
        // Fills (dx, dy, dw, dh) with the tile's region (sx, sy, sw, sh) stretched onto it,
        // straight from the kept tile (a pattern: nothing is copied or allocated).
        let mut piece = |sx: f32, sy: f32, sw: f32, sh: f32, dx: f32, dy: f32, dw: f32, dh: f32| {
            if sw <= 0.0 || sh <= 0.0 || dw <= 0.0 || dh <= 0.0 {
                return;
            }
            let Some(dest) = SkRect::from_xywh(dx, dy, dw, dh) else {
                return;
            };
            let (kx, ky) = (dw / sw, dh / sh);
            let paint = Paint {
                shader: Pattern::new(
                    tile.pixmap.as_ref(),
                    SpreadMode::Pad,
                    FilterQuality::Bilinear,
                    opacity,
                    Transform::from_row(kx, 0.0, 0.0, ky, dx - sx * kx, dy - sy * ky),
                ),
                anti_alias: false,
                ..Paint::default()
            };
            pixmap.fill_rect(dest, &paint, Transform::identity(), Some(mask));
        };
        let s = size as f32;
        // Corners.
        piece(0.0, 0.0, cw, ch, x0, y0, cw, ch);
        piece(s - cw, 0.0, cw, ch, x1 - cw, y0, cw, ch);
        piece(0.0, s - ch, cw, ch, x0, y1 - ch, cw, ch);
        piece(s - cw, s - ch, cw, ch, x1 - cw, y1 - ch, cw, ch);
        // Edges: the tile's middle strip stretched along each side.
        let (mx, my) = ((s / 2.0).floor(), (s / 2.0).floor());
        piece(mx, 0.0, 1.0, ch, x0 + cw, y0, x1 - x0 - 2.0 * cw, ch);
        piece(
            mx,
            s - ch,
            1.0,
            ch,
            x0 + cw,
            y1 - ch,
            x1 - x0 - 2.0 * cw,
            ch,
        );
        piece(0.0, my, cw, 1.0, x0, y0 + ch, cw, y1 - y0 - 2.0 * ch);
        piece(
            s - cw,
            my,
            cw,
            1.0,
            x1 - cw,
            y0 + ch,
            cw,
            y1 - y0 - 2.0 * ch,
        );
        // The middle: as dark as the tile's centre.
        let centre = tile
            .pixmap
            .pixel(size / 2, size / 2)
            .map_or(0, |p| p.alpha());
        if let Some(fill) = SkRect::from_ltrb(x0 + cw, y0 + ch, x1 - cw, y1 - ch)
            && let Some(c) = Color::from_rgba(0.0, 0.0, 0.0, f32::from(centre) / 255.0 * alpha)
        {
            let paint = Paint {
                shader: Shader::SolidColor(c),
                anti_alias: false,
                ..Paint::default()
            };
            pixmap.fill_rect(fill, &paint, Transform::identity(), Some(mask));
        }
    }

    fn tile(&mut self, r: u32, b: u32) -> Option<&Tile> {
        if !self.tiles.contains_key(&(r, b)) {
            let tile = render(r, b)?;
            // A handful of shapes are in use at once; past that the set started over.
            if self.tiles.len() > 32 {
                self.tiles.clear();
            }
            self.tiles.insert((r, b), tile);
        }
        self.tiles.get(&(r, b))
    }
}

/// A blurred rounded square: corners of radius `r`, blurred by `b`, with room around it for the
/// blur, the box itself `2 * (r + 1)` across so its middle row and column are straight edges.
fn render(r: u32, b: u32) -> Option<Tile> {
    let reach = reach(b as f32) as u32;
    let half = r + 1 + reach;
    let size = half * 2;
    let mut alpha = vec![0f32; (size * size) as usize];
    // The box, rasterised (antialiased) into an alpha buffer through a pixmap.
    let mut pm = Pixmap::new(size, size)?;
    let mut pb = PathBuilder::new();
    let (x0, y0, x1, y1) = (
        reach as f32,
        reach as f32,
        (size - reach) as f32,
        (size - reach) as f32,
    );
    let rr = r as f32;
    const K: f32 = 0.552_284_8;
    pb.move_to(x0 + rr, y0);
    pb.line_to(x1 - rr, y0);
    pb.cubic_to(x1 - rr + rr * K, y0, x1, y0 + rr - rr * K, x1, y0 + rr);
    pb.line_to(x1, y1 - rr);
    pb.cubic_to(x1, y1 - rr + rr * K, x1 - rr + rr * K, y1, x1 - rr, y1);
    pb.line_to(x0 + rr, y1);
    pb.cubic_to(x0 + rr - rr * K, y1, x0, y1 - rr + rr * K, x0, y1 - rr);
    pb.line_to(x0, y0 + rr);
    pb.cubic_to(x0, y0 + rr - rr * K, x0 + rr - rr * K, y0, x0 + rr, y0);
    pb.close();
    let path = pb.finish()?;
    let paint = Paint {
        shader: Shader::SolidColor(Color::BLACK),
        anti_alias: true,
        ..Paint::default()
    };
    pm.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    for (a, p) in alpha.iter_mut().zip(pm.pixels()) {
        *a = f32::from(p.alpha()) / 255.0;
    }
    // Three box blurs each way approximate a Gaussian; their radius gives the blur its size.
    let radius = (b as f32 / 2.0).round() as i32;
    if radius > 0 {
        let n = size as i32;
        let mut tmp = vec![0f32; alpha.len()];
        for _ in 0..3 {
            box_blur(&alpha, &mut tmp, n, radius, true);
            box_blur(&tmp, &mut alpha, n, radius, false);
        }
    }
    let mut out = Pixmap::new(size, size)?;
    for (px, a) in out.pixels_mut().iter_mut().zip(&alpha) {
        let v = (a.clamp(0.0, 1.0) * 255.0).round() as u8;
        if let Some(c) = tiny_skia::PremultipliedColorU8::from_rgba(0, 0, 0, v) {
            *px = c;
        }
    }
    Some(Tile { pixmap: out, half })
}

/// One box-blur pass of radius `r` over an `n` x `n` buffer, along rows or columns.
fn box_blur(src: &[f32], dst: &mut [f32], n: i32, r: i32, rows: bool) {
    let at = |i: i32, j: i32| {
        if rows {
            (j * n + i) as usize
        } else {
            (i * n + j) as usize
        }
    };
    let w = (2 * r + 1) as f32;
    for j in 0..n {
        let mut sum = 0.0;
        for i in -r..=r {
            if (0..n).contains(&i) {
                sum += src[at(i, j)];
            }
        }
        for i in 0..n {
            dst[at(i, j)] = sum / w;
            let (out, inn) = (i - r, i + r + 1);
            if (0..n).contains(&out) {
                sum -= src[at(out, j)];
            }
            if (0..n).contains(&inn) {
                sum += src[at(inn, j)];
            }
        }
    }
}
