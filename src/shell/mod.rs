//! The surfaces every monitor gets: wallpaper, frame and bar. The wallpaper and the frame are
//! still pictures (`render::Stills`), drawn here with tiny-skia once per change.

pub mod bar;
pub mod core_bar;
pub mod keys;

use std::borrow::Cow;

use crate::app::App;
use crate::ui::shape::Edge;
use kestrel_scene::tiny_skia::{
    self as sk, Color, FillRule, Paint, PathBuilder, Pixmap, PixmapPaint, Rect, Transform,
};

/// Circle approximation constant for a quarter arc drawn with one cubic.
const K: f32 = 0.552_284_8;

fn colour(c: crate::theme::Color) -> Color {
    Color::from_rgba(c.r, c.g, c.b, c.a).unwrap_or(Color::BLACK)
}

/// The wallpaper at `w` × `h`: the picture scaled to cover the screen, centred (or the
/// scheme's base while there is none).
pub fn wallpaper(app: &App, w: u32, h: u32) -> Option<Cow<'_, Pixmap>> {
    match &app.wallpaper {
        // The picture is kept at the screen's size already (the loader covers 1920x1080):
        // shown as it is, not every pixel through the bicubic filter (15-24 ms on the UI
        // thread at each start) nor copied first (another 8 MB).
        Some(wall) if (wall.pixels.width(), wall.pixels.height()) == (w, h) => {
            return Some(Cow::Borrowed(&wall.pixels));
        }
        _ => {}
    }
    let mut out = Pixmap::new(w, h)?;
    match &app.wallpaper {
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
        None => out.fill(colour(app.scheme.base)),
    }
    Some(Cow::Owned(out))
}

/// One strip of the screen frame (full style) at `w` × `h`: the sides solid, the bottom a
/// band with the screen's inner corners rounded above it.
pub fn frame(app: &App, edge: Edge, w: u32, h: u32) -> Option<Cow<'static, Pixmap>> {
    let mut out = Pixmap::new(w, h)?;
    let c = colour(app.scheme.base);
    if c.alpha() <= 0.001 {
        return Some(Cow::Owned(out));
    }
    let paint = Paint {
        shader: sk::Shader::SolidColor(c),
        anti_alias: true,
        ..Paint::default()
    };
    let (w, h) = (w as f32, h as f32);
    let (t, r) = (app.frame().thickness, app.frame().radius);
    match edge {
        Edge::Left | Edge::Right => {
            out.fill_rect(
                Rect::from_xywh(0.0, 0.0, w, h)?,
                &paint,
                Transform::identity(),
                None,
            );
        }
        Edge::Bottom => {
            out.fill_rect(
                Rect::from_xywh(0.0, h - t, w, t)?,
                &paint,
                Transform::identity(),
                None,
            );
            if r > 0.0 {
                // One fill per corner (mirrored corners wind the other way).
                for right in [false, true] {
                    let fx = |x: f32| if right { w - x } else { x };
                    let base = h - t;
                    let mut pb = PathBuilder::new();
                    pb.move_to(fx(t - 0.5), base + 0.5);
                    pb.line_to(fx(t - 0.5), base - r);
                    pb.line_to(fx(t), base - r);
                    pb.cubic_to(
                        fx(t),
                        base - r + r * K,
                        fx(t + r - r * K),
                        base,
                        fx(t + r),
                        base,
                    );
                    pb.line_to(fx(t + r), base + 0.5);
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
                }
            }
        }
    }
    Some(Cow::Owned(out))
}
