//! A video picture's colour made right for the screen, on the GPU: its two planes (luma, and
//! the interleaved chroma) sampled at their full precision (10-bit P010 or 8-bit NV12), turned
//! into RGB by the clip's own matrix and range, and then, by what the clip is:
//!
//! - SDR in BT.709/BT.601: drawn as it is (the screen is an SDR BT.709 one).
//! - SDR in BT.2020: linearised (BT.1886), gamut mapped to BT.709, encoded again.
//! - HDR (PQ or HLG): linearised to absolute light (PQ's EOTF; HLG's inverse OETF and the
//!   BT.2100 OOTF for a 1000 cd/m² display), tone mapped to SDR white (203 cd/m², ITU-R
//!   BT.2408), gamut mapped from BT.2020 to BT.709, and encoded for the screen with a pure 2.2
//!   gamma (libplacebo's `pl_color_space_monitor`: what a monitor that does not say is taken to
//!   be).
//!
//! The colour mapping is libplacebo's (v7.387, what mpv's default `vo_gpu_next` renders with:
//! `src/shaders/colorspace.c` `pl_shader_color_map_ex`, `src/tone_mapping.c`,
//! `src/gamut_mapping.c`), ported without its LUTs (each curve is evaluated in the shader):
//!
//! - Tone curve: ITU-R BT.2390-4's EETF in PQ space (`bt2390`: a hermite spline above the knee
//!   `ks = 1.5 maxLum - 0.5`, the ITU's offset of 0.5; black point adaptation to the target's
//!   black, SDR white / 1000).
//! - Applied as libplacebo applies it: per cone in an LMS space (Hunt-Pointer-Estevez with 4 %
//!   crosstalk, `pl_ipt_rgb2lms`), blended at its default film strength 0.3 with the
//!   chromaticity-preserving gain of the brightest channel, the cone's own weight growing as the
//!   shoulder compresses (the "film response": highlights whiten as film does, mid-tones keep
//!   their hue).
//! - Gamut mapping: libplacebo's `desaturate`: in IPT (Ebner & Fairchild, PQ-encoded LMS), the
//!   intensity and hue kept, chroma reduced (bisection) until the colour is inside BT.709.
//! - Source peak as libplacebo infers it (`pl_color_space_nominal_luma_ex`): the mastering
//!   display's peak, else MaxCLL, else 10000 cd/m² for PQ and 1000 cd/m² for HLG; its black the
//!   mastering display's. Where the GPU runs compute shaders, each picture's light is measured
//!   instead (`gpu::peak`, libplacebo's `pl_shader_detect_peak`, on in mpv by default), and
//!   with the measurement come libplacebo's dynamic target (a bright scene trades a little
//!   exposure for highlight room) and its mastering-peak soft clip (`tone`).
//!
//! Measured against libplacebo itself (ffmpeg's `libplacebo` filter, the test below): within a
//! few levels on greys and mid-tones; saturated highlights differ by up to ~20 of 255.
//!
//! The result is ordered-dithered (8x8 Bayer) to the 8-bit surface it is drawn on, so a
//! 10-bit gradient does not band.
//!
//! On a screen that takes HDR itself (the compositor's `wp-color-management-v1` says its
//! preferred transfer is PQ), a PQ or HLG clip is not tone mapped: its R'G'B' (still PQ or
//! HLG, BT.2020) is drawn onto a 10-bit surface described as what it is (HDR10 with the clip's
//! mastering metadata, or HLG) (`Grade::passthrough`, `Target::describe_hdr`), as mpv's
//! `--target-colorspace-hint` does.

use glow::HasContext;
use kestrel_video::colour::{Colour, Matrix, Primaries, Transfer};

/// SDR white in cd/m² (ITU-R BT.2408; libplacebo's `PL_COLOR_SDR_WHITE`, mpv's
/// `MP_REF_WHITE`).
pub const SDR_WHITE: f32 = 203.0;

/// An SDR screen's contrast (libplacebo's `PL_COLOR_SDR_CONTRAST`): its black is white / 1000.
const SDR_CONTRAST: f64 = 1000.0;

/// libplacebo's `film_strength` default.
pub(crate) const FILM: f32 = 0.3;

/// What the shader does with a picture (its `u_mode`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// SDR in the screen's primaries: the decoded R'G'B' as it is.
    Sdr = 0,
    /// SDR in wider primaries (BT.2020): linear, gamut mapped, encoded again.
    SdrWide = 1,
    Pq = 2,
    Hlg = 3,
}

/// How a decode buffer's samples are read (`kestrel_video::Format`): how they are laid out (the
/// shader's `u_layout`), how many bits a sample holds, and what code a sample is per 1.0 the
/// texture unit returns.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Store {
    /// 0: a luma and a half-size interleaved chroma texture; 1: packed 4:2:2 (a texel is
    /// Y0 U Y1 V); 2: packed 4:4:4 read as V U Y (XYUV); 3: packed 4:4:4 read as U Y V (Y410,
    /// Y412).
    pub layout: i32,
    pub bits: u8,
    /// A sample's code is the texture's value times this: 255 for 8 bits, 1023 for Y410's
    /// 10-bit fields, 65535 / 2^(16 - bits) for bits in the top of a 16-bit word.
    pub k: f32,
}

impl Store {
    pub fn of(f: kestrel_video::Format) -> Store {
        use kestrel_video::Layout;
        let layout = match (f.layout, &f.fourcc.to_le_bytes()) {
            (Layout::TwoPlanes, _) => 0,
            (Layout::Packed422, _) => 1,
            (Layout::Packed444, b"XYUV") => 2,
            (Layout::Packed444, _) => 3,
        };
        let k = match (f.bits, &f.fourcc.to_le_bytes()) {
            (8, _) => 255.0,
            (_, b"Y410") => 1023.0,
            (b, _) => 65535.0 / f32::from(1u16 << (16 - b)),
        };
        Store {
            layout,
            bits: f.bits,
            k,
        }
    }

    /// 8-bit NV12, what the driver's own conversion draws when nothing else is needed.
    pub fn nv12() -> Store {
        Store::of(kestrel_video::Format::ALL[0])
    }
}

/// The uniforms that make one clip's pictures right (`Grade::of`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Grade {
    pub mode: Mode,
    /// How its samples are read (`Store::layout`).
    pub layout: i32,
    /// YCbCr (as sampled, 0..1 of the storage) to R'G'B': `rgb = yuv * m - off`.
    pub yuv: [[f32; 3]; 3],
    pub off: [f32; 3],
    /// Linear source RGB to LMS, and back; LMS to linear BT.709 RGB.
    pub rgb2lms: [[f32; 3]; 3],
    pub lms2rgb: [[f32; 3]; 3],
    pub lms2out: [[f32; 3]; 3],
    /// The source's peak in cd/m² (the tone curve's input range).
    pub peak: f32,
    /// The tone curve (`tone`): the shader's `Tone` block.
    pub tone: [[f32; 4]; 4],
    /// What the tone curve is made from, for a measured curve (`gpu::peak`).
    pub range: Range,
    /// Ordered dither to this many levels a channel: 255 for an 8-bit surface, 1023 for a
    /// 10-bit one; 0: none (exact comparisons in tests).
    pub dither: f32,
}

/// Luma coefficients (Kr, Kb) of a YCbCr matrix.
fn kr_kb(m: Matrix) -> (f32, f32) {
    match m {
        Matrix::Bt601 => (0.299, 0.114),
        Matrix::Bt2020 => (0.2627, 0.0593),
        Matrix::Bt709 | Matrix::Unknown => (0.2126, 0.0722),
    }
}

/// CIE xy of red, green, blue and white (D65) of a set of primaries.
fn xy(p: Primaries) -> [[f64; 2]; 4] {
    match p {
        Primaries::Bt2020 => [
            [0.708, 0.292],
            [0.170, 0.797],
            [0.131, 0.046],
            [0.3127, 0.3290],
        ],
        Primaries::Bt601 => [
            [0.630, 0.340],
            [0.310, 0.595],
            [0.155, 0.070],
            [0.3127, 0.3290],
        ],
        Primaries::Bt709 | Primaries::Unknown => [
            [0.640, 0.330],
            [0.300, 0.600],
            [0.150, 0.060],
            [0.3127, 0.3290],
        ],
    }
}

type M3 = [[f64; 3]; 3];

fn mul(a: &M3, b: &M3) -> M3 {
    let mut o = [[0.0; 3]; 3];
    for (i, row) in o.iter_mut().enumerate() {
        for (j, v) in row.iter_mut().enumerate() {
            *v = (0..3).map(|k| a[i][k] * b[k][j]).sum();
        }
    }
    o
}

fn invert(m: &M3) -> M3 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    let det = a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g);
    let s = 1.0 / det;
    [
        [
            (e * i - f * h) * s,
            (c * h - b * i) * s,
            (b * f - c * e) * s,
        ],
        [
            (f * g - d * i) * s,
            (a * i - c * g) * s,
            (c * d - a * f) * s,
        ],
        [
            (d * h - e * g) * s,
            (b * g - a * h) * s,
            (a * e - b * d) * s,
        ],
    ]
}

fn f32s(m: &M3) -> [[f32; 3]; 3] {
    m.map(|r| r.map(|v| v as f32))
}

/// RGB to XYZ for primaries `p` (the standard derivation: SMPTE RP 177).
fn rgb_to_xyz(p: Primaries) -> M3 {
    let c = xy(p);
    let col = |[x, y]: [f64; 2]| [x / y, 1.0, (1.0 - x - y) / y];
    let (r, g, b, w) = (col(c[0]), col(c[1]), col(c[2]), col(c[3]));
    let m = [[r[0], g[0], b[0]], [r[1], g[1], b[1]], [r[2], g[2], b[2]]];
    let s = invert(&m);
    let sw = [
        s[0][0] * w[0] + s[0][1] * w[1] + s[0][2] * w[2],
        s[1][0] * w[0] + s[1][1] * w[1] + s[1][2] * w[2],
        s[2][0] * w[0] + s[2][1] * w[1] + s[2][2] * w[2],
    ];
    let mut out = m;
    for row in &mut out {
        for (j, v) in row.iter_mut().enumerate() {
            *v *= sw[j];
        }
    }
    out
}

/// Linear RGB in `from` primaries to linear RGB in `to` (same white: relative colorimetric).
pub fn gamut(from: Primaries, to: Primaries) -> [[f32; 3]; 3] {
    f32s(&mul(&invert(&rgb_to_xyz(to)), &rgb_to_xyz(from)))
}

/// Linear RGB to LMS (libplacebo's `pl_ipt_rgb2lms`: Hunt-Pointer-Estevez cone responses for
/// D65 with 4 % crosstalk between the cones).
fn rgb_to_lms(p: Primaries) -> M3 {
    let hpe = [
        [0.40024, 0.70760, -0.08081],
        [-0.22630, 1.16532, 0.04570],
        [0.0, 0.0, 0.91822],
    ];
    let c = 0.04;
    let crosstalk = [
        [1.0 - 2.0 * c, c, c],
        [c, 1.0 - 2.0 * c, c],
        [c, c, 1.0 - 2.0 * c],
    ];
    mul(&mul(&crosstalk, &hpe), &rgb_to_xyz(p))
}

/// SMPTE ST 2084's inverse EOTF: linear light (1.0 = 10000 cd/m²) to its signal.
pub fn pq(l: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;
    let p = l.max(0.0).powf(M1);
    ((C1 + C2 * p) / (1.0 + C3 * p)).powf(M2)
}

/// SMPTE ST 2084's EOTF.
pub fn pq_inv(e: f64) -> f64 {
    const M1: f64 = 2610.0 / 16384.0;
    const M2: f64 = 2523.0 / 4096.0 * 128.0;
    const C1: f64 = 3424.0 / 4096.0;
    const C2: f64 = 2413.0 / 4096.0 * 32.0;
    const C3: f64 = 2392.0 / 4096.0 * 32.0;
    let p = e.max(0.0).powf(1.0 / M2);
    ((p - C1).max(0.0) / (C2 - C3 * p)).powf(1.0 / M1)
}

/// libplacebo's `bt2390` curve (PQ in, PQ out), with its input and target ranges in PQ.
pub fn bt2390(x: f64, t: &[[f32; 4]]) -> f64 {
    let [in_min, in_max, out_min, out_max] = t[0].map(f64::from);
    let [ks, bp, gain, _] = t[1].map(f64::from);
    let range = in_max - in_min;
    let resc = |v: f64| (v - in_min) / range;
    let (minl, maxl) = (resc(out_min), resc(out_max));
    let mut x = resc(x.clamp(in_min, in_max));
    if ks < 1.0 && x >= ks {
        let tb = (x - ks) / (1.0 - ks);
        let (tb2, tb3) = (tb * tb, tb * tb * tb);
        x = (2.0 * tb3 - 3.0 * tb2 + 1.0) * ks
            + (tb3 - 2.0 * tb2 + tb) * (1.0 - ks)
            + (-2.0 * tb3 + 3.0 * tb2) * maxl;
    }
    if x < 1.0 {
        x += minl * (1.0 - x).max(0.0).powf(bp);
        x = gain * (x - minl) + minl;
    }
    (x * range + in_min).clamp(out_min, out_max)
}

/// libplacebo's tone constants (`PL_TONE_MAP_CONSTANTS`): the film response's knee between
/// these fractions of the input range, at the scene's average when it is known.
pub(crate) const KNEE_DEFAULT: f64 = 0.4;
pub(crate) const KNEE_MINIMUM: f64 = 0.1;
pub(crate) const KNEE_MAXIMUM: f64 = 0.8;
/// The ITU's knee offset (libplacebo's default for this curve is 1.0).
pub(crate) const KNEE_OFFSET: f64 = 0.5;

/// What a clip's tone curve is made from besides its measured light: all in PQ (0..1 of
/// 10000 cd/m²) but the mastering peak.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Range {
    /// The source's black.
    pub in_min: f32,
    /// The source's peak as its metadata says (or the transfer's nominal peak).
    pub in_max: f32,
    /// The screen's black and SDR white.
    pub out_min: f32,
    pub out_max: f32,
    /// The mastering display's peak in cd/m² (0: not said).
    pub master: f32,
}

/// A clip's light as measured and smoothed (`gpu::peak`'s state, libplacebo's
/// `sh_color_map_obj.peak`), in PQ.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Measured {
    pub avg_pq: f32,
    pub max_pq: f32,
    pub scene_avg_pq: f32,
    pub scene_max_pq: f32,
    pub max_y_pq: f32,
}

fn pq_nits(p: f64) -> f64 {
    pq_inv(p) * 1e4
}

fn nits_pq(n: f64) -> f64 {
    pq(n / 1e4)
}

fn smoothstep(a: f64, b: f64, x: f64) -> f64 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The tone curve's uniforms (the shader's `Tone` block) for `r`, with what was measured:
/// libplacebo 7.387's `pl_shader_color_map_ex` for its BT.2390 curve. Measured, the source
/// peak is the measured one (`PL_HDR_METADATA_ANY` takes the measured CIE Y over the
/// static metadata), at least the brightest channel's (`scene_max`), and the film knee sits
/// at the scene's average; a scene whose average is far above SDR white is tone mapped into
/// a virtual target and dimmed by the exposure that is left (the dynamic target); and a
/// mastering peak is trusted for a soft clip while the scene stays under it.
/// `gpu::peak`'s finalize shader is this, on the GPU (tested against it).
///
/// The block: `t[0]` input min, max, target min, max; `t[1]` the knee `ks`, the black
/// point's exponent and gain, the film knee (linear); `t[2]` the film knee's gain, the film
/// strength, the flare (target black, linear), whether to tone map; `t[3]` the exposure,
/// the mastering clip's strength and peak (1.0 = SDR white).
pub fn tone(r: &Range, m: Option<&Measured>) -> [[f32; 4]; 4] {
    let (in_min, out_min_phys) = (f64::from(r.in_min), f64::from(r.out_min));
    let mut out_max = f64::from(r.out_max);
    let mut out_min = out_min_phys;
    let (mut in_max, mut avg) = (f64::from(r.in_max), 0.0);
    let mut scene_avg = 0.0;
    if let Some(m) = m {
        // `pl_get_detected_hdr_metadata`: the CIE Y peak no higher than the maxRGB one.
        let hdr_min = nits_pq(1e-6);
        in_max = f64::from(m.max_y_pq.min(m.max_pq)).clamp(hdr_min, 1.0);
        avg = f64::from(m.avg_pq);
        if avg > 0.0 {
            avg = avg.clamp(in_min, in_max);
        }
        in_max = in_max.max(out_max);
        let scene_max = pq_nits(f64::from(m.scene_max_pq));
        if scene_max > 0.0 {
            in_max = in_max.max(nits_pq(scene_max));
        }
        scene_avg = pq_nits(f64::from(m.scene_avg_pq));
    } else {
        in_max = in_max.max(out_max);
    }
    // The dynamic target: a smooth maximum of the screen's peak and a fixed PQ distance under
    // the scene's average, the rest of the way to the screen's peak as an exposure.
    let mut exposure = 1.0;
    if scene_avg > 0.0 && in_max > out_max + 1e-4 {
        let (p, s) = (out_max, in_max);
        let (u, v) = (p, nits_pq(scene_avg) - 0.09);
        let t = (0.5 * (u + v) + (0.5 * (u - v)).hypot(0.04)).clamp(p, s);
        if t > p + 1e-4 && t < s - 1e-4 {
            exposure = pq_nits(p) / pq_nits(t);
            out_max = t;
            out_min = nits_pq(pq_nits(out_min_phys) / exposure);
        }
    }
    let range = in_max - in_min;
    let (minl, maxl) = ((out_min - in_min) / range, (out_max - in_min) / range);
    let ks = (1.0 + KNEE_OFFSET) * maxl - KNEE_OFFSET;
    let bp = if minl > 0.0 {
        (1.0 / minl).min(4.0)
    } else {
        4.0
    };
    let gain = if maxl < 1.0 {
        1.0 / (1.0 + minl / maxl * (1.0 - maxl).powf(bp))
    } else {
        1.0
    };
    let mut t = [
        [in_min, in_max, out_min, out_max].map(|v| v as f32),
        [ks as f32, bp as f32, gain as f32, 0.0],
        [0.0; 4],
        [0.0; 4],
    ];
    let mix = |a: f64| in_min + range * a;
    let knee =
        if avg > 0.0 { avg } else { mix(KNEE_DEFAULT) }.clamp(mix(KNEE_MINIMUM), mix(KNEE_MAXIMUM));
    let flare = pq_inv(out_min);
    let knee_in = pq_inv(knee);
    let knee_out = pq_inv(bt2390(knee, &t));
    t[1][3] = knee_in as f32;
    let tone_map = in_max > out_max + 1e-6 || exposure != 1.0;
    t[2] = [
        ((knee_out - flare).max(1e-9) / knee_in.max(1e-9)) as f32,
        FILM,
        flare as f32,
        if tone_map { 1.0 } else { 0.0 },
    ];
    // The mastering peak's soft clip, trusted while the measured scene stays under it.
    let master = f64::from(r.master);
    let clip = match m {
        Some(m) if master > 0.0 && master < 9999.0 && m.max_y_pq > 0.0 => {
            1.0 - smoothstep(1.1, 1.4, pq_nits(f64::from(m.max_y_pq)) / master)
        }
        _ => 0.0,
    };
    t[3] = [
        exposure as f32,
        clip as f32,
        (master / f64::from(SDR_WHITE)) as f32,
        0.0,
    ];
    t
}

impl Grade {
    /// What makes `colour`'s pictures right, stored as `store` says.
    pub fn of(colour: &Colour, store: Store) -> Grade {
        // Codes from what the texture unit returns (`t` in 0..1): a code is t * k (P010's ten
        // bits sit in the top of sixteen: t * 65535 / 64; an 8-bit one t * 255). `shift`
        // scales 8-bit levels to the depth's (studio black 16 is 64 in 10 bits, 256 in 12).
        let top = f32::from((1u16 << store.bits) - 1);
        let (k, shift) = (store.k, f32::from(1u16 << (store.bits - 8)));
        // Y' and Cb, Cr (-0.5..0.5) = t * s - o, per H.273: studio range Y 16-235 and C 16-240
        // (8-bit levels), full range 0-top with chroma centred on top / 2 rounded up.
        let (ys, yo, cs, co) = if colour.full_range == Some(true) {
            let mid = (top + 1.0) / 2.0;
            (k / top, 0.0, k / top, mid / top)
        } else {
            (
                k / (219.0 * shift),
                16.0 / 219.0,
                k / (224.0 * shift),
                128.0 / 224.0,
            )
        };
        let (kr, kb) = kr_kb(colour.matrix);
        let kg = 1.0 - kr - kb;
        // R'G'B' from Y' and Cb, Cr in -0.5..0.5 (H.273's equations).
        let m = [
            [1.0, 0.0, 2.0 * (1.0 - kr)],
            [
                1.0,
                -2.0 * kb * (1.0 - kb) / kg,
                -2.0 * kr * (1.0 - kr) / kg,
            ],
            [1.0, 2.0 * (1.0 - kb), 0.0],
        ];
        // rgb = m * (s * v - o): fold the scales into the columns and the offsets into `off`.
        let s = [ys, cs, cs];
        let o = [yo, co, co];
        let mut yuv = [[0.0f32; 3]; 3];
        let mut off = [0.0f32; 3];
        for i in 0..3 {
            for j in 0..3 {
                yuv[i][j] = m[i][j] * s[j];
                off[i] += m[i][j] * o[j];
            }
        }
        let mode = match colour.transfer {
            Transfer::Pq => Mode::Pq,
            Transfer::Hlg => Mode::Hlg,
            _ if colour.primaries == Primaries::Bt2020 => Mode::SdrWide,
            _ => Mode::Sdr,
        };
        let primaries = match colour.primaries {
            Primaries::Unknown if colour.hdr() => Primaries::Bt2020,
            p => p,
        };
        let white = f64::from(SDR_WHITE);
        // libplacebo's inference: the mastering display's peak, else MaxCLL, else the
        // transfer's nominal peak.
        let (peak, black) = match mode {
            Mode::Pq | Mode::Hlg => {
                let m = colour.mastering;
                let peak = m
                    .map(|m| f64::from(m.max_luma))
                    .filter(|&l| l > 0.0)
                    .or(colour.max_cll.filter(|&c| c > 0).map(f64::from))
                    .unwrap_or(if mode == Mode::Pq { 10000.0 } else { 1000.0 });
                let black = m
                    .map(|m| f64::from(m.min_luma))
                    .filter(|&l| l > 0.0)
                    .unwrap_or(1e-6);
                (peak.clamp(white, 10000.0), black)
            }
            _ => (white, white / SDR_CONTRAST),
        };
        let out_black = white / SDR_CONTRAST;
        let range = Range {
            in_min: pq(black / 1e4) as f32,
            in_max: pq(peak / 1e4) as f32,
            out_min: pq(out_black / 1e4) as f32,
            out_max: pq(white / 1e4) as f32,
            master: colour.mastering.map_or(0.0, |m| m.max_luma).max(0.0),
        };
        let tone = tone(&range, None);
        let rgb2lms = rgb_to_lms(primaries);
        Grade {
            mode,
            layout: store.layout,
            yuv,
            off,
            rgb2lms: f32s(&rgb2lms),
            lms2rgb: f32s(&invert(&rgb2lms)),
            lms2out: f32s(&invert(&rgb_to_lms(Primaries::Bt709))),
            peak: peak as f32,
            tone,
            range,
            dither: 255.0,
        }
    }

    /// An HDR (PQ or HLG) clip for an HDR screen that takes it as it is
    /// (`Target::describe_hdr`): only turned into R'G'B', still PQ- or HLG-encoded BT.2020,
    /// onto a 10-bit surface. No tone or gamut mapping: the compositor and the screen do what
    /// they do with HDR.
    pub fn passthrough(colour: &Colour, store: Store) -> Grade {
        Grade {
            mode: Mode::Sdr,
            dither: 1023.0,
            ..Grade::of(colour, store)
        }
    }
}

/// Draws a picture's two planes through its `Grade` over the bound framebuffer's viewport.
pub struct Program {
    program: glow::Program,
    vao: glow::VertexArray,
    loc: [Option<glow::UniformLocation>; 11],
    /// The `Tone` block of a curve worked out here (`Grade::tone`); a measured one is
    /// `gpu::peak`'s buffer.
    tone: glow::Buffer,
}

/// The `Tone` block's binding point.
const TONE_BINDING: u32 = 0;

const VERTEX: &str = "#version 300 es
uniform vec4 u_src;
out vec2 v_uv;
void main() {
    vec2 p = vec2(float(gl_VertexID & 1), float(gl_VertexID >> 1));
    v_uv = mix(u_src.xy, u_src.zw, vec2(p.x, 1.0 - p.y));
    gl_Position = vec4(p * 2.0 - 1.0, 0.0, 1.0);
}
";

/// What the picture shader and `gpu::peak`'s measuring shader share: PQ, and a picture's
/// R'G'B' made linear (1.0 = SDR white) as the clip's transfer says.
pub(crate) const COMMON: &str = "
// SMPTE ST 2084, linear light 1.0 = 10000 cd/m2.
const float M1 = 2610.0 / 16384.0;
const float M2 = 2523.0 / 4096.0 * 128.0;
const float C1 = 3424.0 / 4096.0;
const float C2 = 2413.0 / 4096.0 * 32.0;
const float C3 = 2392.0 / 4096.0 * 32.0;
// SDR white (203 cd/m2) in PQ's 10000.
const float WHITE = 203.0 / 10000.0;

vec3 pq_enc(vec3 l) {
    vec3 p = pow(max(l, 0.0), vec3(M1));
    return pow((C1 + C2 * p) / (1.0 + C3 * p), vec3(M2));
}
vec3 pq_dec(vec3 e) {
    vec3 p = pow(max(e, 0.0), vec3(1.0 / M2));
    return pow(max(p - C1, 0.0) / (C2 - C3 * p), vec3(1.0 / M1));
}

// A picture's Y'CbCr at `uv` (0..1 of the picture) as stored (`Store::layout`, `u_layout`):
// - 0: luma and a half-size chroma texture, chroma sited left of its two luma columns
//   (MPEG-2's and H.264/HEVC/VP9/AV1's default), half a luma pixel left of where the half-size
//   plane's texel centres fall;
// - 1: packed 4:2:2, a texel Y0 U Y1 V for a pixel pair: luma and the left-sited chroma each
//   interpolated bilinearly from the samples themselves (filtering the packed texels would mix
//   Y0 with Y1);
// - 2, 3: packed 4:4:4, a texel a pixel: V U Y (XYUV) or U Y V (Y410, Y412).
float luma422(highp sampler2D t, int x, int y) {
    ivec2 s = textureSize(t, 0);
    x = clamp(x, 0, 2 * s.x - 1);
    vec4 p = texelFetch(t, ivec2(x >> 1, clamp(y, 0, s.y - 1)), 0);
    return (x & 1) == 0 ? p.r : p.b;
}
vec2 chroma422(highp sampler2D t, int x, int y) {
    ivec2 s = textureSize(t, 0);
    vec4 p = texelFetch(t, ivec2(clamp(x, 0, s.x - 1), clamp(y, 0, s.y - 1)), 0);
    return p.ga;
}
vec3 sample_yuv(highp sampler2D ty, highp sampler2D tuv, vec2 uv) {
    if (u_layout == 0) {
        vec2 sited = uv + vec2(0.5 / float(textureSize(ty, 0).x), 0.0);
        return vec3(textureLod(ty, uv, 0.0).r, textureLod(tuv, sited, 0.0).rg);
    }
    if (u_layout >= 2) {
        vec4 t = textureLod(ty, uv, 0.0);
        return u_layout == 2 ? t.bgr : t.grb;
    }
    ivec2 s = textureSize(ty, 0);
    vec2 p = uv * vec2(float(2 * s.x), float(s.y)) - 0.5;
    ivec2 i = ivec2(floor(p));
    vec2 f = p - vec2(i);
    float y0 = mix(luma422(ty, i.x, i.y), luma422(ty, i.x + 1, i.y), f.x);
    float y1 = mix(luma422(ty, i.x, i.y + 1), luma422(ty, i.x + 1, i.y + 1), f.x);
    // Chroma sample c sits on luma column 2c.
    float cxf = (p.x) * 0.5;
    int cx = int(floor(cxf));
    float fc = cxf - float(cx);
    vec2 c0 = mix(chroma422(ty, cx, i.y), chroma422(ty, cx + 1, i.y), fc);
    vec2 c1 = mix(chroma422(ty, cx, i.y + 1), chroma422(ty, cx + 1, i.y + 1), fc);
    return vec3(mix(y0, y1, f.y), mix(c0, c1, f.y));
}

// R'G'B' (0..1) to linear light, 1.0 = SDR white: PQ (mode 2) or HLG (mode 3; its inverse
// OETF to scene light, then the BT.2100 OOTF for a 1000 cd/m2 display, system gamma 1.2, on
// BT.2020 luminance).
vec3 linearize(vec3 c, int mode) {
    if (mode == 2) return pq_dec(c) / WHITE;
    const float A = 0.17883277;
    const float B = 0.28466892;
    const float C = 0.55991073;
    c = mix(c * c / 3.0, (exp((c - C) / A) + B) / 12.0, vec3(greaterThan(c, vec3(0.5))));
    float ys = dot(vec3(0.2627, 0.6780, 0.0593), c);
    return c * 1000.0 * pow(max(ys, 1e-6), 0.2) / 203.0;
}
";

const FRAGMENT_HEAD: &str = "#version 300 es
precision highp float;
precision highp int;
uniform highp sampler2D u_y;
uniform highp sampler2D u_uv;
uniform mat3 u_yuv;
uniform vec3 u_off;
uniform int u_mode;
uniform int u_layout;
uniform mat3 u_rgb2lms;
uniform mat3 u_lms2rgb;
uniform mat3 u_lms2out;
// `tone` / `gpu::peak`: the curve, its film response, the exposure and mastering clip.
layout(std140) uniform Tone {
    vec4 u_t0;
    vec4 u_t1;
    vec4 u_t2;
    vec4 u_t3;
};
uniform float u_dither;
in vec2 v_uv;
out vec4 o;
";

const FRAGMENT: &str = "
// libplacebo's bt2390 (src/tone_mapping.c), PQ in and out; u_t0: input min, max, target
// min, max; u_t1.xyz: ks, the black point's exponent and gain.
vec3 eetf(vec3 x) {
    float range = u_t0.y - u_t0.x;
    float minl = (u_t0.z - u_t0.x) / range;
    float maxl = (u_t0.w - u_t0.x) / range;
    float ks = u_t1.x;
    x = (clamp(x, u_t0.x, u_t0.y) - u_t0.x) / range;
    if (ks < 1.0) {
        vec3 tb = (x - ks) / (1.0 - ks);
        vec3 tb2 = tb * tb;
        vec3 tb3 = tb2 * tb;
        vec3 pb = (2.0 * tb3 - 3.0 * tb2 + 1.0) * ks + (tb3 - 2.0 * tb2 + tb) * (1.0 - ks)
            + (-2.0 * tb3 + 3.0 * tb2) * maxl;
        x = mix(x, pb, vec3(greaterThanEqual(x, vec3(ks))));
    }
    vec3 lifted = x + minl * pow(max(1.0 - x, 0.0), vec3(u_t1.y));
    lifted = u_t1.z * (lifted - minl) + minl;
    x = mix(x, lifted, vec3(lessThan(x, vec3(1.0))));
    return clamp(x * range + u_t0.x, u_t0.z, u_t0.w);
}

// libplacebo's tone mapping (src/shaders/colorspace.c): the curve per cone in LMS, blended
// with the brightest channel's gain by the film response. `c`: linear source RGB, 1.0 = SDR
// white; returns the same units.
vec3 tone_map(vec3 c) {
    vec3 lms = u_rgb2lms * c;
    vec3 tm_o = pq_dec(eetf(pq_enc(lms * WHITE)));
    float fl = u_t2.z;
    float lx = clamp(WHITE * max(c.r, max(c.g, c.b)), 0.0, 1.0);
    float ox = pq_dec(eetf(pq_enc(vec3(lx)))).x;
    float ga = max(ox - fl, 0.0) / max(lx, 1e-9);
    float u = lx > u_t1.w ? clamp(1.0 - ga / u_t2.x, 0.0, 1.0) : 0.0;
    u *= u;
    vec3 s = clamp(lms / max(max(lms.x, max(lms.y, lms.z)), 1e-9), 0.0, 1.0);
    vec3 w = u_t2.y * mix(s, vec3(1.0), u);
    vec3 r = mix(lms * (ga * WHITE), tm_o - vec3(fl), w);
    // The dynamic target's exposure (1.0 without one).
    return u_t3.x * (u_lms2rgb * (vec3(fl) + r)) / WHITE;
}

// libplacebo's mastering-peak soft clip: channels above 95 % of the mastering display's
// peak (u_t3.z, 1.0 = SDR white) folded back towards it, by its trust (u_t3.y).
vec3 mastering_clip(vec3 c) {
    vec3 n = c / u_t3.z;
    vec3 t = max(n - vec3(0.95), 0.0) / 0.05;
    n = min(n, vec3(0.95)) + 0.05 * t / (1.0 + t);
    return mix(c, u_t3.z * n, u_t3.y);
}

// IPT (Ebner & Fairchild) on PQ-encoded LMS.
const mat3 LMS2IPT = mat3(0.4000, 4.4550, 0.8056, 0.4000, -4.8510, 0.3572, 0.2000, 0.3960,
    -1.1628);
const mat3 IPT2LMS = mat3(1.0, 1.0, 1.0, 0.0975689, -0.1138760, 0.0326151, 0.205226,
    0.133217, -0.676887);

vec3 ipt_to_out(vec3 ipt) {
    return u_lms2out * pq_dec(IPT2LMS * ipt) / WHITE;
}

bool inside(vec3 c) {
    return all(greaterThanEqual(c, vec3(-1e-4))) && all(lessThanEqual(c, vec3(1.0 + 1e-4)));
}

// libplacebo's `desaturate` gamut mapping (src/gamut_mapping.c): intensity and hue kept, the
// chroma halved towards the largest that fits BT.709. `c`: linear source RGB (1.0 = SDR
// white); returns linear BT.709.
vec3 gamut_map(vec3 c) {
    vec3 ipt = LMS2IPT * pq_enc(u_rgb2lms * c * WHITE);
    vec3 out_c = ipt_to_out(ipt);
    if (inside(out_c)) return out_c;
    float lo = 0.0;
    float hi = 1.0;
    for (int i = 0; i < 14; i++) {
        float mid = 0.5 * (lo + hi);
        if (inside(ipt_to_out(vec3(ipt.x, ipt.yz * mid)))) lo = mid; else hi = mid;
    }
    return ipt_to_out(vec3(ipt.x, ipt.yz * lo));
}

// An 8x8 Bayer threshold in -0.5..0.5 from the pixel's place.
float bayer(ivec2 p) {
    int x = p.x & 7;
    int y = p.y & 7;
    int v = 0;
    int xy = x ^ y;
    for (int b = 0; b < 3; b++) {
        v |= ((xy >> b) & 1) << (5 - 2 * b);
        v |= ((y >> b) & 1) << (4 - 2 * b);
    }
    return (float(v) + 0.5) / 64.0 - 0.5;
}

void main() {
    vec3 yuv = sample_yuv(u_y, u_uv, v_uv);
    vec3 c = clamp(u_yuv * yuv - u_off, 0.0, 1.0);
    if (u_mode != 0) {
        if (u_mode == 1) {
            c = pow(c, vec3(2.4));
        } else {
            c = linearize(c, u_mode);
            if (u_t3.y > 1e-3) {
                c = mastering_clip(c);
            }
        }
        if (u_t2.w > 0.5) {
            c = tone_map(c);
        }
        c = clamp(gamut_map(c), 0.0, 1.0);
        c = pow(c, vec3(1.0 / (u_mode == 1 ? 2.4 : 2.2)));
    }
    if (u_dither > 0.0) {
        c += bayer(ivec2(gl_FragCoord.xy)) / u_dither;
    }
    o = vec4(c, 1.0);
}
";

const NAMES: [&str; 11] = [
    "u_src",
    "u_y",
    "u_uv",
    "u_yuv",
    "u_off",
    "u_mode",
    "u_rgb2lms",
    "u_lms2rgb",
    "u_lms2out",
    "u_dither",
    "u_layout",
];

impl Program {
    pub fn new(gl: &glow::Context) -> Result<Program, String> {
        // SAFETY: GL calls on the current context.
        unsafe {
            let program = gl.create_program()?;
            let mut shaders = Vec::new();
            let fragment = format!("{FRAGMENT_HEAD}{COMMON}{FRAGMENT}");
            for (kind, src) in [
                (glow::VERTEX_SHADER, VERTEX),
                (glow::FRAGMENT_SHADER, fragment.as_str()),
            ] {
                let s = gl.create_shader(kind)?;
                gl.shader_source(s, src);
                gl.compile_shader(s);
                if !gl.get_shader_compile_status(s) {
                    let log = gl.get_shader_info_log(s);
                    gl.delete_shader(s);
                    for s in shaders {
                        gl.delete_shader(s);
                    }
                    gl.delete_program(program);
                    return Err(format!("colour shader: {log}"));
                }
                gl.attach_shader(program, s);
                shaders.push(s);
            }
            gl.link_program(program);
            for s in shaders {
                gl.detach_shader(program, s);
                gl.delete_shader(s);
            }
            if !gl.get_program_link_status(program) {
                let log = gl.get_program_info_log(program);
                gl.delete_program(program);
                return Err(format!("colour program: {log}"));
            }
            let vao = gl.create_vertex_array()?;
            if let Some(block) = gl.get_uniform_block_index(program, "Tone") {
                gl.uniform_block_binding(program, block, TONE_BINDING);
            }
            let tone = gl.create_buffer()?;
            gl.bind_buffer(glow::UNIFORM_BUFFER, Some(tone));
            gl.buffer_data_size(glow::UNIFORM_BUFFER, 64, glow::DYNAMIC_DRAW);
            gl.bind_buffer(glow::UNIFORM_BUFFER, None);
            Ok(Program {
                loc: NAMES.map(|n| gl.get_uniform_location(program, n)),
                program,
                vao,
                tone,
            })
        }
    }

    /// Draws the picture in `y` (and its chroma `uv`, when in two planes), its `src` part (0..1,
    /// x0 y0 x1 y1), made right by `grade`, over the bound framebuffer's viewport; its tone
    /// curve the measured one in `measured` (`gpu::peak::Peak::tone`), else the grade's own.
    pub fn draw(
        &self,
        gl: &glow::Context,
        y: glow::Texture,
        uv: Option<glow::Texture>,
        src: [f32; 4],
        grade: &Grade,
        measured: Option<glow::Buffer>,
    ) {
        let l = &self.loc;
        // Column-major for GL: transpose the row-major matrices.
        let cols = |m: &[[f32; 3]; 3]| {
            [
                m[0][0], m[1][0], m[2][0], m[0][1], m[1][1], m[2][1], m[0][2], m[1][2], m[2][2],
            ]
        };
        // SAFETY: GL calls on the context that made the program and the textures.
        unsafe {
            gl.use_program(Some(self.program));
            gl.uniform_4_f32(l[0].as_ref(), src[0], src[1], src[2], src[3]);
            gl.uniform_1_i32(l[1].as_ref(), 0);
            gl.uniform_1_i32(l[2].as_ref(), 1);
            gl.uniform_matrix_3_f32_slice(l[3].as_ref(), false, &cols(&grade.yuv));
            let [a, b, c] = grade.off;
            gl.uniform_3_f32(l[4].as_ref(), a, b, c);
            gl.uniform_1_i32(l[5].as_ref(), grade.mode as i32);
            gl.uniform_matrix_3_f32_slice(l[6].as_ref(), false, &cols(&grade.rgb2lms));
            gl.uniform_matrix_3_f32_slice(l[7].as_ref(), false, &cols(&grade.lms2rgb));
            gl.uniform_matrix_3_f32_slice(l[8].as_ref(), false, &cols(&grade.lms2out));
            let tone = match measured {
                Some(b) => b,
                None => {
                    let bytes: Vec<u8> = grade
                        .tone
                        .iter()
                        .flatten()
                        .flat_map(|v| v.to_ne_bytes())
                        .collect();
                    gl.bind_buffer(glow::UNIFORM_BUFFER, Some(self.tone));
                    gl.buffer_sub_data_u8_slice(glow::UNIFORM_BUFFER, 0, &bytes);
                    gl.bind_buffer(glow::UNIFORM_BUFFER, None);
                    self.tone
                }
            };
            gl.bind_buffer_base(glow::UNIFORM_BUFFER, TONE_BINDING, Some(tone));
            gl.uniform_1_f32(l[9].as_ref(), grade.dither);
            gl.uniform_1_i32(l[10].as_ref(), grade.layout);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, Some(y));
            gl.active_texture(glow::TEXTURE1);
            gl.bind_texture(glow::TEXTURE_2D, Some(uv.unwrap_or(y)));
            gl.bind_vertex_array(Some(self.vao));
            gl.disable(glow::BLEND);
            gl.draw_arrays(glow::TRIANGLE_STRIP, 0, 4);
            gl.bind_vertex_array(None);
            gl.bind_texture(glow::TEXTURE_2D, None);
            gl.active_texture(glow::TEXTURE0);
            gl.bind_texture(glow::TEXTURE_2D, None);
        }
    }

    pub fn destroy(self, gl: &glow::Context) {
        // SAFETY: the context that made them is current.
        unsafe {
            gl.delete_vertex_array(self.vao);
            gl.delete_buffer(self.tone);
            gl.delete_program(self.program);
        }
    }
}

/// Whether a picture of `colour`, stored as `store` says, needs this program (else the driver's
/// external-texture conversion draws it exactly: 8-bit 4:2:0 SDR in BT.709 or BT.601).
pub fn needed(colour: &Colour, store: Store) -> bool {
    store != Store::nv12() || colour.hdr() || colour.primaries == Primaries::Bt2020
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    fn p010() -> Store {
        Store::of(kestrel_video::Format::of(kestrel_video::P010).unwrap())
    }

    #[test]
    fn bt2020_to_bt709_is_the_standard_matrix() {
        // ITU-R BT.2087 / BT.2407's matrix (linear BT.2020 to BT.709).
        let m = gamut(Primaries::Bt2020, Primaries::Bt709);
        let want = [
            [1.6605, -0.5876, -0.0728],
            [-0.1246, 1.1329, -0.0083],
            [-0.0182, -0.1006, 1.1187],
        ];
        for i in 0..3 {
            for j in 0..3 {
                assert!((m[i][j] - want[i][j]).abs() < 2e-4, "{m:?}");
            }
        }
        let id = gamut(Primaries::Bt709, Primaries::Bt709);
        assert!((id[0][0] - 1.0).abs() < 1e-6 && id[0][1].abs() < 1e-6);
    }

    #[test]
    fn studio_range_white_and_black_land_on_one_and_zero() {
        let c = Colour {
            matrix: Matrix::Bt2020,
            ..Default::default()
        };
        // 10-bit: Y 940 / 64, chroma 512, stored in the top of 16 bits, read as 0..1.
        let g = Grade::of(&c, p010());
        let read = |code: f32| code * 64.0 / 65535.0;
        let rgb = |y: f32| {
            let v = [read(y), read(512.0), read(512.0)];
            (0..3)
                .map(|i| (0..3).map(|j| g.yuv[i][j] * v[j]).sum::<f32>() - g.off[i])
                .collect::<Vec<_>>()
        };
        for v in rgb(940.0) {
            assert!((v - 1.0).abs() < 1e-4, "white {v}");
        }
        for v in rgb(64.0) {
            assert!(v.abs() < 1e-4, "black {v}");
        }
        // 8-bit: 235 / 16.
        let g8 = Grade::of(&Colour::default(), Store::nv12());
        let w: f32 = (0..3)
            .map(|j| g8.yuv[0][j] * [235.0 / 255.0, 0.502, 0.502][j])
            .sum();
        assert!((w - g8.off[0] - 1.0).abs() < 2e-3);
    }

    /// The planes of a decoded picture on an offscreen GPU context, with their size.
    pub(crate) type Planes = (
        (
            super::super::dmabuf::Image,
            Option<super::super::dmabuf::Image>,
        ),
        (u32, u32),
    );

    /// The first picture of a kestrel-video 10-bit test clip as the live wallpaper gets it
    /// (VA-API into P010, its planes imported), with its grade (no dither) and colour.
    pub(crate) fn first_picture_planes(
        name: &str,
    ) -> (super::super::offscreen::Offscreen, Planes, Grade, Colour) {
        let clip = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../kestrel-video/tests/data")
            .join(name);
        first_picture_planes_at(&clip)
    }

    pub(crate) fn first_picture_planes_at(
        clip: &std::path::Path,
    ) -> (super::super::offscreen::Offscreen, Planes, Grade, Colour) {
        let clip = clip.to_path_buf();
        let player = kestrel_video::Player::open(
            &clip,
            kestrel_video::Options {
                looped: false,
                ..Default::default()
            },
        )
        .unwrap();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
        let frame = loop {
            if let Some(f) = player.frame(std::time::Instant::now()) {
                break f;
            }
            assert!(
                std::time::Instant::now() < deadline,
                "{:?}",
                player.status()
            );
            std::thread::sleep(std::time::Duration::from_millis(1));
        };
        let (w, h) = frame.size();
        let kestrel_video::Picture::Dmabuf { fd, planes } = frame.picture() else {
            panic!("a DMA-BUF");
        };
        let gpu = super::super::offscreen::Offscreen::new().unwrap();
        let planes_gl = super::super::dmabuf::import_planes(
            &gpu.egl,
            gpu.display,
            &gpu.gl,
            &super::super::dmabuf::Dmabuf {
                fd,
                fourcc: planes.fourcc,
                modifier: planes.modifier,
                size: (w, h),
                planes: planes.planes,
                matrix: super::super::dmabuf::Matrix::Rec709,
                narrow: true,
            },
        )
        .unwrap();
        let colour = player.info().colour;
        let mut grade = Grade::of(&colour, Store::of(planes.format()));
        grade.dither = 0.0;
        (gpu, (planes_gl, (w, h)), grade, colour)
    }

    /// The first picture of a kestrel-video 10-bit test clip drawn as the live wallpaper draws
    /// it (VA-API into P010, its planes imported, this program, no dither), straight RGBA;
    /// its tone curve measured on it first when `measure` (`gpu::peak`).
    pub(crate) fn draw_first_picture_with(name: &str, measure: bool) -> (u32, u32, Vec<u8>, Grade) {
        let (gpu, ((y, uv), (w, h)), grade, colour) = first_picture_planes(name);
        let (egl, display, gl) = (&gpu.egl, gpu.display, &gpu.gl);
        let program = Program::new(gl).unwrap();
        let peak = measure.then(|| super::super::peak::Peak::new(gl).unwrap());
        let uv_t = uv.as_ref().map(|u| u.texture);
        if let Some(p) = &peak {
            p.run(gl, y.texture, uv_t, (w, h), &grade, colour.primaries);
        }
        let px = gpu.read(w, h, |gl| {
            program.draw(
                gl,
                y.texture,
                uv_t,
                [0.0, 0.0, 1.0, 1.0],
                &grade,
                peak.as_ref().map(super::super::peak::Peak::tone),
            )
        });
        program.destroy(gl);
        if let Some(p) = peak {
            p.destroy(gl);
        }
        y.destroy(egl, display, gl);
        if let Some(uv) = uv {
            uv.destroy(egl, display, gl);
        }
        (w, h, px, grade)
    }

    /// Each 10-bit clip's first picture against libplacebo's rendering of the same picture
    /// (ffmpeg's `libplacebo` filter on Vulkan, as mpv's vo_gpu_next draws), at the centre of
    /// each 16-px cell: SDR converted as it is, HDR tone mapped with BT.2390 (`tonemapping=
    /// bt.2390:gamut_mode=desaturate:peak_detect=0:contrast_recovery=0`) to BT.709 with a 2.2
    /// gamma (colour_reference.in: the command in its header). `KESTREL_DUMP=dir` writes
    /// kestrel's pictures there as raw RGBA.
    /// `cargo test -p kestrel-scene --profile fast colour -- --ignored`
    #[test]
    #[ignore = "needs a VA-API GPU and EGL"]
    fn ten_bit_and_hdr_pictures_match_libplacebo() {
        const REFERENCE: [(&str, [[u8; 3]; 144]); 4] = include!("colour_reference.in");
        against_libplacebo(&REFERENCE, false);
    }

    /// The HDR clips' first pictures with their light measured (`gpu::peak`) against
    /// libplacebo's with its peak detection on, as mpv draws by default
    /// (colour_reference_peak.in: the command in its header).
    #[test]
    #[ignore = "needs a VA-API GPU and EGL"]
    fn measured_hdr_pictures_match_libplacebo() {
        const REFERENCE: [(&str, [[u8; 3]; 144]); 3] = include!("colour_reference_peak.in");
        against_libplacebo(&REFERENCE, true);
    }

    /// The 12-bit, 4:2:2 and 4:4:4 clips (P012; packed YUYV, Y210, Y212; XYUV, Y410, Y412)
    /// against libplacebo's rendering of the same pictures decoded on the CPU
    /// (colour_reference_formats.in): the layouts are read, scaled and sited right.
    #[test]
    #[ignore = "needs a VA-API GPU and EGL"]
    fn every_decode_layout_matches_libplacebo() {
        const REFERENCE: [(&str, [[u8; 3]; 144]); 10] = include!("colour_reference_formats.in");
        against_libplacebo(&REFERENCE, false);
    }

    /// Each clip's first picture (measured first when `measure`) against libplacebo's, at the
    /// centre of each 16-px cell.
    fn against_libplacebo(reference: &[(&str, [[u8; 3]; 144])], measure: bool) {
        let mut failed = Vec::new();
        for &(name, want) in reference {
            let (w, h, px, grade) = draw_first_picture_with(name, measure);
            if let Some(dir) = std::env::var_os("KESTREL_DUMP") {
                let _ =
                    std::fs::write(std::path::Path::new(&dir).join(format!("{name}.rgba")), &px);
            }
            let at = |x: u32, y: u32| {
                let o = ((y * w + x) * 4) as usize;
                [px[o], px[o + 1], px[o + 2]]
            };
            let mut errors: Vec<u32> = Vec::new();
            for j in 0..9 {
                for i in 0..16 {
                    let got = at(8 + 16 * i, 8 + 16 * j);
                    let r = want[(j * 16 + i) as usize];
                    errors.push(
                        (0..3)
                            .map(|c| (got[c] as i32 - r[c] as i32).unsigned_abs())
                            .max()
                            .unwrap_or(0),
                    );
                }
            }
            assert_eq!((w, h), (256, 144));
            errors.sort_unstable();
            let (median, p90, worst) = (
                errors[errors.len() / 2],
                errors[errors.len() * 9 / 10],
                errors[errors.len() - 1],
            );
            eprintln!(
                "{name} ({:?}, {}): error against libplacebo median {median}, 90th percentile \
                 {p90}, worst {worst}",
                grade.mode,
                if measure {
                    "measured".to_string()
                } else {
                    format!("peak {:.0} cd/m²", grade.peak)
                }
            );
            let (m, p) = match grade.mode {
                Mode::Sdr | Mode::SdrWide => (2, 8),
                Mode::Pq | Mode::Hlg => (6, 16),
            };
            if median > m || p90 > p {
                failed.push(format!("{name}: median {median}, p90 {p90}"));
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    fn the_hdr_peak_comes_from_the_metadata_as_libplacebo_infers_it() {
        let mut c = Colour {
            transfer: Transfer::Pq,
            primaries: Primaries::Bt2020,
            ..Default::default()
        };
        // Nothing said: PQ's nominal 10000 cd/m².
        assert!((Grade::of(&c, p010()).peak - 10000.0).abs() < 1e-3);
        c.max_cll = Some(4000);
        assert!((Grade::of(&c, p010()).peak - 4000.0).abs() < 1e-3);
        // The mastering display first.
        c.mastering = Some(kestrel_video::colour::Mastering {
            max_luma: 1000.0,
            min_luma: 0.005,
            ..Default::default()
        });
        let g = Grade::of(&c, p010());
        assert!((g.peak - 1000.0).abs() < 1e-3);
        assert_eq!(g.mode, Mode::Pq);
        assert_eq!(g.tone[2][3], 1.0, "tone mapped");
        // The curve: the source's peak lands on SDR white, black stays black, and the curve
        // rises.
        let white = pq(f64::from(SDR_WHITE) / 1e4);
        assert!((bt2390(pq(0.1), &g.tone) - white).abs() < 1e-4);
        assert!(bt2390(pq(0.0), &g.tone) < pq(0.5 / 1e4));
        let (a, b) = (bt2390(pq(0.005), &g.tone), bt2390(pq(0.02), &g.tone));
        assert!(a < b && b <= white);
        // HLG: 1000 cd/m²; SDR: nothing to map.
        c.transfer = Transfer::Hlg;
        c.mastering = None;
        c.max_cll = None;
        assert!((Grade::of(&c, p010()).peak - 1000.0).abs() < 1e-3);
        let sdr = Grade::of(&Colour::default(), p010());
        assert_eq!((sdr.mode, sdr.tone[2][3]), (Mode::Sdr, 0.0));
        assert!(needed(&c, Store::nv12()) && !needed(&Colour::default(), Store::nv12()));
    }
}
