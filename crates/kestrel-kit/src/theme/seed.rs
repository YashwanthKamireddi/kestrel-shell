//! Finds a wallpaper's characteristic colour: the hue that the most colourful, well-lit pixels
//! agree on, and how saturated that hue is.

use super::Seed;
use super::color::Oklch;

const BUCKETS: usize = 36;

/// The colours Material You would offer for this picture (Celebi quantizer + score, as
/// Android's wallpaper colours: up to `MAX_CHOICES`, their hues set apart), best first,
/// 0xRRGGBB.
fn material_sources(img: &image::DynamicImage) -> Vec<u32> {
    use material_colors::color::Rgb;
    use material_colors::quantize::{Quantizer, QuantizerCelebi};
    let small = img
        .resize(128, 128, image::imageops::FilterType::Triangle)
        .to_rgb8();
    let pixels: Vec<Rgb> = small.pixels().map(|p| Rgb::new(p[0], p[1], p[2])).collect();
    let q = QuantizerCelebi::quantize(&pixels, 128);
    // Asked for more than offered: the near-greys among them are left out after.
    material_colors::score::Score::score(
        &q.color_to_count,
        Some(2 * super::MAX_CHOICES),
        None,
        None,
    )
    .into_iter()
    .filter(|s| colourful(s.red, s.green, s.blue))
    .take(super::MAX_CHOICES)
    .map(|s| (u32::from(s.red) << 16) | (u32::from(s.green) << 8) | u32::from(s.blue))
    .collect()
}

/// The least strength (OKLCH chroma) a colour Material scores must have to be one of the
/// wallpaper's colours: a near-grey's hue is noise. Material scores by area, so a dark studio
/// photo's grey (#1d1b21, chroma .012) came first over its red car (#f60d0f), and its faint
/// violet, made vivid, gave a red wallpaper a purple accent (a report 2026-12-15). The same
/// floor as this file's own count of the picture's colour (`seed_from_image`: pixels under .03
/// are grey).
const COLOURFUL: f32 = 0.04;

fn colourful(r: u8, g: u8, b: u8) -> bool {
    let c = Oklch::from_srgb(
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    c.c >= COLOURFUL
}

pub fn seed_from_image(img: &image::DynamicImage) -> Option<Seed> {
    let sources = material_sources(img);
    // None colourful: no source (the neutral accent a grey wallpaper gets, never Material's
    // fallback blue).
    let source = sources.first().copied();
    let mut choices = [0u32; super::MAX_CHOICES];
    for (c, s) in choices.iter_mut().zip(&sources) {
        *c = *s;
    }
    let n_choices = sources.len().min(super::MAX_CHOICES) as u8;
    let img = img.thumbnail(96, 96).to_rgb8();
    let mut weight = [0f32; BUCKETS];
    let mut hue_x = [0f32; BUCKETS];
    let mut hue_y = [0f32; BUCKETS];
    let mut chroma = [0f32; BUCKETS];
    let mut total = 0f32;
    for p in img.pixels() {
        let c = Oklch::from_srgb(
            f32::from(p[0]) / 255.0,
            f32::from(p[1]) / 255.0,
            f32::from(p[2]) / 255.0,
        );
        total += 1.0;
        // Ignore near-black, near-white and grey pixels; favour mid lightness.
        if c.c < 0.03 || c.l < 0.2 || c.l > 0.95 {
            continue;
        }
        let w = c.c * (1.0 - (c.l - 0.62).abs());
        let b = ((c.h / 360.0 * BUCKETS as f32) as usize).min(BUCKETS - 1);
        weight[b] += w;
        hue_x[b] += w * c.h.to_radians().cos();
        hue_y[b] += w * c.h.to_radians().sin();
        chroma[b] += w * c.c;
    }
    if total == 0.0 {
        return None;
    }
    // Score each bucket together with its neighbours, so a hue split across a boundary counts.
    let score = |i: usize| {
        weight[(i + BUCKETS - 1) % BUCKETS] * 0.5 + weight[i] + weight[(i + 1) % BUCKETS] * 0.5
    };
    let best = (0..BUCKETS).max_by(|&a, &b| score(a).total_cmp(&score(b)))?;
    // Colour must cover a meaningful part of the picture, otherwise it is a grey wallpaper.
    let coverage = score(best) / total;
    let idx = [(best + BUCKETS - 1) % BUCKETS, best, (best + 1) % BUCKETS];
    let (x, y, w, c): (f32, f32, f32, f32) = idx.iter().fold((0., 0., 0., 0.), |acc, &i| {
        (
            acc.0 + hue_x[i],
            acc.1 + hue_y[i],
            acc.2 + weight[i],
            acc.3 + chroma[i],
        )
    });
    Some(Seed {
        hue: y.atan2(x).to_degrees().rem_euclid(360.0),
        chroma: if w > 0.0 { c / w } else { 0.0 },
        coverage,
        source,
        choices,
        n_choices,
    })
}
