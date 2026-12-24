//! The shell's surface material and the apps', one pair of tokens (DESIGN-SYSTEM §3.2). kestrel
//! themes the apps (`apptheme`), so the two are told apart by both sides, as Windows 11 does:
//! the shell (the bar, the frame, every panel and what hangs from the bar) is light frosted
//! glass, `base` at `SHELL_TINT` over the compositor's blur; the apps' windows are calm and
//! near-opaque, `base` at `APP_TINT` (Mica's principle: an app's surface tinted by the
//! wallpaper but solid enough that its text never depends on it). The user's calls 2026-12-15: "since
//! they look the same, it's confusing, the app and the shell merge", then, with the shell made
//! denser than the apps, "the shell is too dark in frosted now… think better, so apps have
//! better performance and visibility". Over apps the shell casts a still shadow (`Lift`,
//! `render::Card::lift`). Black: one black for both, the shadow setting the shell apart.
//!
//! Over a light wallpaper the shell's tint rises (the adaptive frost) to the least one in
//! [`SHELL_TINT`, `MOST`] at which, over the wallpaper's lightest blurred region (`Backdrop`),
//! `ink` reaches APCA Lc 75 (body text's floor) and `ink_dim` Lc 60 (a second line's): only
//! what its words need, never more. One tint for every surface, measured once per wallpaper.
//! The apps stay denser than the densest shell by `GAP` at least, whatever the wallpaper.

use super::{Color, Scheme, tok};
use std::sync::atomic::{AtomicU32, Ordering};

/// A surface's material: its fill (straight alpha) and whether the compositor blurs behind it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glass {
    pub fill: Color,
    pub blur: bool,
}

/// The shell's glass at its lightest (`tok::GLASS`): over a dark or mid wallpaper, the tint.
pub const SHELL_TINT: f32 = tok::GLASS;

/// The densest the shell's glass rises to over a light wallpaper (rig, 2026-12-15: the user's lake
/// wallpaper comes to .61, the user's snow one to this; at .85 the shell read as black, the user's report
/// the same day). Over the snow at .65 the bar's words measure APCA Lc 88, its second lines 62.
const MOST: f32 = 0.65;

/// The apps' windows (kitty's background_opacity, Zed, Thunar, Spotify, Discord, Skykeep, the
/// templates' `{{glass}}`, kestrel's Settings window: `apptheme`): near-opaque, so their text
/// reads over any wallpaper (kitty's text over the user's snow wallpaper, rig 2026-12-15: APCA Lc 75,
/// 5.4:1, at .42; Lc 96, 14.2:1, at .80).
pub const APP_TINT: f32 = 0.80;

/// The least distance between the apps' tint and the shell's densest: over a mid-grey backdrop
/// (128) the apps composite to 26 and the shell to 45-74, a step the eye sees as another
/// material.
pub const GAP: f32 = 0.15;

const _: () = assert!(APP_TINT - MOST >= GAP);

/// The shell's tint in effect (`set_tint`): `SHELL_TINT` until a wallpaper is measured.
static TINT: AtomicU32 = AtomicU32::new(SHELL_TINT.to_bits());

/// `ink`'s floor over the frost (APCA Lc: body text).
const INK_FLOOR: f32 = 75.0;

/// `ink_dim`'s floor over the frost (APCA Lc: text that is not the body, a second line).
const DIM_FLOOR: f32 = 60.0;

/// The shell's tint from now on (`frost_tint`).
pub fn set_tint(t: f32) {
    TINT.store(t.clamp(SHELL_TINT, MOST).to_bits(), Ordering::Relaxed);
}

/// The shell's tint in effect.
pub fn tint() -> f32 {
    f32::from_bits(TINT.load(Ordering::Relaxed))
}

/// The shell's material for scheme `s` as the config in effect sets it (`super::glass`:
/// frosted, not in game mode): the colour of every one of its surfaces.
pub fn shell(s: Scheme) -> Glass {
    if super::glass() {
        Glass {
            fill: s.base.scale_alpha(tint()),
            blur: true,
        }
    } else {
        Glass {
            fill: s.base,
            blur: false,
        }
    }
}

/// The wallpaper's lightest region as the compositor's blur sees it (sRGB, 0..1): what a
/// surface's frost lies over at worst.
pub type Backdrop = [f32; 3];

/// The side of a block the blur averages (Hyprland's `size` 10 at 3 passes spreads a pixel over
/// about 80 px): the picture's means over blocks this big, then over 3 × 3 of them.
const BLOCK: usize = 40;

/// `Backdrop` of a `w` × `h` picture, RGBA rows (8 bits a channel, opaque).
pub fn backdrop(rgba: &[u8], w: usize, h: usize) -> Option<Backdrop> {
    let (bw, bh) = (w / BLOCK, h / BLOCK);
    if bw < 3 || bh < 3 || rgba.len() < w * h * 4 {
        return None;
    }
    // Each block's mean, in sRGB values (the blur averages what the screen holds).
    let mut means = vec![[0f32; 3]; bw * bh];
    for (by, row) in means.chunks_mut(bw).enumerate() {
        for (bx, m) in row.iter_mut().enumerate() {
            let mut sum = [0u32; 3];
            for y in by * BLOCK..(by + 1) * BLOCK {
                let at = (y * w + bx * BLOCK) * 4;
                for p in rgba[at..at + BLOCK * 4].as_chunks::<4>().0 {
                    sum[0] += u32::from(p[0]);
                    sum[1] += u32::from(p[1]);
                    sum[2] += u32::from(p[2]);
                }
            }
            let n = (BLOCK * BLOCK * 255) as f32;
            *m = sum.map(|v| v as f32 / n);
        }
    }
    // The lightest 3 × 3 neighbourhood's mean.
    let mut best: Option<(f32, Backdrop)> = None;
    for by in 1..bh - 1 {
        for bx in 1..bw - 1 {
            let mut c = [0f32; 3];
            for (dy, dx) in (0..3).flat_map(|dy| (0..3).map(move |dx| (dy, dx))) {
                let m = means[(by + dy - 1) * bw + bx + dx - 1];
                for i in 0..3 {
                    c[i] += m[i] / 9.0;
                }
            }
            let y = luminance(c);
            if best.is_none_or(|(b, _)| y > b) {
                best = Some((y, c));
            }
        }
    }
    best.map(|(_, c)| c)
}

/// The least tint over `backdrop` at which scheme `s`'s `ink` reaches `INK_FLOOR` and its
/// `ink_dim` `DIM_FLOOR`, in [`SHELL_TINT`, `MOST`]; `SHELL_TINT` with nothing measured (a
/// live wallpaper with no still).
pub fn frost_tint(s: &Scheme, backdrop: Option<Backdrop>) -> f32 {
    least_tint(s, backdrop, SHELL_TINT)
}

/// The lock's veil: the least dim of `base` over its own frosted wallpaper (whose lightest
/// region is `backdrop`) at which the words set straight on it read as the shell's read on its
/// frost (`INK_FLOOR`, `DIM_FLOOR`), from `least` (its look's own dim) up to the frost's
/// densest. One measure for the lock and the shell: a light wallpaper dims the lock as far as
/// its clock and lines need, a dark one keeps its colour (GNOME dims its lock's picture to a
/// fixed 0.65, which greys a dark wallpaper and leaves white text thin over snow).
pub fn veil(s: &Scheme, backdrop: Option<Backdrop>, least: f32) -> f32 {
    least_tint(s, backdrop, least.min(MOST)).max(least)
}

/// The least tint from `from` (steps of .01, at most `MOST`) that holds the floors.
fn least_tint(s: &Scheme, backdrop: Option<Backdrop>, from: f32) -> f32 {
    let Some(b) = backdrop else {
        return from;
    };
    let rgb = |c: Color| [c.r, c.g, c.b];
    let base = rgb(s.base);
    let over = |t: f32| -> [f32; 3] { std::array::from_fn(|i| base[i] * t + b[i] * (1.0 - t)) };
    let holds = |t: f32| {
        apca(rgb(s.ink), over(t)).abs() >= INK_FLOOR
            && apca(rgb(s.ink_dim), over(t)).abs() >= DIM_FLOOR
    };
    let mut t = from;
    while t < MOST {
        if holds(t) {
            return t;
        }
        t += 0.01;
    }
    MOST
}

/// APCA-W3 (0.0.98G-4g) luminance of an sRGB colour.
fn luminance(c: [f32; 3]) -> f32 {
    let l = |v: f32| v.clamp(0.0, 1.0).powf(2.4);
    0.212_672_9 * l(c[0]) + 0.715_152_2 * l(c[1]) + 0.072_175 * l(c[2])
}

/// APCA-W3 lightness contrast of `text` on `bg` (sRGB), ×100: negative for light text.
fn apca(text: [f32; 3], bg: [f32; 3]) -> f32 {
    let clamp = |y: f32| {
        if y < 0.022 {
            y + (0.022 - y).powf(1.414)
        } else {
            y
        }
    };
    let (yt, yb) = (clamp(luminance(text)), clamp(luminance(bg)));
    if (yb - yt).abs() < 0.0005 {
        return 0.0;
    }
    let lc = if yb > yt {
        let s = (yb.powf(0.56) - yt.powf(0.57)) * 1.14;
        if s < 0.1 { 0.0 } else { s - 0.027 }
    } else {
        let s = (yb.powf(0.65) - yt.powf(0.62)) * 1.14;
        if s > -0.1 { 0.0 } else { s + 0.027 }
    };
    lc * 100.0
}

/// How far a lifted surface's shadow reaches past its box: above (less its fall), to each side
/// and below (more its fall). A surface holding one is this much larger than its card.
pub fn lift_reach() -> (f32, f32, f32) {
    // As kestrel-scene's shadow reaches: twice its blur.
    let r = (tok::LIFT_BLUR * 2.0).ceil();
    ((r - tok::LIFT_FALL).max(0.0), r, r + tok::LIFT_FALL)
}
