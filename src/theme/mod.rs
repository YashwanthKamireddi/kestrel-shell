//! kestrel's tokens: colour roles, type, spacing and shape (see docs/DESIGN.md).

pub mod color;
mod seed;

pub use color::Color;
use color::Oklch;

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
}

impl Default for Seed {
    fn default() -> Self {
        Self {
            hue: 255.0,
            chroma: 0.06,
            coverage: 0.1,
            source: None,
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
    /// How far content has faded in (1 = fully shown); see `faded`.
    pub opacity: f32,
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
        let accent = c(d.primary);
        // Soft accent: the accent a little way into the dark surface (Material's container is
        // too bright to put light text on with vivid sources like yellow).
        Self {
            accent,
            on_accent: c(d.on_primary),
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
            ink_faint: n(0.66, 0.012),
            accent: Oklch::new(if has_colour { 0.74 } else { 0.90 }, accent_c, h).to_color(),
            on_accent: Oklch::new(0.18, accent_c * 0.35, h).to_color(),
            accent_soft: Oklch::new(0.32, accent_c * 0.5, h).to_color(),
            good: Oklch::new(0.80, 0.13, 150.0).to_color(),
            warn: Oklch::new(0.84, 0.13, 85.0).to_color(),
            bad: Oklch::new(0.70, 0.17, 25.0).to_color(),
            info: Oklch::new(0.78, 0.12, 245.0).to_color(),
            opacity: 1.0,
        }
    }

    /// A control under the pointer: the state layer's hover ink (`tok::HOVER`).
    pub fn hover(&self) -> Color {
        self.ink.scale_alpha(tok::HOVER * self.opacity)
    }

    /// A bar control whose panel is open: a clear neutral fill. Colour is kept for
    /// indicators (the current workspace, a level), never for "this is selected".
    pub fn selected(&self) -> Color {
        self.ink.scale_alpha(tok::SELECTED * self.opacity)
    }

    /// Any other colour (artwork tints, a weather sky) faded in step with the scheme.
    pub fn fade(&self, c: Color) -> Color {
        if self.opacity >= 1.0 {
            c
        } else {
            c.scale_alpha(self.opacity.max(0.0))
        }
    }
}

impl Scheme {
    /// Every colour faded towards `base` by `alpha`: on an opaque panel this is the same as
    /// content opacity, without an offscreen layer.
    pub fn faded(self, alpha: f32) -> Self {
        if alpha >= 1.0 {
            return self;
        }
        // True transparency: panels fade over whatever is behind them.
        let f = |c: Color| c.scale_alpha(alpha.clamp(0.0, 1.0));
        Self {
            base: self.base,
            raised: f(self.raised),
            raised_hi: f(self.raised_hi),
            raised_press: f(self.raised_press),
            line: f(self.line),
            ink: f(self.ink),
            ink_dim: f(self.ink_dim),
            ink_faint: f(self.ink_faint),
            accent: f(self.accent),
            on_accent: f(self.on_accent),
            accent_soft: f(self.accent_soft),
            good: f(self.good),
            warn: f(self.warn),
            bad: f(self.bad),
            info: f(self.info),
            opacity: alpha.max(0.0),
        }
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

/// The config's look-wide settings, applied in the one place the tokens are read from: the
/// material (glass), `[look] radius` and `[motion]`. Called on start and on every config
/// change, by the shell and the prompt process alike.
pub fn apply(c: &crate::config::Config) {
    set_glass(c.material != crate::config::Material::Black);
    set_radius_scale(c.look.radius.unwrap_or(1.0));
    crate::motion::set_tuning(c.motion.speed, c.motion.reduce);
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
    /// read on a dark bubble, a report 2026-11-27).
    pub const SCREEN: Color = Color::from_rgb8(0xBF, 0x5A, 0xF2);
    /// A recording: red.
    pub const RECORDING: Color = Color::from_rgb8(0xFF, 0x45, 0x3A);
}

pub mod text {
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
    /// The lock screen's clock (`CLOCK_FONT`, Rubik Light).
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
    /// with a -0.0223, b 0.185, c -0.1745 (rsms.me/inter, "Dynamic Metrics"): the same curve
    /// Apple's macOS tracking table follows for SF Pro (+11/1000 em at 11 pt, 0 at 15, -13 at
    /// 32, -16 at 88), crossing zero 3 px sooner because Rubik, like Inter, is set wider than
    /// SF. One face, one curve: every size gets the spacing its size needs.
    pub fn tracking(px: f32) -> f32 {
        -0.0223 + 0.185 * (-0.1745 * px).exp()
    }

    /// A run of the shell's text, `px` tall at `weight`, set as the ramp sets that size: its
    /// optical tracking and line height. Every line of the shell's own text is made here (the
    /// icon font and emoji are glyphs, not text: they keep the face's own spacing).
    pub fn run(s: impl Into<String>, px: f32, weight: super::Weight) -> kestrel_ui::TextRun {
        let mut r = kestrel_ui::TextRun::new(s, px, weight).tracked(tracking(px));
        r.leading = Some(line(px) / px);
        r
    }
}

/// Rubik at fixed weights, cut from the variable font (OFL, assets/fonts/LICENSE-rubik).
pub const RUBIK_MEDIUM: &[u8] = include_bytes!("../../assets/fonts/Rubik-Medium.ttf");
pub const RUBIK_SEMIBOLD: &[u8] = include_bytes!("../../assets/fonts/Rubik-SemiBold.ttf");
pub const RUBIK_BOLD: &[u8] = include_bytes!("../../assets/fonts/Rubik-Bold.ttf");
/// The lock screen's clock: Rubik's own digits at Light (300), cut to what a clock shows
/// (digits, ":", AM/PM; 6 KB). The shell's typeface, light at a large size: SemiBold at 150 px
/// read bulky and squeezed (a report 2026-11-28).
pub const CLOCK_FONT: &[u8] = include_bytes!("../../assets/fonts/kestrel-clock.ttf");
/// Its family name (renamed from Rubik: the system's variable Rubik never stands in).
pub const CLOCK_FAMILY: &str = "kestrel Clock";

/// The shell's typeface (also given to Qt apps and the lock screen).
pub const FONT_NAME: &str = "Rubik";

/// The design kit's tokens (docs/DESIGN.md). Panels use these names, never numbers.
#[allow(dead_code)] // the whole scale, in use as panels move onto it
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
    /// A row's text lined up under the text of a row with an icon (icon 16 + gap 12).
    pub const INDENT: f32 = 28.0;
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

    /// Fully round, whatever the height (controls cap a radius at half their height).
    pub const FULL: f32 = 999.0;
    /// No space.
    pub const NONE: f32 = 0.0;

    /// Fully round for something `h` tall.
    pub const fn pill(h: f32) -> f32 {
        h / 2.0
    }

    // Control heights.
    pub const H_SMALL: f32 = 28.0;
    pub const H_CONTROL: f32 = 32.0;
    pub const H_ROW: f32 = 40.0;
    /// A row with a second line under its name (the launcher's results).
    pub const H_ROW2: f32 = 48.0;

    // The state layer: ink laid over a container.
    pub const HOVER: f32 = 0.08;
    pub const PRESS: f32 = 0.14;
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
    /// Frosted glass's dark tint over the compositor's blur: white text stays readable on
    /// anything behind it. The one glass of the whole desktop (the owner's call 2026-11-28): the bar,
    /// its panels and every app's window (Zed, GTK, Discord, and kitty's background_opacity).
    pub const GLASS: f32 = 0.42;
    /// A bar in a chart that is not the one now (the accent, dimmer).
    pub const CHART: f32 = 0.55;

    // Motion: one named set, like ii's presets (docs/DESIGN.md, Motion). Springs are (angular
    // frequency in rad/s, damping ratio); times are seconds. They are read only through
    // `crate::motion` (`Spring::to`, `motion::secs`), which applies `[motion] speed` and
    // `reduce` in that one place.
    /// Opening (a card growing out of the island): 90 % in ~190 ms, settled in ~300 ms, no
    /// overshoot (Material 3 expressive stiffness, damped to 0.95). Opened by a click, which
    /// has no momentum, so nothing past its edge and back (WWDC18 803; at 0.85 a 400 px card
    /// went 2.4 px past its edge: a faint wobble at its bottom).
    pub const SPRING_OPEN: (f32, f32) = (19.5, 0.95);
    /// Closing and quick moves (the switch's knob): settled in ~200 ms, no overshoot. Exits run
    /// faster than entries.
    pub const SPRING_CLOSE: (f32, f32) = (30.0, 0.95);
    /// Something appearing: critically damped, 90 % there in ~65 ms and settled in ~110 ms, no
    /// overshoot (fast enough to read as instant, soft enough not to pop).
    pub const SPRING_SHOW: (f32, f32) = (60.0, 1.0);
    /// A gesture let go with momentum (a swiped card flying out or coming back): snappy, 0.5 %
    /// overshoot. Never for a tap: taps have no momentum to reward.
    pub const SPRING_SNAP: (f32, f32) = (24.0, 0.86);
    /// A wheel notch or a key scrolling a list: critically damped, so it stops where it is
    /// going, never past it and back (a scroll that wobbles at its stop reads as jelly); ~0.2 s.
    /// A touchpad and a dragged scrollbar move the list 1:1 instead (`El::glide`).
    pub const SPRING_SCROLL: (f32, f32) = (30.0, 1.0);
    /// The workspace pill's edge facing the move (ii's stretch): settled in ~0.11 s.
    pub const SPRING_LEAD: (f32, f32) = (60.0, 1.0);
    /// The workspace pill's other edge, following: ~0.15 s.
    pub const SPRING_TRAIL: (f32, f32) = (45.0, 1.0);
    /// The island changing shape (and what lies beside it moving with it): quick and done,
    /// 90 % in ~85 ms and within half a pixel of a small change in ~120 ms, 0.45 % past its
    /// size and back (under a pixel on the widest pop-up), so it ends crisply instead of
    /// creeping. Critically damped (26, 1) its edge crept a pixel every few frames for a
    /// quarter second after its content had settled, which read as lag; (15.7, 0.88) crept for
    /// 20 frames (recordings 2026-11-26). Its content does not ride it: the old fades out
    /// in `MORPH_OUT`, the new in over `MORPH_IN` after `MORPH_WAIT`.
    /// A new wallpaper fading in over the old (macOS's desktop picture change).
    pub const WALLPAPER_FADE: f32 = 0.6;
    /// A status glyph arriving for a new state (SF Symbols' replace with its bounce, the pick
    /// 2026-11-27): it grows in from half size just past its size and settles.
    pub const SPRING_SYMBOL: (f32, f32) = (30.0, 0.62);
    /// A glyph's wiggle (SF Symbols' wiggle: the bell on a new notification), turned
    /// `WIGGLE_TURN` degrees and swinging back to rest.
    pub const SPRING_WIGGLE: (f32, f32) = (34.0, 0.22);
    pub const WIGGLE_TURN: f32 = 16.0;
    /// Wi-Fi connecting: its bars light one after another, this long each (SF Symbols'
    /// variable colour).
    pub const WIFI_STEP: f32 = 0.09;
    pub const SPRING_MORPH: (f32, f32) = (38.0, 0.86);
    /// The island's old content fading out as its shape changes: gone before the moving edge
    /// would cut it.
    pub const MORPH_OUT: f32 = 0.07;
    /// The island's new content fading in, once its shape is under way (`MORPH_WAIT`).
    pub const MORPH_IN: f32 = 0.10;
    /// How long the island's new content waits for its shape to start opening: less than
    /// `MORPH_OUT`, so the two overlap and the pill is never empty (at 60 ms after an 80 ms
    /// fade-out it was empty for a frame or two, a recording 2026-11-26).
    pub const MORPH_WAIT: f32 = 0.045;
    /// How long what the island covered waits to come back once a moment ends: until the island
    /// has shrunk (~97 % of `SPRING_MORPH`) into its resting room, so the two never overlap
    /// (back at once, the weather pill lay over the shrinking island for ten frames); then it
    /// grows and fades in over `MORPH_IN`, and it went away over `MORPH_OUT`.
    pub const MORPH_BACK: f32 = 0.12;
    /// The state layer easing in and out.
    pub const HOVER_IN: f32 = 0.07;
    /// A timer's ring stepping each second: most of the second, so it reads as running down.
    pub const COUNTDOWN: f32 = 0.9;
    pub const HOVER_OUT: f32 = 0.12;
    /// What the island's card adds under its pill's row coming in as the card grows (seconds):
    /// at once it was cut by the card's growing edge, square through its round corners (a
    /// screenshot 2026-11-24); slower, the card was empty glass first.
    pub const CARD_BODY_IN: f32 = 0.12;
    /// How long what the island's card adds waits for the card to start opening (over half
    /// its way on `SPRING_OPEN`; a third, the picture was still cut for two frames): shown from the first frame, the screenshot was sliced square
    /// by the card's small growing edge (filmed 2026-11-26).
    pub const CARD_BODY_WAIT: f32 = 0.08;
    /// What the island's card adds, gone as the card heads back: before its shrinking edge
    /// would cut it (over `CARD_BODY_IN` the picture was still there, sliced, halfway back).
    pub const CARD_BODY_OUT: f32 = 0.07;
    /// How long a closed panel's surface stays for its card to shrink back into the button
    /// The longest a panel's surface stays when another panel takes its place: it goes as soon
    /// as the new one shows (`App::handing`); this only covers a new one that never comes.
    pub const PANEL_HANDOVER: Duration = Duration::from_millis(300);
    /// (SPRING_CLOSE has settled by then); it takes no input meanwhile.
    pub const PANEL_GONE: Duration = Duration::from_millis(260);
    /// A panel grows from a small pill where its top meets the bar (w, h): as wide as the
    /// button that opened it, or this wide when opened by a key.
    pub const PANEL_SEED: (f32, f32) = (48.0, 8.0);

    // Times that are not motion, so `[motion]` leaves them alone: how long something stays
    // to be read, how a gesture is recognised, how a level meter follows sound.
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
    /// A fling is projected this far ahead, in seconds (DMS swipeFlingProjectionMs 200).
    pub const FLING: f32 = 0.2;
    /// A sideways scroll ends when no scroll arrives for this long, in seconds.
    pub const WHEEL_IDLE: f32 = 0.12;
    /// The visualiser's bands: rise fast, fall slower (like cava), per second.
    pub const METER_RISE: f32 = 27.5;
    pub const METER_FALL: f32 = 8.6;
    /// The visualiser's bars gliding to their bands, per second.
    pub const METER_GLIDE: f32 = 18.0;

    // Surfaces.
    /// The only panel widths (Apple-style: a few fixed sizes, not one per panel): a small menu
    /// (power, tray, privacy, AirPods), a panel (control centre, dashboard, weather, music,
    /// capture, system), the launcher, and the wide ones (clipboard, shortcuts, files).
    pub const PANEL_S: f32 = 320.0;
    pub const PANEL_M: f32 = 400.0;
    pub const PANEL_L: f32 = 560.0;
    pub const PANEL_XL: f32 = 860.0;
    /// A panel's inner padding (a card inside it is R_PANEL − PANEL_PAD = R_CARD round).
    pub const PANEL_PAD: f32 = 12.0;
    pub const BAR: f32 = 40.0;
    /// A round item in the bar (a status icon, the tray).
    pub const BAR_ITEM: f32 = 30.0;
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
    /// The weather panel's condition, beside the temperature it goes with.
    pub const ICON_DISPLAY: f32 = 52.0;
    /// The weather's illustrated icons (Meteocons draw inside a margin of their square, so
    /// they take a larger square than a glyph for the same weight): in a list row, and the
    /// weather card's own.
    pub const WEATHER_ICON: f32 = 30.0;
    pub const WEATHER_HERO: f32 = 84.0;
    /// In the bar, beside the temperature.
    pub const WEATHER_BAR: f32 = 24.0;
}

/// A font weight (CSS / OpenType numbers: 400 regular, 500 medium, 600 semibold, 700 bold).
pub type Weight = u16;
/// Text's own weight, like the lock screen's: the regular weight looked thin and grainy at
/// bar sizes (design call, 2026-11-13). Headings go to Semibold.
pub const MEDIUM: Weight = 500;
pub const SEMIBOLD: Weight = 600;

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
        assert_eq!(
            usable_scale(crate::config::Config::default().look.radius.unwrap_or(1.0)),
            1.0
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
    fn motion_tokens_keep_their_values() {
        assert_eq!(tok::SPRING_OPEN, (19.5, 0.95));
        assert_eq!(tok::SPRING_CLOSE, (30.0, 0.95));
        assert_eq!(tok::SPRING_SHOW, (60.0, 1.0));
        assert_eq!(tok::SPRING_SNAP, (24.0, 0.86));
        assert_eq!(tok::SPRING_SCROLL, (30.0, 1.0));
        assert_eq!(tok::SPRING_LEAD, (60.0, 1.0));
        assert_eq!(tok::SPRING_TRAIL, (45.0, 1.0));
        assert_eq!((tok::HOVER_IN, tok::HOVER_OUT), (0.07, 0.12));
        assert_eq!(tok::HOLD_FLASH.as_millis(), 2200);
        assert_eq!(tok::HOLD_FLASH_LONG.as_millis(), 2200 + 1800);
        assert_eq!(tok::HOLD_OSD.as_millis(), 1400);
        assert_eq!(tok::HOLD_EVENT.as_millis(), 1400 * 2);
    }

    #[test]
    fn material_schemes_stay_readable() {
        for source in [
            0xff_3355, 0x33_cc66, 0x2266ff, 0xffcc00, 0x808080, 0x111111, 0xfafafa, 0xe991b0,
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

    #[test]
    fn a_monochrome_wallpaper_with_a_speck_of_colour_gets_a_neutral_accent() {
        let s = Scheme::dark(Seed {
            source: Some(0x4285f4),
            hue: 97.0,
            chroma: 0.036,
            coverage: 0.0,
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
