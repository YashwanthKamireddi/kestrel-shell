//! The surfaces every monitor gets: wallpaper, frame and bar. The wallpaper and the frame are
//! still pictures (`render::Stills`), drawn here with tiny-skia once per change.

pub mod bar;
pub mod core_bar;
pub mod hang;
pub mod keys;
pub mod live;
pub mod surface;

use std::borrow::Cow;
use std::sync::Arc;

use crate::shell::surface::Still;
use crate::ui::shape::Edge;
use kestrel_scene::Corner;
use kestrel_scene::tiny_skia::{
    self as sk, Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform,
};

/// The handle of the frame's inner corners' cubic: the continuous corner (superellipse,
/// exponent 4), as every rounded box and the compositor's windows turn, not a circle.
fn k() -> f32 {
    (8.0 * 2f32.powf(-1.0 / kestrel_scene::CONTINUOUS) - 4.0) / 3.0
}

fn colour(c: crate::theme::Color) -> Color {
    Color::from_rgba(c.r, c.g, c.b, c.a).unwrap_or(Color::BLACK)
}

/// The wallpaper's picture and what the shell's frost measured of it.
pub struct Wallpaper {
    /// The screen-sized picture, premultiplied, as its surface shows it (`shell::wallpaper`).
    pub pixels: Arc<kestrel_scene::tiny_skia::Pixmap>,
    /// Its lightest region as the compositor's blur sees it (`theme::material::backdrop`).
    pub backdrop: Option<crate::theme::material::Backdrop>,
}

impl Wallpaper {
    /// The picture `pixels` (opaque), measured for the shell's frost (off the UI thread: it
    /// reads every pixel).
    pub fn new(pixels: Arc<kestrel_scene::tiny_skia::Pixmap>) -> Wallpaper {
        let backdrop = crate::theme::material::backdrop(
            pixels.data(),
            pixels.width() as usize,
            pixels.height() as usize,
        );
        Wallpaper { pixels, backdrop }
    }
}

impl std::fmt::Debug for Wallpaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wallpaper")
    }
}

/// The wallpaper at `w` × `h`: the picture scaled to cover the screen, centred (or the
/// scheme's base while there is none).
pub fn wallpaper(
    wall: Option<&Wallpaper>,
    base: crate::theme::Color,
    w: u32,
    h: u32,
) -> Option<Cow<'_, Pixmap>> {
    match wall {
        // The picture is kept at the screen's size already (the loader covers 1920x1080):
        // shown as it is, not every pixel through the bicubic filter (15-24 ms on the UI
        // thread at each start) nor copied first (another 8 MB).
        Some(wall) if (wall.pixels.width(), wall.pixels.height()) == (w, h) => {
            return Some(Cow::Borrowed(&wall.pixels));
        }
        _ => {}
    }
    let mut out = Pixmap::new(w, h)?;
    match wall {
        Some(wall) => {
            let p = &wall.pixels;
            let (pw, ph) = (p.width() as f32, p.height() as f32);
            let k = (w as f32 / pw.max(1.0)).max(h as f32 / ph.max(1.0));
            let (dx, dy) = ((w as f32 - pw * k) / 2.0, (h as f32 - ph * k) / 2.0);
            out.draw_pixmap(
                0,
                0,
                p.as_ref().as_ref(),
                &PixmapPaint {
                    quality: sk::FilterQuality::Bicubic,
                    ..PixmapPaint::default()
                },
                Transform::from_row(k, 0.0, 0.0, k, dx, dy),
                None,
            );
        }
        None => out.fill(colour(base)),
    }
    Some(Cow::Owned(out))
}

/// One strip of the screen frame (full style) at `w` × `h`: the sides solid, the bottom a
/// band with the screen's inner corners rounded above it. In the band's material
/// (`App::card_look`, as `core_bar`'s band and the joined panels): black, or the glass tint with
/// the compositor's blur behind exactly what is painted, so the bar, the frame and what hangs
/// from it are one surface (DESIGN-v2 §2.3).
/// A bottom corner a hung panel lies over (`covers`, `shell::hang`) is left out: the panel's.
pub fn frame(
    look: ([f32; 4], bool),
    f: crate::config::Frame,
    edge: Edge,
    covers: hang::Covers,
    w: u32,
    h: u32,
) -> Option<Still<'static>> {
    let mut out = Pixmap::new(w, h)?;
    let (fill, frosted) = look;
    let c = Color::from_rgba(fill[0], fill[1], fill[2], fill[3]).unwrap_or(Color::BLACK);
    // No frame in effect (the floating styles, game mode: `hang::frame`): the strips, sized for
    // the configured frame and kept, draw nothing. The sides filled their whole width whatever
    // the thickness, so in bubbles mode a 4 px black stick stood on each side from under the
    // bar's height down, joined to nothing (a screenshot 2026-12-19).
    if c.alpha() <= 0.001 || f.thickness <= 0.0 {
        return Some(Still {
            picture: Some(Cow::Owned(out)),
            blur: Some(Vec::new()),
        });
    }
    let paint = Paint {
        shader: sk::Shader::SolidColor(c),
        anti_alias: true,
        ..Paint::default()
    };
    let (w, h) = (w as f32, h as f32);
    let (t, r) = (f.thickness, f.radius);
    // What is painted, as shapes: its blur region on the frosted material.
    let mut shapes: Vec<(kestrel_scene::Rect, Option<Corner>)> = Vec::new();
    match edge {
        Edge::Left | Edge::Right => {
            // From under the band (the bar draws the band across the frame's top), and below
            // what a hung sheet draws of it itself (`Covers::left_to`, `right_to`).
            let covered = if edge == Edge::Left {
                covers.left_to
            } else {
                covers.right_to
            };
            let top = (covered as f32).max(crate::theme::tok::BAR);
            if top < h {
                out.fill_rect(
                    Rect::from_xywh(0.0, top, w, h - top)?,
                    &paint,
                    Transform::identity(),
                    None,
                );
                shapes.push((kestrel_scene::Rect::new(0.0, top, w, h - top), None));
            }
        }
        Edge::Bottom => {
            // The band and its two corners, filled once per piece (filled apart, a corner
            // overlapped the band by half a pixel, and on the glass the two tints made a darker
            // line there: rig, 2026-12-15); the stretch a floored sheet draws itself
            // (`Covers::bottom`) left out.
            let base = h - t;
            let left = r > 0.0 && !covers.bottom_left;
            let right = r > 0.0 && !covers.bottom_right;
            let (cx0, cx1) = (covers.bottom.0 as f32, covers.bottom.1 as f32);
            let pieces: Vec<(f32, f32)> = if cx1 > cx0 {
                vec![(0.0, cx0.min(w)), (cx1.min(w), w)]
            } else {
                vec![(0.0, w)]
            };
            for (a, b) in pieces.into_iter().filter(|(a, b)| b > a) {
                let with_left = left && a <= t && b >= t + r;
                let with_right = right && a <= w - t - r && b >= w - t;
                let mut pb = PathBuilder::new();
                pb.move_to(a, h);
                pb.line_to(a, base);
                if with_left {
                    pb.line_to(t, base);
                    pb.line_to(t, base - r);
                    pb.cubic_to(t, base - r + r * k(), t + r - r * k(), base, t + r, base);
                }
                if with_right {
                    pb.line_to(w - t - r, base);
                    pb.cubic_to(
                        w - t - r + r * k(),
                        base,
                        w - t,
                        base - r + r * k(),
                        w - t,
                        base - r,
                    );
                    pb.line_to(w - t, base);
                }
                pb.line_to(b, base);
                pb.line_to(b, h);
                pb.close();
                if let Some(path) = pb.finish() {
                    out.fill_path(
                        &path,
                        &paint,
                        FillRule::Winding,
                        Transform::identity(),
                        None,
                    );
                }
                shapes.push((kestrel_scene::Rect::new(a, base, b - a, t), None));
                if with_left {
                    shapes.push((
                        kestrel_scene::Rect::new(t, base - r, r, r),
                        Some(Corner::BottomLeft),
                    ));
                }
                if with_right {
                    shapes.push((
                        kestrel_scene::Rect::new(w - t - r, base - r, r, r),
                        Some(Corner::BottomRight),
                    ));
                }
            }
        }
    }
    let blur = if frosted {
        shapes
            .into_iter()
            .flat_map(|(r, corner)| kestrel_scene::blur::shape(r, [0.0; 4], corner))
            .collect()
    } else {
        Vec::new()
    };
    Some(Still {
        picture: Some(Cow::Owned(out)),
        blur: Some(blur),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// With no frame in effect (bubbles, game mode) its kept strips paint nothing; with one,
    /// a side paints from under the band down.
    #[test]
    fn a_frame_switched_off_paints_nothing() {
        let black = ([0.0, 0.0, 0.0, 1.0], false);
        let painted = |thickness: f32| {
            let f = crate::config::Frame {
                thickness,
                radius: 0.0,
            };
            let still = frame(black, f, Edge::Left, hang::Covers::default(), 4, 400).unwrap();
            let p = still.picture.unwrap();
            p.pixels().iter().filter(|px| px.alpha() > 0).count()
        };
        assert_eq!(painted(0.0), 0);
        assert!(painted(4.0) > 0);
    }
}
