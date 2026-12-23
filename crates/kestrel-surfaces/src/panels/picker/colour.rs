//! Picking a colour off the screen (`kestrel pick colour`), kestrel's own (in place of
//! hyprpicker). As macOS's colour sampler and PowerToys' picker do it: the screen stays live,
//! and a loupe beside the pointer shows the pixels around it as they are now, enlarged, square
//! and sharp, on a fine grid, the one under the pointer outlined, its hex value and a swatch
//! under them. Only that small square is copied from the compositor, as the pointer moves and
//! ten times a second while it rests (`services::screenshot::live`). A frozen copy of the whole
//! screen (hyprpicker's way, kestrel's first) kept whatever was moving at the moment it was
//! taken: kitty's cursor trail showed as a pink smear (a report 2026-11-27). The arrows move
//! one pixel, Shift with them ten (hyprpicker moves one); a click, Enter or Space picks, Esc or
//! a right click cancels. The pick is copied as `#RRGGBB` (`App::colour_picked`).
//!
//! The value is the copied buffer's, read in its own format (8 or 10 bits,
//! `services::screenshot`) with no colour management, as every picker reads it.

use crate::services::screenshot::Sample;
use crate::theme::{Color, Scheme, text, tok};
use crate::ui::core::View;

/// A colour picked: red, green, blue.
pub type Rgb = [u8; 3];

/// A colour being picked.
pub struct Sampling {
    /// The screen's logical size.
    pub screen: (f32, f32),
    /// Its name ("eDP-1"): where the samples come from.
    pub monitor: String,
    /// The pointer (logical pixels), none until it is known.
    pointer: Option<(f32, f32)>,
    /// How far the arrows moved from it (the screen's own pixels).
    nudge: (i64, i64),
    /// The newest picture of the screen around it.
    sample: Option<Sample>,
    /// The screenshot portal's question it answers (an app's "pick a colour"): the colour goes
    /// to the app, not the clipboard.
    pub portal: Option<u64>,
}

impl Sampling {
    /// On screen `monitor`, `screen` big, looking at the pixel under `pointer` (logical
    /// pixels from the screen's corner), if it is known.
    pub fn new(screen: (f32, f32), monitor: String, pointer: Option<(f32, f32)>) -> Sampling {
        let mut s = Sampling {
            screen,
            monitor,
            pointer: None,
            nudge: (0, 0),
            sample: None,
            portal: None,
        };
        if let Some(p) =
            pointer.filter(|&(x, y)| x >= 0.0 && y >= 0.0 && x < screen.0 && y < screen.1)
        {
            s.point(p);
        }
        s
    }

    /// The screen's pixels per logical pixel (from the newest sample; 1 before one came).
    fn scale(&self) -> f32 {
        self.sample
            .as_ref()
            .map_or(1.0, |s| s.shot.width as f32 / (s.area.2 as f32).max(1.0))
    }

    /// The screen's size in its own pixels.
    fn pixels(&self) -> (i64, i64) {
        let k = self.scale();
        (
            (self.screen.0 * k).round() as i64,
            (self.screen.1 * k).round() as i64,
        )
    }

    /// The pixel looked at, in the screen's own pixels.
    fn at(&self) -> Option<(i64, i64)> {
        let (x, y) = self.pointer?;
        let k = self.scale();
        let (w, h) = self.pixels();
        Some((
            ((x * k).floor() as i64 + self.nudge.0).clamp(0, w - 1),
            ((y * k).floor() as i64 + self.nudge.1).clamp(0, h - 1),
        ))
    }

    /// The pointer is at `(x, y)` (logical): the arrows' moves start again from it.
    fn point(&mut self, p: (f32, f32)) {
        self.pointer = Some(p);
        self.nudge = (0, 0);
        self.look();
    }

    /// Moves the pixel looked at by `(dx, dy)`, kept on the screen.
    fn nudge(&mut self, dx: i64, dy: i64) {
        let (Some((x, y)), Some((px, py))) = (self.at(), self.pointer) else {
            return;
        };
        let (w, h) = self.pixels();
        let k = self.scale();
        let to = ((x + dx).clamp(0, w - 1), (y + dy).clamp(0, h - 1));
        self.nudge = (
            to.0 - (px * k).floor() as i64,
            to.1 - (py * k).floor() as i64,
        );
        self.look();
    }

    /// The samples follow the pixel looked at.
    fn look(&self) {
        if let Some((x, y)) = self.at() {
            let k = self.scale();
            crate::services::screenshot::look_at(
                (x as f32 / k).floor() as i32,
                (y as f32 / k).floor() as i32,
            );
        }
    }

    /// A new picture of the screen around the pixel looked at.
    pub fn sampled(&mut self, s: Sample) {
        self.sample = Some(s);
    }

    /// The colour of the screen's pixel `(x, y)` (its own pixels), if the newest sample has it.
    fn pixel(&self, x: i64, y: i64) -> Option<Rgb> {
        let s = self.sample.as_ref()?;
        let k = self.scale();
        let lx = x - (s.area.0 as f32 * k).round() as i64;
        let ly = y - (s.area.1 as f32 * k).round() as i64;
        let (w, h) = (i64::from(s.shot.width), i64::from(s.shot.height));
        if lx < 0 || ly < 0 || lx >= w || ly >= h {
            return None;
        }
        let i = ((ly * w + lx) * 4) as usize;
        let p = s.shot.rgba.get(i..i + 3)?;
        Some([p[0], p[1], p[2]])
    }

    /// The colour looked at.
    pub fn chosen(&self) -> Option<Rgb> {
        let (x, y) = self.at()?;
        self.pixel(x, y)
    }
}

/// What a pointer or key event on the colour picker comes to.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Nothing for the app (its look may have changed: shown at the next commit).
    Stay,
    Cancel,
    Picked(Rgb),
}

/// A pointer or key event at `at` (surface coordinates: the screen's). Only the pointer's
/// moves move the pixel looked at, so a click after the arrows picks the pixel they reached.
pub fn input(
    c: &mut Sampling,
    event: &kestrel_runtime::Event,
    at: Option<kestrel_runtime::Point>,
) -> Outcome {
    use kestrel_runtime::Event;
    use kestrel_runtime::keyboard::{self, Key, key::Named};
    use kestrel_runtime::mouse::{self, Button};
    let picked = |c: &Sampling| c.chosen().map_or(Outcome::Stay, Outcome::Picked);
    match event {
        Event::Mouse(mouse::Event::CursorMoved { .. } | mouse::Event::CursorEntered) => {
            if let Some(at) = at {
                c.point((at.x, at.y));
            }
            Outcome::Stay
        }
        Event::Mouse(mouse::Event::ButtonPressed(Button::Left)) => {
            if c.pointer.is_none()
                && let Some(at) = at
            {
                c.point((at.x, at.y));
            }
            picked(c)
        }
        Event::Mouse(mouse::Event::ButtonPressed(Button::Right)) => Outcome::Cancel,
        Event::Keyboard(keyboard::Event::KeyPressed { key, modifiers, .. }) => {
            let step = if modifiers.shift() { 10 } else { 1 };
            let (dx, dy) = match key {
                Key::Named(Named::Escape) => return Outcome::Cancel,
                Key::Named(Named::Enter | Named::Space) => return picked(c),
                Key::Named(Named::ArrowLeft) => (-step, 0),
                Key::Named(Named::ArrowRight) => (step, 0),
                Key::Named(Named::ArrowUp) => (0, -step),
                Key::Named(Named::ArrowDown) => (0, step),
                _ => return Outcome::Stay,
            };
            c.nudge(dx, dy);
            Outcome::Stay
        }
        _ => Outcome::Stay,
    }
}

/// `c` as CSS hex, `#RRGGBB`: upper case, as hyprpicker and macOS's colour panel write it.
pub fn hex([r, g, b]: Rgb) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// `c` in each format offered for copying, as CSS writes them: its name and its text.
pub fn formats(c: Rgb) -> [(&'static str, String); 4] {
    let [r, g, b] = c;
    let (h, s, l) = hsl(c);
    let ok = crate::theme::color::Oklch::from_srgb(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    // A grey has no hue: 0, not the noise of a chroma that rounds to nothing.
    let hue = if ok.c < 0.0005 { 0.0 } else { ok.h };
    [
        ("HEX", hex(c)),
        ("RGB", format!("rgb({r}, {g}, {b})")),
        (
            "HSL",
            format!("hsl({:.0}, {:.0}%, {:.0}%)", h, s * 100.0, l * 100.0),
        ),
        (
            "OKLCH",
            format!(
                "oklch({:.1}% {:.3} {:.1})",
                ok.l * 100.0,
                ok.c.max(0.0),
                hue
            ),
        ),
    ]
}

/// Hue (degrees), saturation and lightness (0..1).
fn hsl([r, g, b]: Rgb) -> (f32, f32, f32) {
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    if d == 0.0 {
        return (0.0, 0.0, l);
    }
    let s = d / (1.0 - (2.0 * l - 1.0).abs());
    let h = if max == r {
        60.0 * ((g - b) / d).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / d + 2.0)
    } else {
        60.0 * ((r - g) / d + 4.0)
    };
    // 359.6 shows as 360: the same hue as 0.
    (if h.round() >= 360.0 { 0.0 } else { h }, s, l)
}

/// `c` as a colour to draw.
pub fn color([r, g, b]: Rgb) -> Color {
    Color::from_rgb8(r, g, b)
}

/// The pixels the loupe shows across and down (odd, so one is in the middle).
const CELLS: i64 = 11;
/// One pixel's size in the loupe (logical pixels).
const CELL: f32 = 12.0;
/// The middle pixel's outline.
const OUTLINE: f32 = 2.0;

/// The reticle's diameter: its inside clear of the copied square's corners
/// (`screenshot::REACH` × √2 ≈ 9.9 from the point).
const RETICLE: f32 = 26.0;

/// The loupe's grid: `CELLS` pixels of `CELL`.
const GRID: f32 = CELLS as f32 * CELL;
/// The loupe card's size.
const LOUPE_W: f32 = GRID + 2.0 * tok::M;
const LOUPE_H: f32 = GRID + tok::H_SMALL + 2.0 * tok::M + tok::S;

/// Where the loupe card goes for the pixel at `(x, y)` (logical) on a screen `w` × `h`: below
/// and right of it, clear of the pointer, or on the other side where the screen ends there.
fn loupe_at((x, y): (f32, f32), (w, h): (f32, f32)) -> (f32, f32) {
    let away = tok::XXXL;
    let side = |p: f32, size: f32, room: f32| {
        let after = p + away;
        let at = if after + size <= room {
            after
        } else {
            p - away - size
        };
        at.clamp(0.0, (room - size).max(0.0)).round()
    };
    (side(x, LOUPE_W, w), side(y, LOUPE_H, h))
}

/// The loupe at the pixel looked at, over the live screen (the picker's surface is clear
/// everywhere else).
pub fn core_view(s: Scheme, c: &Sampling) -> View {
    use crate::ui::core::{figures, rgba};
    use kestrel_ui::{el, row};
    let (w, h) = c.screen;
    let view = el().size(w, h);
    let Some((px, py)) = c.at() else {
        return view;
    };
    let k = c.scale();
    let centre = ((px as f32 + 0.5) / k, (py as f32 + 0.5) / k);
    // The reticle in place of the pointer: a light ring with a dark rim, readable on any
    // colour, wide enough that the square copied around the point (`REACH` each way, its
    // corners included) never holds it.
    let ring = |d: f32, w: f32, c: Color| {
        el().layer()
            .at((centre.0 - d / 2.0).round(), (centre.1 - d / 2.0).round())
            .size(d, d)
            .radius(tok::FULL)
            .border(w, rgba(c))
    };
    let view = view
        .child(ring(RETICLE + 2.0, 1.0, Color::BLACK.scale_alpha(0.6)).key("rim"))
        .child(ring(RETICLE, 1.5, s.ink).key("reticle"));
    let Some(chosen) = c.chosen() else {
        return view;
    };
    let (lx, ly) = loupe_at(centre, c.screen);
    // The pixels around it, each a square on the grid (the card's colour between them).
    let half = CELLS / 2;
    let mut grid = el()
        .key("grid")
        .size(GRID, GRID)
        .radius(tok::R_JOIN())
        .clip()
        .fill(rgba(s.base));
    for j in 0..CELLS {
        for i in 0..CELLS {
            let Some(p) = c.pixel(px + i - half, py + j - half) else {
                continue;
            };
            grid = grid.child(
                el().key(format!("{i},{j}"))
                    .layer()
                    .at(i as f32 * CELL, j as f32 * CELL)
                    .size(CELL - tok::HAIR, CELL - tok::HAIR)
                    .fill(rgba(color(p))),
            );
        }
    }
    // The middle pixel outlined, dark on a light colour and light on a dark one.
    let light = crate::theme::color::Oklch::from_srgb(
        f32::from(chosen[0]) / 255.0,
        f32::from(chosen[1]) / 255.0,
        f32::from(chosen[2]) / 255.0,
    )
    .l > 0.6;
    let ring = if light { Color::BLACK } else { s.ink };
    let mid = half as f32 * CELL;
    grid = grid.child(
        el().key("centre")
            .layer()
            .at(mid - OUTLINE, mid - OUTLINE)
            .size(
                CELL - tok::HAIR + 2.0 * OUTLINE,
                CELL - tok::HAIR + 2.0 * OUTLINE,
            )
            .border(OUTLINE, rgba(ring)),
    );
    let value = row()
        .key("value")
        .w_full()
        .h(tok::H_SMALL)
        .gap(tok::M)
        .center()
        .child(
            el().size(tok::ICON, tok::ICON)
                .radius(tok::R_JOIN())
                .fill(rgba(color(chosen)))
                .border(tok::HAIR, rgba(s.line)),
        )
        .child(figures(
            hex(chosen),
            text::BODY,
            s.ink,
            crate::theme::MEDIUM,
        ));
    view.child(
        kestrel_ui::col()
            .key("loupe")
            .layer()
            .at(lx, ly)
            .size(LOUPE_W, LOUPE_H)
            .padding(tok::M, tok::M)
            .gap(tok::S)
            .radius(tok::R_CARD())
            .fill(rgba(s.base))
            .border(tok::HAIR, rgba(s.line))
            .child(grid)
            .child(value),
    )
}

/// A made-up screen `w` × `h` for the screen checks (`screens`): a dark desktop, a light
/// window with lines of "text" and a blue button, coloured squares, a gradient strip.
#[cfg(any(test, feature = "testing"))]
pub fn sample_screen(w: u32, h: u32) -> Sample {
    let mut rgba = Vec::with_capacity((w * h * 4) as usize);
    for y in 0..h {
        for x in 0..w {
            let px: Rgb = if (200..560).contains(&x) && (80..400).contains(&y) {
                if (240..360).contains(&x) && (120..160).contains(&y) {
                    [0x4C, 0x8D, 0xF6]
                } else if (240..520).contains(&x) && y >= 200 && (y - 200) % 18 < 2 && x % 7 != 0 {
                    [0x30, 0x30, 0x36]
                } else {
                    [0xF4, 0xF4, 0xF6]
                }
            } else if (620..900).contains(&x) && (80..140).contains(&y) {
                [
                    [0xE5, 0x48, 0x4D],
                    [0x30, 0xA4, 0x6C],
                    [0xFF, 0xC5, 0x3D],
                    [0x8E, 0x4E, 0xC6],
                ][((x - 620) / 70) as usize]
            } else if (620..900).contains(&x) && (180..220).contains(&y) {
                let t = (x - 620) * 255 / 280;
                [t as u8, (255 - t) as u8, 0x80]
            } else {
                [0x12, 0x16, (0x20 + y * 0x20 / h) as u8]
            };
            rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
        }
    }
    Sample {
        area: (0, 0, w as i32, h as i32),
        shot: crate::services::screenshot::Shot {
            width: w,
            height: h,
            rgba,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_written_as_css_writes_them() {
        let f = formats([0x4C, 0x8D, 0xF6]);
        assert_eq!(f[0].1, "#4C8DF6");
        assert_eq!(f[1].1, "rgb(76, 141, 246)");
        assert_eq!(f[2].1, "hsl(217, 90%, 63%)");
        assert!(f[3].1.starts_with("oklch(6"), "{}", f[3].1);
        // Greys have no hue.
        assert_eq!(formats([128, 128, 128])[2].1, "hsl(0, 0%, 50%)");
        assert!(formats([128, 128, 128])[3].1.ends_with(" 0.0)"));
        assert_eq!(formats([255, 255, 255])[3].1, "oklch(100.0% 0.000 0.0)");
    }

    fn sampling() -> Sampling {
        // 20 × 10 pixels on a 10 × 5 screen (scale 2), each pixel's red its x, green its y.
        let mut rgba = Vec::new();
        for y in 0..10u8 {
            for x in 0..20u8 {
                rgba.extend_from_slice(&[x, y, 7, 255]);
            }
        }
        let mut c = Sampling::new((10.0, 5.0), "test".into(), Some((2.6, 1.2)));
        c.sampled(Sample {
            area: (0, 0, 10, 5),
            shot: crate::services::screenshot::Shot {
                width: 20,
                height: 10,
                rgba,
            },
        });
        c
    }

    #[test]
    fn the_pixel_follows_the_pointer_and_the_arrows() {
        use kestrel_runtime::keyboard::{self, Key, Modifiers, key::Named};
        let mut c = sampling();
        assert_eq!(
            c.chosen(),
            Some([5, 2, 7]),
            "logical 2.6 at scale 2 is pixel 5"
        );
        let key = |k, modifiers| {
            kestrel_runtime::Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Named(k),
                modifiers,
                text: None,
                repeat: false,
            })
        };
        let none = Modifiers::empty();
        input(&mut c, &key(Named::ArrowRight, none), None);
        assert_eq!(c.chosen(), Some([6, 2, 7]));
        input(&mut c, &key(Named::ArrowRight, Modifiers::SHIFT), None);
        assert_eq!(c.chosen(), Some([16, 2, 7]));
        // Kept on the picture.
        input(&mut c, &key(Named::ArrowRight, Modifiers::SHIFT), None);
        input(&mut c, &key(Named::ArrowUp, Modifiers::SHIFT), None);
        assert_eq!(c.chosen(), Some([19, 0, 7]));
        assert_eq!(
            input(&mut c, &key(Named::Enter, none), None),
            Outcome::Picked([19, 0, 7])
        );
        assert_eq!(
            input(&mut c, &key(Named::Escape, none), None),
            Outcome::Cancel
        );
    }

    #[test]
    fn the_loupe_stays_on_screen() {
        let screen = (1920.0, 1080.0);
        assert_eq!(loupe_at((100.0, 100.0), screen), (124.0, 124.0));
        let (x, y) = loupe_at((1910.0, 1075.0), screen);
        assert!(x + LOUPE_W <= 1910.0 && y + LOUPE_H <= 1075.0);
    }
}
