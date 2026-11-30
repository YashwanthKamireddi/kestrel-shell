//! Text for scene layers: shaped by cosmic-text and drawn from a glyph cache, as iced's CPU
//! renderer does (vendor/iced_tiny_skia/src/text.rs, MIT), so text drawn by the render thread
//! matches the shell's. One difference: the scene's pixmap is RGBA (iced's is BGRA for
//! softbuffer).
//!
//! Fonts: the shell registers its own once ([`register_fonts`]). Each thread that shapes text
//! (the render thread drawing, the logic thread measuring) has its own `FontSystem` holding only
//! those fonts, so neither ever waits on the other; the font bytes are shared, not copied.

use std::cell::RefCell;
use std::collections::HashMap;
use std::sync::{Arc, OnceLock};

use cosmic_text::{Attrs, Buffer, Family, FontSystem, Metrics, Shaping, SwashCache, Weight};
use tiny_skia::{Mask, Pixmap, PixmapPaint, PixmapRef, Transform};

/// Where shaping learns which installed fonts have a character without opening them
/// (vendor/cosmic-text patch 43): the shell gives it fontconfig's cache.
pub use cosmic_text::{Coverage, set_coverage};

static FONTS: OnceLock<Vec<&'static [u8]>> = OnceLock::new();
static FAMILY: OnceLock<String> = OnceLock::new();

/// The shell's fonts (each a whole font file) and the family text uses unless a run names
/// another. Called once, before any text is shaped; later calls are ignored.
pub fn register_fonts(fonts: &[&'static [u8]], family: &str) {
    let _ = FONTS.set(fonts.to_vec());
    let _ = FAMILY.set(family.to_string());
    // The system's fonts indexed on a thread of their own from now: ~11-45 ms of reading font
    // files that held up the first bar's layout on the UI thread (the journal's `Configured`
    // at every start). Whoever needs it first waits only for what is left.
    let _ = std::thread::Builder::new()
        .name("kestrel-fonts".into())
        .spawn(|| {
            let full = Arc::new(full_database());
            if let Ok(mut f) = FULL.lock() {
                *f = Some(full);
            }
            GENERATION.store(1, std::sync::atomic::Ordering::Release);
            let (lock, ready) = &*READY;
            if let Ok(mut r) = lock.lock() {
                *r = true;
                ready.notify_all();
            }
        });
}

/// The system's fonts joined the shell's (`GENERATION` 1): each thread's font system starts over
/// from the full set at its next text, and its kept sizes and shapes go (their font ids are the
/// old set's).
static GENERATION: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
static FULL: std::sync::Mutex<Option<Arc<cosmic_text::fontdb::Database>>> =
    std::sync::Mutex::new(None);
static READY: std::sync::LazyLock<(std::sync::Mutex<bool>, std::sync::Condvar)> =
    std::sync::LazyLock::new(Default::default);

/// The font set in use now (`GENERATION`): glyph keys and shapes are only good within one.
pub(crate) fn font_set() -> u64 {
    GENERATION.load(std::sync::atomic::Ordering::Acquire)
}

/// Waits until the system's fonts are in (`register_fonts` indexes them on a thread of its
/// own). Blocking: for a background task; what drew before with the shell's own fonts draws
/// again after it (text that needed another font gets it then).
pub fn wait_for_system_fonts() {
    let (lock, ready) = &*READY;
    let Ok(mut r) = lock.lock() else {
        return;
    };
    while !*r {
        r = match ready.wait(r) {
            Ok(r) => r,
            Err(_) => return,
        };
    }
}

/// The shell's own fonts only: there at once, for text drawn before the system's are in (the
/// first bar waited for all of them: up to 555 ms after a reboot, 2026-11-23).
fn own_database() -> Arc<cosmic_text::fontdb::Database> {
    static DB: OnceLock<Arc<cosmic_text::fontdb::Database>> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = cosmic_text::fontdb::Database::new();
        for bytes in FONTS.get().into_iter().flatten() {
            db.load_font_source(cosmic_text::fontdb::Source::Binary(Arc::new(*bytes)));
        }
        if let Some(f) = FAMILY.get() {
            db.set_sans_serif_family(f.clone());
        }
        Arc::new(db)
    })
    .clone()
}

/// The shell's fonts and the system's as fallbacks (emoji in a device's name, other scripts),
/// indexed once for the whole process; each thread's `FontSystem` starts from a copy (a render
/// thread made for every panel opening re-parsed every font file, which held up the panel's
/// first frame).
fn full_database() -> cosmic_text::fontdb::Database {
    let mut db = cosmic_text::fontdb::Database::new();
    db.load_system_fonts();
    for bytes in FONTS.get().into_iter().flatten() {
        db.load_font_source(cosmic_text::fontdb::Source::Binary(Arc::new(*bytes)));
    }
    if let Some(f) = FAMILY.get() {
        db.set_sans_serif_family(f.clone());
    }
    db
}

/// The fonts a new font system starts from: all of them once indexed, the shell's own before.
fn font_system() -> FontSystem {
    let db = FULL
        .lock()
        .ok()
        .and_then(|f| f.clone())
        .unwrap_or_else(own_database);
    FontSystem::new_with_locale_and_db("en-US".into(), (*db).clone())
}

thread_local! {
    static SYSTEM: RefCell<Option<FontSystem>> = const { RefCell::new(None) };
    /// The font set this thread's system and kept sizes are from (`GENERATION`).
    static SEEN: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Sizes measured on this thread (`measure`).
    static SIZES: RefCell<HashMap<Key, (f32, f32)>> = RefCell::new(HashMap::new());
}

/// Whether the font set changed since this thread last looked: its system and kept sizes are
/// dropped (they are rebuilt from the new set). True once per change per thread.
fn renewed() -> bool {
    let now = GENERATION.load(std::sync::atomic::Ordering::Acquire);
    if SEEN.get() == now {
        return false;
    }
    SEEN.set(now);
    SYSTEM.with(|s| *s.borrow_mut() = None);
    SIZES.with(|m| m.borrow_mut().clear());
    true
}

/// Memory is short: this thread's measured sizes go (measured again as text is laid out).
pub fn forget_sizes() {
    SIZES.with(|m| *m.borrow_mut() = HashMap::new());
}

/// Whether any font is registered: cosmic-text panics shaping with an empty font database,
/// and a panic on the render thread would stop it.
fn have_fonts() -> bool {
    FONTS.get().is_some_and(|f| !f.is_empty())
}

fn with_system<R>(f: impl FnOnce(&mut FontSystem) -> R) -> R {
    renewed();
    SYSTEM.with(|s| {
        let mut s = s.borrow_mut();
        f(s.get_or_insert_with(font_system))
    })
}

/// A run of text: what it says and how it is set. Its colour is the layer's fill. One line,
/// unless it wraps (`wrapped`).
#[derive(Clone, Debug, PartialEq)]
pub struct TextRun {
    pub text: String,
    /// Logical pixels.
    pub size: f32,
    /// CSS weight (400 regular, 500 medium, 600 semibold).
    pub weight: u16,
    /// A font family registered with [`register_fonts`]; `None`: the default family.
    pub family: Option<String>,
    /// Broken into lines at most this wide (between words; inside a word too long for a line).
    pub wrap: Option<f32>,
    /// A line's height as a multiple of the size (1.3 unless set).
    pub leading: Option<f32>,
    /// Every digit the same width (OpenType `tnum`): a number that changes in place (a clock)
    /// keeps its width, so nothing beside it moves.
    pub tabular: bool,
    /// Tracking: space added after every character, in ems (negative: tighter). Optical
    /// tracking, as Apple's system font sets it per size (bigger text tighter); 0 unless set.
    pub tracking: f32,
}

impl TextRun {
    pub fn new(text: impl Into<String>, size: f32, weight: u16) -> TextRun {
        TextRun {
            text: text.into(),
            size,
            weight,
            family: None,
            wrap: None,
            leading: None,
            tabular: false,
            tracking: 0.0,
        }
    }

    /// With `em` of tracking after every character (see `tracking`).
    #[must_use]
    pub fn tracked(mut self, em: f32) -> TextRun {
        self.tracking = em;
        self
    }

    /// With tabular digits (see `tabular`), as GNOME's top-bar clock sets them.
    #[must_use]
    pub fn tabular(mut self) -> TextRun {
        self.tabular = true;
        self
    }

    /// Wrapped at `width`, lines `leading` × its size apart (iced's `Wrapping::WordOrGlyph` and
    /// `LineHeight::Relative`).
    #[must_use]
    pub fn wrapped(mut self, width: f32, leading: f32) -> TextRun {
        self.wrap = Some(width);
        self.leading = Some(leading);
        self
    }

    pub fn line_height(&self) -> f32 {
        (self.size * self.leading.unwrap_or(1.3)).round()
    }

    fn shape(&self, fs: &mut FontSystem) -> Buffer {
        let mut buffer = Buffer::new(fs, Metrics::new(self.size, self.line_height()));
        let family = match &self.family {
            Some(f) => Family::Name(f),
            None => Family::SansSerif,
        };
        let mut attrs = Attrs::new().family(family).weight(Weight(self.weight));
        if self.tabular {
            let mut f = cosmic_text::FontFeatures::new();
            f.enable(cosmic_text::FeatureTag::new(b"tnum"));
            attrs = attrs.font_features(f);
        }
        if self.tracking != 0.0 {
            attrs = attrs.letter_spacing(self.tracking);
        }
        buffer.set_size(fs, self.wrap, None);
        if self.wrap.is_some() {
            buffer.set_wrap(fs, cosmic_text::Wrap::WordOrGlyph);
        }
        buffer.set_text(fs, &self.text, &attrs, Shaping::Advanced, None);
        buffer.shape_until_scroll(fs, false);
        buffer
    }
}

/// The run's size as it will be drawn (its widest line, its lines' height), measured with the
/// same fonts and shaping the render thread draws with, so layout and drawing agree.
///
/// Kept per thread by what the run is (its words, size, weight, family, wrap, leading): a view
/// laid out after every change measures the same labels again and again, and shaping each one
/// anew cost a panel of rows ~10 ms per update (the clipboard froze, 2026-11-21).
pub fn measure(run: &TextRun) -> (f32, f32) {
    if !have_fonts() {
        return (0.0, run.line_height());
    }
    renewed();
    let key = Key::of(run);
    if let Some(hit) = SIZES.with(|m| m.borrow().get(&key).copied()) {
        return hit;
    }
    let size = with_system(|fs| {
        let buffer = run.shape(fs);
        // Tracking follows every character, the last one too: a line's ink ends one tracking
        // before its advance does (CSS's trailing letter-spacing), so that one is not counted
        // and centred text stays centred.
        let trail = run.tracking * run.size;
        let (width, lines) = buffer.layout_runs().fold((0.0f32, 0usize), |(w, n), r| {
            let line = if r.glyphs.is_empty() {
                0.0
            } else {
                (r.line_w - trail).max(0.0)
            };
            (w.max(line), n + 1)
        });
        (width.ceil(), run.line_height() * lines.max(1) as f32)
    });
    SIZES.with(|m| {
        let mut m = m.borrow_mut();
        // Bounded: a long session of changing text (a clock, a filter) never grows it for good.
        if m.len() > 4096 {
            m.clear();
        }
        m.insert(key, size);
    });
    size
}

/// What a measured size depends on.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Key {
    text: String,
    size: u32,
    weight: u16,
    family: Option<String>,
    wrap: Option<u32>,
    leading: Option<u32>,
    tabular: bool,
    tracking: u32,
}

impl Key {
    fn of(run: &TextRun) -> Key {
        Key {
            text: run.text.clone(),
            size: run.size.to_bits(),
            weight: run.weight,
            family: run.family.clone(),
            wrap: run.wrap.map(f32::to_bits),
            leading: run.leading.map(f32::to_bits),
            tabular: run.tabular,
            tracking: run.tracking.to_bits(),
        }
    }
}

/// `run` drawn alone in white on a transparent picture its measured size (plus `pad` pixels
/// all round): its coverage, for a look made from it (the lock screen's glass clock). `None`
/// with no fonts or no size.
pub fn picture(run: &Arc<TextRun>, pad: u32) -> Option<Pixmap> {
    let (w, h) = measure(run);
    let mut out = Pixmap::new(w.ceil() as u32 + 2 * pad, h.ceil() as u32 + 2 * pad)?;
    Painter::default().draw(
        run,
        (pad as f32, pad as f32),
        1.0,
        [1.0, 1.0, 1.0, 1.0],
        None,
        &mut out,
        None,
    );
    Some(out)
}

/// Shaped runs for drawing (each shaped once, while a layer holds it) and the glyph
/// rasteriser: what the CPU painter and the GPU's glyph atlas both draw from.
#[derive(Default)]
pub(crate) struct Shaper {
    shaped: HashMap<usize, (Arc<TextRun>, Buffer)>,
    swash: Option<SwashCache>,
    /// The font set its shapes are from (`GENERATION`).
    fonts: u64,
}

impl Shaper {
    /// Calls `each` with every glyph of `run` laid out with its line's top-left at `at`,
    /// `scale` times its size (rounded to 1/64 so a press animation makes only a few sizes):
    /// the glyph's key, and the pixel its placement is measured from (the glyph image's top
    /// left is `x + placement.left`, `y - placement.top`). `each` gets the font system and
    /// rasteriser too, to make the glyph's image.
    pub(crate) fn glyphs(
        &mut self,
        run: &Arc<TextRun>,
        (x, y): (f32, f32),
        scale: f32,
        mut each: impl FnMut(&mut FontSystem, &mut SwashCache, cosmic_text::CacheKey, i32, i32),
    ) {
        if !have_fonts() {
            return;
        }
        let set = font_set();
        if self.fonts != set {
            self.fonts = set;
            self.shaped.clear();
        }
        let key = Arc::as_ptr(run) as usize;
        let Self { shaped, swash, .. } = self;
        with_system(|fs| {
            let (_, buffer) = shaped
                .entry(key)
                .or_insert_with(|| (run.clone(), run.shape(fs)));
            let swash = swash.get_or_insert_with(SwashCache::new);
            let scale = (scale * 64.0).round() / 64.0;
            for line in buffer.layout_runs() {
                let dy = (line.line_y * scale).round() as i32;
                for glyph in line.glyphs {
                    let physical = glyph.physical((x, y), scale);
                    each(fs, swash, physical.cache_key, physical.x, physical.y + dy);
                }
            }
        });
    }

    /// After a frame: shaped runs no layer holds any more are let go (the cache holds one
    /// reference of its own).
    pub(crate) fn end_frame(&mut self) {
        self.shaped.retain(|_, (run, _)| Arc::strong_count(run) > 1);
    }
}

/// The CPU's text: shaped runs and rasterised glyphs (each once per colour), as iced's
/// GlyphCache keeps them.
#[derive(Default)]
pub(crate) struct Painter {
    shaper: Shaper,
    glyphs: HashMap<(cosmic_text::CacheKey, [u8; 3]), (Vec<u8>, cosmic_text::Placement)>,
    /// The font set its glyph images are from (`font_set`).
    fonts: u64,
}

impl Painter {
    /// Draws `run` with its line's top-left at `at`, `scale` times its size (sharp: glyphs are
    /// rasterised at that size), in `color` (straight RGBA, 0..1), inside `mask`; `turn`:
    /// degrees about a point (smoothly sampled then).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn draw(
        &mut self,
        run: &Arc<TextRun>,
        at: (f32, f32),
        scale: f32,
        color: [f32; 4],
        turn: Option<(f32, (f32, f32))>,
        pixmap: &mut Pixmap,
        mask: Option<&Mask>,
    ) {
        let (transform, quality) = match turn {
            Some((deg, (px, py))) => (
                Transform::from_rotate_at(deg, px, py),
                tiny_skia::FilterQuality::Bilinear,
            ),
            None => (Transform::identity(), tiny_skia::FilterQuality::Nearest),
        };
        let rgb = [
            (color[0] * 255.0).round() as u8,
            (color[1] * 255.0).round() as u8,
            (color[2] * 255.0).round() as u8,
        ];
        // A new font set: glyph keys name its font ids, so images kept from the old set could
        // be another font's glyph under the same key.
        let set = font_set();
        if self.fonts != set {
            self.fonts = set;
            self.glyphs.clear();
        }
        let glyphs = &mut self.glyphs;
        self.shaper.glyphs(run, at, scale, |fs, swash, key, x, y| {
            let entry = glyphs.entry((key, rgb));
            let (data, placement) = match entry {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(image) = swash.get_image_uncached(fs, key) else {
                        return;
                    };
                    e.insert((rasterise(&image, rgb), image.placement))
                }
            };
            if placement.width == 0 || placement.height == 0 {
                return;
            }
            let Some(glyph_map) = PixmapRef::from_bytes(data, placement.width, placement.height)
            else {
                return;
            };
            pixmap.draw_pixmap(
                x + placement.left,
                y - placement.top,
                glyph_map,
                &PixmapPaint {
                    opacity: color[3],
                    quality,
                    ..PixmapPaint::default()
                },
                transform,
                mask,
            );
        });
    }

    /// After a frame: shaped runs no layer holds any more are let go.
    pub(crate) fn end_frame(&mut self) {
        self.shaper.end_frame();
        // Glyphs are small and shared by every run; kept up to a bound, then started over.
        if self.glyphs.len() > 4096 {
            self.glyphs.clear();
        }
    }
}

/// A glyph image as premultiplied RGBA in `rgb`.
fn rasterise(image: &cosmic_text::SwashImage, rgb: [u8; 3]) -> Vec<u8> {
    let n = image.placement.width as usize * image.placement.height as usize;
    let mut out = Vec::with_capacity(n * 4);
    match image.content {
        cosmic_text::SwashContent::Mask => {
            for &a in image.data.iter().take(n) {
                let c = tiny_skia::ColorU8::from_rgba(rgb[0], rgb[1], rgb[2], a).premultiply();
                out.extend([c.red(), c.green(), c.blue(), c.alpha()]);
            }
        }
        cosmic_text::SwashContent::Color => {
            for px in image.data.as_chunks::<4>().0.iter().take(n) {
                let c = tiny_skia::ColorU8::from_rgba(px[0], px[1], px[2], px[3]).premultiply();
                out.extend([c.red(), c.green(), c.blue(), c.alpha()]);
            }
        }
        cosmic_text::SwashContent::SubpixelMask => out.resize(n * 4, 0),
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    /// kestrel's own fonts, from the repository: its text font and its icon font.
    fn fonts() {
        register_fonts(
            &[
                include_bytes!("../../../assets/fonts/Rubik-Medium.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-icons.ttf"),
            ],
            "Rubik",
        );
    }

    /// The family of the font that drew each glyph of `run`.
    fn drawn_by(run: &TextRun) -> Vec<String> {
        with_system(|fs| {
            let buffer = run.shape(fs);
            let ids: Vec<_> = buffer
                .layout_runs()
                .flat_map(|r| r.glyphs.iter().map(|g| g.font_id))
                .collect();
            ids.into_iter()
                .map(|id| {
                    fs.db()
                        .face(id)
                        .and_then(|f| f.families.first().map(|(n, _)| n.clone()))
                        .unwrap_or_default()
                })
                .collect()
        })
    }

    /// kestrel's icons and text come from kestrel's own fonts at every weight asked: a font
    /// weight that did not match exactly once handed the icons' code points to other installed
    /// fonts (a Nerd Font's magnet for the thermometer, 2026-11-23).
    #[test]
    fn icons_and_text_are_drawn_by_kestrels_own_fonts() {
        fonts();
        for weight in [400, 500, 600, 700] {
            // Thermometer, CPU, memory stick (src/ui/icon.rs).
            let mut icons = TextRun::new("\u{f076}\u{e322}\u{f7a3}", 16.0, weight);
            icons.family = Some("kestrel Icons".into());
            let by = drawn_by(&icons);
            assert!(
                !by.is_empty() && by.iter().all(|f| f == "kestrel Icons"),
                "icons at weight {weight} drawn by {by:?}"
            );
            let by = drawn_by(&TextRun::new("Settings 12:05", 13.0, weight));
            assert!(
                !by.is_empty() && by.iter().all(|f| f == "Rubik"),
                "text at weight {weight} drawn by {by:?}"
            );
        }
    }

    #[test]
    fn measuring_and_drawing_agree() {
        fonts();
        let run = Arc::new(TextRun::new("Hello 12:30", 14.0, 400));
        let (w, h) = measure(&run);
        assert!(w > 40.0 && w < 200.0 && h >= 14.0, "{w}x{h}");
        let mut pixmap = Pixmap::new(300, 40).unwrap();
        let mut p = Painter::default();
        p.draw(
            &run,
            (10.0, 10.0),
            1.0,
            [1.0, 1.0, 1.0, 1.0],
            None,
            &mut pixmap,
            None,
        );
        // Ink only inside the measured box (plus a pixel of anti-aliasing).
        let mut ink = 0;
        for (i, px) in pixmap.pixels().iter().enumerate() {
            if px.alpha() > 0 {
                ink += 1;
                let (x, y) = ((i % 300) as f32, (i / 300) as f32);
                assert!(
                    x >= 9.0 && x <= 10.0 + w + 1.0 && y >= 9.0 && y <= 10.0 + h + 1.0,
                    "{x},{y}"
                );
            }
        }
        assert!(ink > 50, "drew {ink} pixels");
    }
}
