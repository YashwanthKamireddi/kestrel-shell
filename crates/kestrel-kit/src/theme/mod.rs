//! kestrel's tokens: colour roles, type, spacing and shape (see docs/DESIGN.md).

pub mod color;
mod ink;
pub mod material;
mod scale;
mod seed;

pub use color::Color;
use color::Oklch;
pub use ink::{Ink, Mark};
pub use scale::{Height, Space, Surface, Width};
pub use text::{Machine, Role};

pub use seed::seed_from_image;

/// The wallpaper's character: a hue and how colourful it is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Seed {
    pub hue: f32,
    pub chroma: f32,
    /// How much of the picture carries that colour (weighted share of pixels).
    pub coverage: f32,
    /// The wallpaper's source colour as Material You picks it (quantized and scored, the
    /// material-color-utilities way), 0xRRGGBB; the scheme is built from it when present.
    pub source: Option<u32>,
    /// The wallpaper's colours to choose an accent from, as Android's wallpaper colours offer
    /// (Celebi quantizer + score, up to `MAX_CHOICES` hues set apart), 0xRRGGBB; the first
    /// `n_choices` count, the first is `source`.
    pub choices: [u32; MAX_CHOICES],
    pub n_choices: u8,
}

/// About the accent the scheme makes of `source` (0xRRGGBB): its hue at the dark scheme's
/// primary tone with Vibrant's strength, cheap enough for a swatch (the theme itself is built
/// off the UI thread). A wallpaper's raw colour (a brown, a dark olive) is not what its accent
/// looks like.
pub fn accent_preview(source: u32) -> Color {
    use material_colors::color::Rgb;
    use material_colors::hct::Hct;
    let mut h = Hct::new(Rgb::from_u32(source));
    h.set_chroma(h.get_chroma().max(48.0));
    h.set_tone(80.0);
    let rgb = Rgb::from(h);
    vivid(Color::from_rgb8(rgb.red, rgb.green, rgb.blue))
}

/// The least an accent made of a colour is (OKLCH): the lightness and strength of the accent
/// made of the wallpaper's hue (`Scheme::oklch`), so "on" reads as a clear colour on black and
/// on the frost whatever the wallpaper (DESIGN-SYSTEM §3.3). At L .74, every hue is 8.5-9.6:1
/// on black and 3.3-3.7:1 on the frost over a mid-grey picture (measured there at 80/255; WCAG
/// 1.4.11 asks 3:1 of a mark); chroma .15, or as much as sRGB has at that hue and lightness
/// (`Oklch::to_color`: .13 for cyan and blue).
const ACCENT_L: f32 = 0.74;
const ACCENT_C: f32 = 0.15;

/// `a` raised to the accent's least lightness and strength (its hue kept); as it is when it
/// has them. Material's primary for a dull source can sit under the strength, and so light
/// that sRGB has none to give: a grey-teal photo's (0x5a7a7a) is L .95, where teal holds .078
/// at most. So where the strength does not fit at its lightness, the lightness comes down
/// until it does, never under `ACCENT_L` (at .74 every hue holds .126 or more, cyan the
/// least). A grey (no hue to speak of) stays grey, only lighter.
fn vivid(a: Color) -> Color {
    let o = Oklch::from_srgb(a.r, a.g, a.b);
    if o.l >= ACCENT_L && o.c >= ACCENT_C {
        return a;
    }
    if o.c < 0.02 {
        return Oklch::new(o.l.max(ACCENT_L), o.c, o.h).to_color();
    }
    let c = o.c.max(ACCENT_C);
    let mut l = o.l.max(ACCENT_L);
    while l > ACCENT_L && !Oklch::new(l, c, o.h).in_gamut() {
        l = (l - 0.01).max(ACCENT_L);
    }
    Oklch::new(l, c, o.h).to_color()
}

/// The glyph on an accent `vivid` made: its hue, dark (the `Scheme::oklch` accent's own
/// on-accent, 6:1 or more on every accent at L .74 and above). Material's on-primary is made
/// for its own primary: on one brought down to L .74 it fell to 3.7:1 (a grey source).
fn on_vivid(a: Color) -> Color {
    let o = Oklch::from_srgb(a.r, a.g, a.b);
    Oklch::new(0.18, o.c * 0.35, o.h).to_color()
}

/// A clear accent of hue `h` (degrees), as "#rrggbb": the custom accent's slider.
pub fn vivid_hex(h: f32) -> String {
    let c = Oklch::new(0.74, 0.16, h.rem_euclid(360.0)).to_color();
    let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    format!("#{:02x}{:02x}{:02x}", b(c.r), b(c.g), b(c.b))
}

/// "#rrggbb" (or "rrggbb", "#rgb") as typed, normalised; None when it is not a colour.
pub fn parse_hex(t: &str) -> Option<String> {
    let t = t.trim().trim_start_matches('#');
    let full = match t.len() {
        3 => t.chars().flat_map(|c| [c, c]).collect::<String>(),
        6 => t.to_string(),
        _ => return None,
    };
    u32::from_str_radix(&full, 16)
        .ok()
        .map(|_| format!("#{}", full.to_lowercase()))
}

/// The hue of a colour "#rrggbb", for the custom accent's slider.
pub fn hue_of_hex(t: &str) -> Option<f32> {
    let v = u32::from_str_radix(parse_hex(t)?.trim_start_matches('#'), 16).ok()?;
    let f = |s: u32| ((v >> s) & 0xff) as f32 / 255.0;
    Some(Oklch::from_srgb(f(16), f(8), f(0)).h)
}

/// How many of the wallpaper's colours are offered as accents (Android offers four, DMS five).
pub const MAX_CHOICES: usize = 5;

impl Seed {
    /// The wallpaper's accent choices.
    pub fn choices(&self) -> &[u32] {
        &self.choices[..usize::from(self.n_choices).min(MAX_CHOICES)]
    }
}

impl Default for Seed {
    fn default() -> Self {
        Self {
            hue: 255.0,
            chroma: 0.06,
            coverage: 0.1,
            source: None,
            choices: [0; MAX_CHOICES],
            n_choices: 0,
        }
    }
}

/// Every colour the UI may use. Nothing else picks colours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Scheme {
    pub base: Color,
    pub raised: Color,
    pub raised_hi: Color,
    pub raised_press: Color,
    pub line: Color,
    pub ink: Color,
    pub ink_dim: Color,
    pub ink_faint: Color,
    pub accent: Color,
    pub on_accent: Color,
    pub accent_soft: Color,
    pub good: Color,
    pub warn: Color,
    pub bad: Color,
    /// Blue: connected, informational (Wi-Fi with a good signal, a Bluetooth device).
    pub info: Color,
}

impl Scheme {
    pub fn dark(seed: Seed) -> Self {
        // A wallpaper with (next to) no colour gets a neutral accent: Material's colour picker
        // falls back to Google's blue when a picture has none, which gave a black-and-white
        // wallpaper a blue shell.
        // Colour has to cover some of the picture too: a monochrome photo with a little yellow
        // lettering has saturated pixels but no colour to speak of.
        if let Some(src) = seed.source
            && seed.chroma >= 0.02
            && seed.coverage > 0.0008
        {
            return Self::material(src);
        }
        Self::oklch(seed)
    }

    /// Material 3's dark scheme from the wallpaper's source colour (Vibrant variant, spec 2025):
    /// tone ladders made for contrast, an accent that stays clear on any wallpaper, surfaces
    /// tinted towards it. The base stays true black (AMOLED, design call).
    fn material(source: u32) -> Self {
        use material_colors::color::Rgb;
        use material_colors::dynamic_color::Variant;
        use material_colors::dynamic_color::color_spec::SpecVersion;
        use material_colors::theme::ThemeBuilder;
        let theme = ThemeBuilder::with_source(Rgb::from_u32(source))
            .variant(Variant::Vibrant)
            .spec_version(SpecVersion::Spec2025)
            .build();
        let d = theme.schemes.dark;
        let c = |x: Rgb| Color::from_rgb8(x.red, x.green, x.blue);
        // Only the accent comes from the wallpaper. Text and surfaces stay neutral greys (the
        // call 2026-11-13: tinted text and surfaces read as too much colour).
        let neutral = Self::oklch(Seed {
            chroma: 0.0,
            ..Seed::default()
        });
        // Never under the accent's least lightness and strength (`vivid`): a dull source's
        // primary read as a dim "on".
        let primary = c(d.primary);
        let accent = vivid(primary);
        // Material's own glyph colour while its primary stands; a raised one gets its own.
        let on_accent = if accent == primary {
            c(d.on_primary)
        } else {
            on_vivid(accent)
        };
        // Soft accent: the accent a little way into the dark surface (Material's container is
        // too bright to put light text on with vivid sources like yellow).
        Self {
            accent,
            on_accent,
            accent_soft: color::mix(neutral.raised, accent, 0.28),
            ..neutral
        }
    }

    fn oklch(seed: Seed) -> Self {
        // Surfaces take the wallpaper's hue only when the picture is broadly that colour; a
        // grey picture with one red stripe gets neutral surfaces and a red accent.
        let h = seed.hue;
        let has_colour = seed.chroma >= 0.02 && seed.coverage > 0.0008;
        let c = if has_colour { seed.chroma } else { 0.0 };
        let tint = (c / 0.1).min(1.0) * (seed.coverage / 0.03).clamp(0.0, 1.0);
        let n = |l: f32, k: f32| Oklch::new(l, k * tint, h).to_color();
        // A vivid accent in the wallpaper's hue: a pale wallpaper's own saturation made a
        // washed-out, muddy accent (design call 2026-11-13: "dull and cheap"). The hue is the
        // wallpaper's; the strength is always clear (as strong as sRGB allows, up to 0.2).
        let accent_c = if has_colour {
            (c * 2.0).clamp(0.15, 0.2)
        } else {
            0.0
        };
        Self {
            // True black (AMOLED, design call 2026-11-13): pills and panels stand out against any
            // wallpaper; raised surfaces keep a slight lift so they still read as layers.
            base: Color::BLACK,
            raised: n(0.215, 0.013),
            raised_hi: n(0.25, 0.015),
            // Pressed: the state layer's press ink (libadwaita / Material state layers), never
            // an opaque grey block.
            raised_press: Color {
                a: tok::PRESS,
                ..n(0.97, 0.006)
            },
            line: n(0.30, 0.012),
            ink: n(0.97, 0.006),
            ink_dim: n(0.84, 0.010),
            // L .70: Lc 50 on black, past APCA's 45 for fine detail with margin (it was .66,
            // Lc 44: DESIGN-SYSTEM §3.1).
            ink_faint: n(0.70, 0.012),
            accent: Oklch::new(if has_colour { 0.74 } else { 0.90 }, accent_c, h).to_color(),
            on_accent: Oklch::new(0.18, accent_c * 0.35, h).to_color(),
            accent_soft: Oklch::new(0.32, accent_c * 0.5, h).to_color(),
            good: Oklch::new(0.80, 0.13, 150.0).to_color(),
            warn: Oklch::new(0.84, 0.13, 85.0).to_color(),
            bad: Oklch::new(0.70, 0.17, 25.0).to_color(),
            info: Oklch::new(0.78, 0.12, 245.0).to_color(),
        }
    }

    /// A menu over a surface (the Command surface's action menu): solid, one step up the
    /// hairline look's ladder (B's #0B0B0C on black), so nothing under it shows through.
    pub fn menu(&self) -> Color {
        color::mix(self.base, self.ink, tok::MENU_LIFT)
    }
}

/// The pills and panels are see-through glass (config `material` is not "black").
static GLASS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_glass(on: bool) {
    GLASS.store(on, std::sync::atomic::Ordering::Relaxed);
}

pub fn glass() -> bool {
    GLASS.load(std::sync::atomic::Ordering::Relaxed)
}

/// `[look] radius`: every radius token is multiplied by it (1 = the design's own radii).
static RADIUS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1.0f32.to_bits());

pub fn set_radius_scale(k: f32) {
    RADIUS.store(
        usable_scale(k).to_bits(),
        std::sync::atomic::Ordering::Relaxed,
    );
}

/// A negative, NaN or endless scale is no scale: the design's own radii.
fn usable_scale(k: f32) -> f32 {
    if k.is_finite() && k >= 0.0 { k } else { 1.0 }
}

pub fn radius_scale() -> f32 {
    f32::from_bits(RADIUS.load(std::sync::atomic::Ordering::Relaxed))
}

/// A radius token as it is drawn now.
fn rounded(r: f32) -> f32 {
    r * radius_scale()
}

/// The look-wide settings, applied in the one place the tokens are read from: the material
/// (`glass`), the radius scale and the monospace face (`look::apply` reads them from the config,
/// on start and on every config change, in the shell and the prompt process alike).
pub fn apply(glass: bool, radius_scale: f32, mono: &str) {
    set_glass(glass);
    set_radius_scale(radius_scale);
    set_mono(mono);
}

/// `[look] mono`: the monospace face the shell sets figures, keys and paths in (the hairline
/// look's Geist Mono role), the one the apps' terminals and editors get.
static MONO: std::sync::RwLock<String> = std::sync::RwLock::new(String::new());

pub fn set_mono(family: &str) {
    if let Ok(mut m) = MONO.write()
        && *m != family
    {
        *m = family.to_string();
    }
}

/// The monospace face (`[look] mono`, its default before the config is read).
pub fn mono() -> String {
    match MONO.read() {
        Ok(m) if !m.is_empty() => m.clone(),
        _ => MONO_NAME.to_string(),
    }
}

/// A pill-shaped thing's own fill: the black in the Black look, none when frosted (the frost
/// under the pill shows through).
pub fn surface(s: Scheme) -> crate::theme::Color {
    if glass() {
        crate::theme::Color::TRANSPARENT
    } else {
        s.base
    }
}

impl Default for Scheme {
    fn default() -> Self {
        Self::dark(Seed::default())
    }
}

/// Type scale.
/// What is in use, in the colours every platform gives them (Apple's system colours, which
/// Android's and Windows' privacy dots follow): never the accent, so the colour says what it
/// is whatever the wallpaper.
pub mod in_use {
    use super::Color;
    /// The camera: green.
    pub const CAMERA: Color = Color::from_rgb8(0x30, 0xD1, 0x58);
    /// A microphone: orange.
    pub const MIC: Color = Color::from_rgb8(0xFF, 0x9F, 0x0A);
    /// The screen shared: purple (Apple's dark-mode system purple; indigo was too dark to
    /// read on a dark bubble, the user's report 2026-11-27).
    pub const SCREEN: Color = Color::from_rgb8(0xBF, 0x5A, 0xF2);
    /// A recording: red.
    pub const RECORDING: Color = Color::from_rgb8(0xFF, 0x45, 0x3A);
}

pub mod text {
    /// kestrel's text face (DESIGN-SYSTEM §1.1, decision D1): Inter 4.1's hinted static cuts for
    /// every role up to 22 px, at the two weights a surface uses, Regular 400 (W1) and SemiBold 600
    /// (W2). Renamed so the system's own Inter never stands in, with `cv05` (l with a tail) and
    /// `cv08` (I with serifs) built in (tools/fonts/build.py; OFL, assets/fonts/LICENSE-inter).
    /// Figures that change take `tnum` per run (`TextRun::tabular`).
    pub const TEXT_FAMILY: &str = "kestrel Inter";
    /// Inter Display (Inter's opsz 32 design), the same way, for the display roles from 28 px:
    /// Regular 400 for `display` and `display-l`, Light 300 for the lock's `hero` clock.
    pub const DISPLAY_FAMILY: &str = "kestrel Inter Display";

    pub const CAPTION: f32 = 11.0;
    pub const SMALL: f32 = 12.0;
    pub const BODY: f32 = 13.0;
    /// A heading: a clear step above the body (macOS's Title 2 is 17); a title inside a row is
    /// BODY at SEMIBOLD (a 14 beside 13 read as a mistake, not a step).
    pub const HEADING: f32 = 17.0;
    /// A time read at a glance (a timer's card, a pairing code).
    pub const DISPLAY: f32 = 32.0;
    /// A reading that is the panel's subject (the weather's temperature).
    pub const LARGE: f32 = 48.0;
    /// The old hero size; the lock's clock is `Role::Clock` (Inter Display SemiBold).
    pub const HERO: f32 = 168.0;

    /// Each step's line height in px: Apple's text styles (HIG Typography, macOS built-in
    /// styles: Subheadline 11/14, Callout 12/15, Body 13/16, Title 2 17/22; iOS Large Title
    /// 32-34/39-41 and the accessibility sizes' 48/57). Big type gets relatively tighter
    /// lines; the clock is one line of figures with no descenders, set solid (its 1.3 line
    /// left the date floating 50 px over the digits).
    const LINES: [(f32, f32); 7] = [
        (CAPTION, 14.0),
        (SMALL, 15.0),
        (BODY, 16.0),
        (HEADING, 22.0),
        (DISPLAY, 38.0),
        (LARGE, 56.0),
        (HERO, HERO),
    ];

    /// The line height for text `px` tall: the ramp's (`LINES`), between its steps in
    /// proportion, beyond its ends at the end's ratio.
    pub fn line(px: f32) -> f32 {
        let (first, last) = (LINES[0], LINES[LINES.len() - 1]);
        if px <= first.0 {
            return (px * first.1 / first.0).round();
        }
        if px >= last.0 {
            return (px * last.1 / last.0).round();
        }
        LINES.windows(2).find(|w| px <= w[1].0).map_or(px, |w| {
            let ((a, la), (b, lb)) = (w[0], w[1]);
            (la + (lb - la) * (px - a) / (b - a)).round()
        })
    }

    /// Optical tracking for text `px` tall, in ems: open at caption sizes, none at 12, tighter
    /// as type grows, levelling at -0.022 em. Inter's dynamic metrics, tracking = a + b·e^(c·z)
    /// with a -0.0223, b 0.185, c -0.1745 (rsms.me/inter, "Dynamic Metrics"; it fits Rubik
    /// within 0.005 em). It is Inter's text cut's curve, not Apple's: Apple's macOS table for SF
    /// runs +6/1000 em at 11 pt, 0 at 12, -6 at 13, -26 at 17, then turns positive from 24 pt
    /// (+14 at 28-30) as SF switches to its tighter Display design (DESIGN-SYSTEM §1.5). So the
    /// curve sets the text roles up to `TitleL` (22) only; the display roles have their own
    /// (`Role::tracking`).
    pub fn tracking(px: f32) -> f32 {
        -0.0223 + 0.185 * (-0.1745 * px).exp()
    }

    /// A run of the shell's text, `px` tall at `weight`, set as the ramp sets that size: its
    /// optical tracking and line height. Every line of the shell's own text is made here (the
    /// icon font and emoji are glyphs, not text: they keep the face's own spacing).
    #[allow(clippy::disallowed_methods)] // the old API's one run maker (clippy.toml)
    pub fn run(s: impl Into<String>, px: f32, weight: super::Weight) -> kestrel_ui::TextRun {
        let mut r = kestrel_ui::TextRun::new(s, px, weight).tracked(tracking(px));
        r.leading = Some(line(px) / px);
        r
    }

    /// The faces the roles are set in (DESIGN-SYSTEM §1.1, decision D1): the one place the
    /// theme names them.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Face {
        /// Inter (`TEXT_FAMILY`, the family registered as every run's default): the
        /// roles up to 22 px.
        Text,
        /// Inter Display (`DISPLAY_FAMILY`): the roles from 28 px and the lock's clock.
        Display,
        /// `[look] mono`: machine text only (`Machine`).
        Mono,
    }

    impl Face {
        /// The family a run asks for: none for the registered default.
        pub fn family(self) -> Option<String> {
            match self {
                Face::Text => None,
                Face::Display => Some(DISPLAY_FAMILY.to_string()),
                Face::Mono => Some(super::mono()),
            }
        }
    }

    /// Every line of the shell's text is one of these roles, never a size (DESIGN-SYSTEM §1.3):
    /// each carries its size, its line box, its wrapped leading, weight, tracking, figures and
    /// face. Three sizes and one display size per surface at most (§1.9).
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Role {
        /// 11/14, wraps at 16: a row's second line, a time beside a title, a unit, a count.
        Caption,
        /// 11/14 SemiBold, sentence case: a section's name; a reading's name over its value.
        Label,
        /// 13/16, wraps at 20: a row's title, the bar's words, buttons, fields, a body.
        Body,
        /// 13/16 SemiBold: the one title leading a row whose other words are `Body`.
        BodyStrong,
        /// 17/22 SemiBold: a surface's or page's heading, a detail's name.
        Title,
        /// 22/26 SemiBold, tabular: a section's subject reading.
        TitleL,
        /// 28/34, the display cut, tabular: a card's subject (the clock card's time); the lock's date.
        Display,
        /// 48/56, the display cut, tabular: a panel's subject (the temperature).
        DisplayL,
        /// The lock's clock (iOS's and macOS Tahoe's lock clock; the most-kept hyprlock
        /// faces set SF Pro Display Bold at 90-180): its screen's height × 0.25, set solid, the
        /// display cut's SemiBold, tight.
        Clock { screen: u32 },
    }

    impl Role {
        /// Its size in px.
        pub fn size(self) -> f32 {
            match self {
                Role::Caption | Role::Label => 11.0,
                Role::Body | Role::BodyStrong => 13.0,
                Role::Title => 17.0,
                Role::TitleL => 22.0,
                Role::Display => 28.0,
                Role::DisplayL => 48.0,
                Role::Clock { screen } => (screen as f32 * 0.25).round(),
            }
        }

        /// The box one line is centred in (Apple's macOS line boxes; above 17 round(1.2 ×
        /// size); the lock's clock solid).
        pub fn line(self) -> f32 {
            match self {
                Role::Caption | Role::Label => 14.0,
                Role::Body | Role::BodyStrong => 16.0,
                Role::Title => 22.0,
                Role::TitleL => 26.0,
                Role::Display => 34.0,
                Role::DisplayL => 56.0,
                Role::Clock { .. } => self.size(),
            }
        }

        /// The leading when it wraps (§1.4): looser below 14 px (1.45 at 11, 1.54 at 13); a
        /// larger role wraps on its line box.
        pub fn para(self) -> f32 {
            match self {
                Role::Caption | Role::Label => 16.0,
                Role::Body | Role::BodyStrong => 20.0,
                _ => self.line(),
            }
        }

        pub fn weight(self) -> super::Weight {
            match self {
                Role::Caption | Role::Body | Role::Display | Role::DisplayL => super::W1,
                Role::Label | Role::BodyStrong | Role::Title | Role::TitleL => super::W2,
                Role::Clock { .. } => super::W2,
            }
        }

        /// Tracking in ems (§1.5): Inter's curve for the text cut up to 22 px; +0.02 for the
        /// small SemiBold label; -0.01 for the display cut, which is drawn tighter already
        /// (to be set from a rig shot, DESIGN-SYSTEM Part VI).
        pub fn tracking(self) -> f32 {
            match self {
                Role::Label => 0.02,
                Role::Display | Role::DisplayL => -0.01,
                // Inter's own curve levels at -0.022 em; the display cut at a quarter of the
                // screen is set tighter still, as Apple sets its lock clock (SF's display
                // tracking runs negative at large sizes).
                Role::Clock { .. } => -0.035,
                _ => tracking(self.size()),
            }
        }

        /// Whether its digits are tabular whatever it says (§1.3: a reading or a clock); the
        /// others are tabular when they change (`ui::figures`).
        pub fn tabular(self) -> bool {
            matches!(
                self,
                Role::TitleL | Role::Display | Role::DisplayL | Role::Clock { .. }
            )
        }

        pub fn face(self) -> Face {
            match self {
                Role::Display | Role::DisplayL | Role::Clock { .. } => Face::Display,
                _ => Face::Text,
            }
        }

        /// The icon that sits with it: its box is the text's line, the glyph's own margin
        /// filling the rest (§5): 14, 16, 20, 24; the display roles' one glyph 40 (an empty
        /// surface's).
        pub fn icon(self) -> f32 {
            match self {
                Role::Caption | Role::Label => 14.0,
                Role::Body | Role::BodyStrong => 16.0,
                Role::Title => 20.0,
                Role::TitleL => 24.0,
                Role::Display | Role::DisplayL | Role::Clock { .. } => 40.0,
            }
        }
    }

    /// Machine text in `[look] mono` (§1.1: hashes, paths, commands, keys, addresses; never
    /// numbers in general, labels, dates or temperatures): at a caption's or a body's size and
    /// line, untracked, always tabular.
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    pub enum Machine {
        Caption,
        Body,
    }

    impl Machine {
        /// The role whose size, line and leading it takes.
        pub fn role(self) -> Role {
            match self {
                Machine::Caption => Role::Caption,
                Machine::Body => Role::Body,
            }
        }
    }
}

pub use kestrel_config::format::{FONT_NAME, MONO_NAME};

/// The design kit's tokens (docs/DESIGN.md). Panels use these names, never numbers.
#[allow(non_snake_case)] // the radii keep their token names (R_CARD) though they are functions
pub mod tok {
    use std::time::Duration;

    // Spacing: the 4 px grid (with 2 and 6 for tight optical fixes).
    pub const XXS: f32 = 2.0;
    pub const XS: f32 = 4.0;
    pub const S: f32 = 6.0;
    pub const M: f32 = 8.0;
    pub const L: f32 = 12.0;
    pub const XL: f32 = 16.0;
    pub const XXL: f32 = 20.0;
    pub const XXXL: f32 = 24.0;
    /// A one-pixel frame around a picture.
    pub const HAIR: f32 = 1.0;

    // Radii, concentric: a panel (24) padded 12 holds cards and rows of 12; small controls 8.
    // A pill is half its height (`pill`). Each follows `[look] radius` (`super::rounded`), so
    // they are read as functions; pills (`FULL`, `pill`) stay pills at any scale.
    pub fn R_PANEL() -> f32 {
        super::rounded(24.0)
    }
    pub fn R_CARD() -> f32 {
        super::rounded(12.0)
    }
    /// Where cards of a grouped list meet (Android 16, DMS groupedListInnerRadius).
    pub fn R_JOIN() -> f32 {
        super::rounded(4.0)
    }
    /// A row on a panel's padding: concentric with the panel (R_PANEL − PANEL_PAD), as a card.
    pub fn R_ROW() -> f32 {
        super::rounded(12.0)
    }
    pub fn R_CONTROL() -> f32 {
        super::rounded(8.0)
    }
    /// A centred sheet in the hairline look (the Command surface): 16, so its rows on an 8
    /// padding are `R_CONTROL` round, concentric (B "Hairline", docs/DESIGN.md).
    pub fn R_SHEET() -> f32 {
        super::rounded(16.0)
    }
    /// An icon's well and a chip in the hairline look.
    pub fn R_WELL() -> f32 {
        super::rounded(6.0)
    }

    /// Fully round, whatever the height (controls cap a radius at half their height).
    pub const FULL: f32 = 999.0;
    /// No space.
    pub const NONE: f32 = 0.0;

    /// Fully round for something `h` tall.
    pub const fn pill(h: f32) -> f32 {
        h / 2.0
    }

    // Control heights: the ones on the scale are `Height`'s (one source); `H_SMALL` and
    // `H_MENU` are old, off the scale, until their surfaces move (DESIGN-SYSTEM §15).
    pub const H_SMALL: f32 = 28.0;
    pub const H_CONTROL: f32 = super::Height::Control.px();
    pub const H_ROW: f32 = super::Height::Row.px();
    /// A row with a second line under its name.
    pub const H_ROW2: f32 = super::Height::Row2.px();
    /// A row in a menu or a detail's list of actions (one line, denser than `H_ROW`).
    pub const H_MENU: f32 = 36.0;
    /// A keycap (`ui::core::keycaps`), Raycast's size.
    pub const H_KEY: f32 = super::Height::Key.px();
    /// An icon's well in a list row (`ui::core::well`), and the detail's own, larger.
    pub const WELL: f32 = 24.0;
    pub const WELL_L: f32 = 40.0;
    /// A quick toggle's mark in the Desk's table, and a Desk row's (`ui::core::well`).
    pub const WELL_S: f32 = 20.0;
    pub const WELL_M: f32 = 28.0;
    /// A hairline level's track (`ui::core::level_line`): how thick it is.
    pub const TRACK_H: f32 = 4.0;

    // The state layer: ink laid over a container (DESIGN-SYSTEM §6), one value per state for
    // every kind.
    pub const HOVER: f32 = 0.06;
    pub const PRESS: f32 = 0.14;
    /// One of a set chosen (`Kind::Chosen`; a list's row while its menu is open): a fill, no
    /// edge, so it never looks like the keyboard's place.
    pub const CHOSEN: f32 = 0.10;
    /// Apps' themes' selection (`apptheme`) and the old surfaces that still name it; the
    /// shell's chosen state is `CHOSEN`.
    pub const SELECTED: f32 = 0.14;
    pub const DISABLED: f32 = 0.38;
    /// A tonal container at rest (a quiet filled button, a chip).
    pub const TONAL: f32 = 0.06;
    /// A track or tile's fill (slider and meter tracks, picture placeholders).
    pub const FILL: f32 = 0.08;
    /// A fill that must read against a tonal one (an icon's circle on a card).
    pub const FILL_STRONG: f32 = 0.10;
    /// Selected text's highlight: the accent, the words readable through it (as GNOME and
    /// macOS; design pick 2026-11-23).
    pub const SELECTION: f32 = 0.4;
    /// A gauge ring's unfilled part: plainly there, so a part-filled ring reads as a level,
    /// never as a spinner (as Apple's battery rings; at `TONAL` it all but vanished).
    pub const TRACK: f32 = 0.24;
    /// A selection ring's ink (a chosen window: neutral, never a colour).
    pub const RING: f32 = 0.55;
    /// The shade over what is not chosen (the screen picker: black at this alpha).
    pub const SHADE: f32 = 0.45;
    /// A raised card's thin light edge (the switcher's chosen window).
    pub const EDGE: f32 = 0.28;
    /// Frosted glass's dark tint over the compositor's blur at its lightest: the shell's
    /// (`material::SHELL_TINT`, rising over a light wallpaper); the apps' windows are denser
    /// (`material::APP_TINT`).
    pub const GLASS: f32 = 0.42;
    /// A lifted surface's shadow (the shell over apps, `material::lift_reach`): its blur, its
    /// fall and black's alpha in it. Static, never moving.
    pub const LIFT_BLUR: f32 = 20.0;
    pub const LIFT_FALL: f32 = 10.0;
    pub const LIFT_SHADOW: f32 = 0.45;
    /// A bar in a chart that is not the one now (the accent, dimmer).
    pub const CHART: f32 = 0.55;
    // The hairline look (B, docs/research/STATIC-DESIGN-2026-12-14.md): edges felt, not seen
    // (1.1-1.5:1 on black, as Linear, Geist, Raycast and Zed draw theirs).
    /// A rule inside a surface: between its parts, under a heading, a keycap's edge.
    pub const RULE: f32 = 0.08;
    /// A surface's own edge (the Command sheet, its action menu).
    pub const OUTLINE: f32 = 0.12;
    /// The keyboard's place: its 1 px edge over the hover fill, on every kind
    /// (`ui::core::kind`). A state edge is seen: .40 is 3.15:1 against the fill under it
    /// (WCAG 1.4.11's 3:1; .18 was 1.5:1). Neutral, never a colour (DESIGN-v2 §11 B2).
    pub const KEY_EDGE: f32 = 0.40;
    /// Old: the Desk's level mark under the pointer, until the Desk moves to the one `HOVER`.
    pub const ROW_HOVER: f32 = 0.04;
    /// A menu's solid surface over black (`Scheme::menu`, B's #0B0B0C).
    pub const MENU_LIFT: f32 = 0.04;

    // Times: how long something stays to be read, how a gesture is recognised, how a level
    // meter follows sound. None of them is motion: every change is drawn at once.
    /// The longest a panel's surface stays when another panel takes its place: it goes as soon
    /// as the new one shows (`App::handing`); this only covers a new one that never comes.
    pub const PANEL_HANDOVER: Duration = Duration::from_millis(300);
    /// The island's flash (something copied, a recording started).
    pub const HOLD_FLASH: Duration = Duration::from_millis(2200);
    /// A flash with a file name to read (a recording saved).
    pub const HOLD_FLASH_LONG: Duration = Duration::from_millis(4000);
    /// The pointer leaving an expanded pop-up's island and card: it closes after this, so
    /// crossing from the island to its card does not close it on the way.
    pub const EXPAND_GRACE: Duration = Duration::from_millis(250);
    /// A level change's OSD.
    pub const HOLD_OSD: Duration = Duration::from_millis(1400);
    /// An event's OSD (a title and a line to read): twice a level's.
    pub const HOLD_EVENT: Duration = Duration::from_millis(2800);
    /// A question in the island waiting for an answer (the break reminder's Snooze or Done):
    /// long enough to look up from what one was doing and answer; unanswered, it goes.
    pub const HOLD_ASK: Duration = Duration::from_secs(20);
    /// Music paused this long leaves the island (a paused player is not something going on, as
    /// the iPhone's Dynamic Island lets a paused song go); a seek's moment of pause never moves
    /// the island. Desk › Now keeps it.
    pub const HOLD_PAUSED: Duration = Duration::from_secs(8);
    /// Every coding agent done: its bubble stays this long with its tick, then goes (a glance
    /// is enough to see it finished; an idle session is not news for long).
    pub const HOLD_AGENT_DONE: Duration = Duration::from_secs(180);
    /// The visualiser's bands: rise fast, fall slower (like cava), per second.
    pub const METER_RISE: f32 = 27.5;
    pub const METER_FALL: f32 = 8.6;
    /// The visualiser's bars following their bands, per second.
    pub const METER_GLIDE: f32 = 18.0;

    // Surfaces.
    /// The only panel widths (Apple-style: a few fixed sizes, not one per panel): a small menu
    /// (power, tray, privacy), a panel (the Desk, capture, system), the launcher, and the wide
    /// ones (shortcuts, files).
    pub const PANEL_S: f32 = 320.0;
    pub const PANEL_M: f32 = 400.0;
    pub const PANEL_L: f32 = 560.0;
    pub const PANEL_XL: f32 = 860.0;
    /// The file dialog: its places, its list and a preview side by side (860 left the list
    /// a third of it; GNOME's and macOS's dialogs open about this wide).
    pub const PANEL_DIALOG: f32 = 1160.0;
    /// A panel's inner padding (a card inside it is R_PANEL − PANEL_PAD = R_CARD round).
    pub const PANEL_PAD: f32 = 12.0;
    pub const BAR: f32 = super::Height::Row.px();
    /// A round item in the bar (a status icon, the tray).
    pub const BAR_ITEM: f32 = 30.0;
    /// A count on a bar bubble's corner (how many agents run): a circle this wide.
    pub const BADGE: f32 = 14.0;
    /// The widest a name in a bar item gets before it is cut with an ellipsis (an agent's
    /// project).
    pub const BAR_NAME: f32 = 120.0;
    /// Concave curve where a panel leaves the bar.
    pub const JOIN: f32 = 16.0;

    // Icons: one scale.
    pub const ICON_XS: f32 = 12.0;
    pub const ICON_S: f32 = 14.0;
    pub const ICON: f32 = 16.0;
    pub const ICON_M: f32 = 18.0;
    pub const ICON_L: f32 = 20.0;
    pub const ICON_XL: f32 = 22.0;
    pub const ICON_XXL: f32 = 28.0;
    /// The one big glyph of an empty or waiting panel's centre.
    pub const ICON_HERO: f32 = 40.0;
    /// A song's cover on a widget card (the lock's music card; iOS's Now Playing widget sets
    /// its artwork about a third of the card's height).
    pub const WIDGET_ART: f32 = 72.0;
}

/// A font weight (CSS / OpenType numbers: 400 regular, 500 medium, 600 semibold, 700 bold).
pub type Weight = u16;
/// The two weights a surface sets (DESIGN-SYSTEM §1.7), the two the text face is embedded at:
/// W1, the base, Regular 400 (light text is drawn at its weight since the renderer corrects
/// coverage; Medium 500 stood in for it while it did not), and W2, emphasis, SemiBold 600.
pub const W1: Weight = 400;
pub const W2: Weight = 600;
/// Old names, for the calls not yet on roles: the base weight (W1) and emphasis (W2).
pub const MEDIUM: Weight = W1;
pub const SEMIBOLD: Weight = W2;

#[cfg(test)]
mod tests {
    use super::*;
    use color::contrast;

    #[test]
    fn radius_tokens_default_to_the_design() {
        // No test changes the scale: unset, the tokens are the values drawn before the scale.
        assert_eq!(radius_scale(), 1.0);
        assert_eq!(
            [
                tok::R_PANEL(),
                tok::R_CARD(),
                tok::R_JOIN(),
                tok::R_ROW(),
                tok::R_CONTROL()
            ],
            [24.0, 12.0, 4.0, 12.0, 8.0]
        );
    }

    #[test]
    fn radius_scale_multiplies_and_ignores_nonsense() {
        assert_eq!(24.0 * usable_scale(0.5), 12.0);
        assert_eq!(10.0 * usable_scale(2.0), 20.0);
        assert_eq!(usable_scale(0.0), 0.0);
        assert_eq!(usable_scale(-1.0), 1.0);
        assert_eq!(usable_scale(f32::NAN), 1.0);
        assert_eq!(usable_scale(f32::INFINITY), 1.0);
    }

    #[test]
    fn the_type_ramp_sets_each_size() {
        // Apple's line heights on the ramp's own steps.
        for (px, lh) in [
            (text::CAPTION, 14.0),
            (text::SMALL, 15.0),
            (text::BODY, 16.0),
            (text::HEADING, 22.0),
            (text::HERO, 168.0),
        ] {
            assert_eq!(text::line(px), lh, "{px}");
            assert_eq!(text::run("12:30", px, MEDIUM).line_height(), lh, "{px}");
        }
        // Between and beyond the steps, never a looser line than 1.3 nor tighter than solid.
        for px in [8.0, 14.0, 20.0, 40.0, 100.0, 200.0] {
            let lh = text::line(px);
            assert!(lh >= px && lh <= (px * 1.3).ceil(), "{px}: {lh}");
        }
        // Tracking: open small, none at 12, tighter as type grows, levelling off.
        assert!(text::tracking(text::CAPTION) > 0.0);
        assert!(text::tracking(text::SMALL).abs() < 0.001);
        let mut last = f32::MAX;
        for px in [11.0, 12.0, 13.0, 17.0, 32.0, 48.0, 168.0] {
            let t = text::tracking(px);
            assert!(t < last && t > -0.023, "{px}: {t}");
            last = t;
        }
    }

    #[test]
    fn hold_tokens_keep_their_values() {
        assert_eq!(tok::HOLD_FLASH.as_millis(), 2200);
        assert_eq!(tok::HOLD_FLASH_LONG.as_millis(), 2200 + 1800);
        assert_eq!(tok::HOLD_OSD.as_millis(), 1400);
        assert_eq!(tok::HOLD_EVENT.as_millis(), 1400 * 2);
    }

    #[test]
    fn material_schemes_stay_readable() {
        for source in [
            0xff_3355, 0x33_cc66, 0x2266ff, 0xffcc00, 0x808080, 0x111111, 0xfafafa, 0xe991b0,
            0x5a_7a7a,
        ] {
            let s = Scheme::dark(Seed {
                source: Some(source),
                chroma: 0.1,
                ..Seed::default()
            });
            assert!(contrast(s.ink, s.base) > 12.0, "{source:06x}");
            assert!(contrast(s.ink_dim, s.raised) > 5.0, "{source:06x}");
            assert!(contrast(s.on_accent, s.accent) > 4.5, "{source:06x}");
            assert!(contrast(s.accent, s.base) > 6.0, "{source:06x}");
        }
    }

    /// A dull source (a grey-teal photo) still makes a clear "on": at least the accent's
    /// lightness, and its strength as far as sRGB has it.
    #[test]
    fn a_dull_wallpaper_still_makes_a_vivid_accent() {
        let s = Scheme::dark(Seed {
            source: Some(0x5a_7a7a),
            chroma: 0.03,
            coverage: 0.2,
            ..Seed::default()
        });
        let o = color::Oklch::from_srgb(s.accent.r, s.accent.g, s.accent.b);
        assert!(o.l >= ACCENT_L - 0.01, "lightness {}", o.l);
        assert!(o.c >= 0.12, "chroma {}", o.c);
    }

    #[test]
    fn a_monochrome_wallpaper_with_a_speck_of_colour_gets_a_neutral_accent() {
        let s = Scheme::dark(Seed {
            source: Some(0x4285f4),
            hue: 97.0,
            chroma: 0.036,
            coverage: 0.0,
            ..Seed::default()
        });
        let o = color::Oklch::from_srgb(s.accent.r, s.accent.g, s.accent.b);
        assert!(o.c < 0.03, "accent chroma {}", o.c);
    }

    #[test]
    fn a_colourless_wallpaper_gets_a_neutral_accent() {
        // Material's picker hands back Google blue for a grey picture; the accent must not.
        let s = Scheme::dark(Seed {
            source: Some(0x4285f4),
            chroma: 0.0,
            ..Seed::default()
        });
        let o = color::Oklch::from_srgb(s.accent.r, s.accent.g, s.accent.b);
        assert!(o.c < 0.03, "accent chroma {}", o.c);
    }

    #[test]
    fn text_stays_readable_for_every_hue() {
        for hue in (0..360).step_by(15) {
            for chroma in [0.0, 0.05, 0.12, 0.3] {
                let s = Scheme::dark(Seed {
                    hue: hue as f32,
                    chroma,
                    coverage: 0.05,
                    source: None,
                    ..Seed::default()
                });
                assert!(contrast(s.ink, s.base) > 12.0);
                assert!(contrast(s.ink, s.raised) > 10.0);
                assert!(contrast(s.ink_dim, s.raised) > 5.0, "hue {hue}");
                assert!(contrast(s.ink_faint, s.base) > 2.5);
                assert!(
                    contrast(s.on_accent, s.accent) > 6.0,
                    "hue {hue} c {chroma}"
                );
                assert!(contrast(s.accent, s.base) > 7.0);
            }
        }
    }
}
