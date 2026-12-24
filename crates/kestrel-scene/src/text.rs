//! Text for scene layers: shaped by cosmic-text and drawn from a glyph cache, as iced's CPU
//! renderer does (vendor/iced_tiny_skia/src/text.rs, MIT), so text drawn by the render thread
//! matches the shell's. One difference: the scene's pixmap is RGBA (iced's is BGRA for
//! softbuffer).
//!
//! Fonts: the shell registers its own once ([`register_fonts`]). Each thread that shapes text
//! (the render thread drawing, the logic thread measuring) has its own `FontSystem` holding only
//! those fonts, so neither ever waits on the other; the font bytes are shared, not copied. What
//! they shape is shared too (`SHAPES`): a label laid out by the logic thread is drawn from the
//! same shape.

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
    // at every start). Whoever needs it first waits only for what is left. A thread that can't
    // be made at start ends the process with the error (systemd starts it again): unsaid, the
    // fonts were never ready, a waiter blocked for good and text in other scripts never got a
    // font (QA 2026-12-05).
    let made = std::thread::Builder::new()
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
    if let Err(e) = made {
        log::error!("fonts: the thread indexing the system's fonts not created: {e}; ending");
        std::process::exit(1);
    }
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

/// The fonts a new font system of font set `set` starts from: all of them once indexed (set 1),
/// the shell's own before. Chosen by the set, never by whether `FULL` is filled yet: every
/// thread's system of one set is a copy of the same database, so a font id names the same face
/// on every thread, and a run shaped on one thread can be drawn on another (`SHAPES`).
fn font_system(set: u64) -> FontSystem {
    let db = (set >= 1)
        .then(|| FULL.lock().ok().and_then(|f| f.clone()))
        .flatten()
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

/// Memory is short: this thread's measured sizes and the shaped runs kept for every thread go
/// (measured and shaped again as text is laid out and drawn).
pub fn forget_sizes() {
    SIZES.with(|m| *m.borrow_mut() = HashMap::new());
    let mut s = shapes();
    *s = Shapes {
        fonts: s.fonts,
        ..Shapes::default()
    };
}

/// Whether any font is registered: cosmic-text panics shaping with an empty font database,
/// and a panic on the render thread would stop it.
fn have_fonts() -> bool {
    FONTS.get().is_some_and(|f| !f.is_empty())
}

/// `f` with this thread's font system and the font set it is from.
fn with_system<R>(f: impl FnOnce(&mut FontSystem, u64) -> R) -> R {
    renewed();
    let set = SEEN.get();
    SYSTEM.with(|s| {
        let mut s = s.borrow_mut();
        f(s.get_or_insert_with(|| font_system(set)), set)
    })
}

/// A run shaped and laid out: what measuring and drawing both read.
pub(crate) struct Shaped {
    buffer: Buffer,
}

/// Runs shaped so far, by what they are (`Key`), for every thread: the logic thread shapes each
/// label to lay it out, and the render thread drawing that label takes the same shape instead
/// of shaping it again (a panel's first frame shaped all its text anew: 4-5 ms for a hundred
/// labels on a thread whose fonts were loaded, 10 ms on a new one; measured 2026-12-02). The
/// idea of iced's one process-wide font system (`graphics/src/text.rs`), without one lock
/// around all shaping: the lock is held to look up and insert, never to shape.
///
/// Bounded in two generations (a cheap least-recently-used): runs go into `new`; one found in
/// `old` moves to `new`; when `new` holds `SHAPES_KEPT`, it becomes `old` and the previous
/// `old` goes. At most twice `SHAPES_KEPT` shapes.
#[derive(Default)]
struct Shapes {
    /// The font set they were shaped with (`GENERATION`): font ids are only good within one.
    fonts: u64,
    new: HashMap<Key, Arc<Shaped>>,
    old: HashMap<Key, Arc<Shaped>>,
}

const SHAPES_KEPT: usize = 512;

/// Runs longer than this (bytes) are shaped where they are needed and not kept: a
/// notification's body is rarely drawn twice, and its shape is large.
const SHAPE_LONGEST: usize = 256;

static SHAPES: std::sync::LazyLock<std::sync::Mutex<Shapes>> =
    std::sync::LazyLock::new(Default::default);

impl Shapes {
    fn get(&mut self, key: &Key, fonts: u64) -> Option<Arc<Shaped>> {
        if self.fonts != fonts {
            return None;
        }
        if let Some(s) = self.new.get(key) {
            return Some(s.clone());
        }
        let s = self.old.remove(key)?;
        self.put(key.clone(), s.clone());
        Some(s)
    }

    fn put(&mut self, key: Key, shaped: Arc<Shaped>) {
        if self.new.len() >= SHAPES_KEPT {
            self.old = std::mem::take(&mut self.new);
        }
        self.new.insert(key, shaped);
    }

    fn insert(&mut self, key: Key, shaped: Arc<Shaped>, fonts: u64) {
        if self.fonts != fonts {
            // A thread still on the old font set keeps its shape to itself; a newer set
            // replaces the old set's shapes.
            if fonts < self.fonts {
                return;
            }
            *self = Shapes {
                fonts,
                ..Shapes::default()
            };
        }
        self.put(key, shaped);
    }
}

fn shapes() -> std::sync::MutexGuard<'static, Shapes> {
    SHAPES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// `run` shaped with `fs` (this thread's system, of font set `fonts`): the shape kept for every
/// thread if there is one, else shaped here and kept.
fn shaped(run: &TextRun, fs: &mut FontSystem, fonts: u64) -> Arc<Shaped> {
    if run.text.len() > SHAPE_LONGEST {
        return Arc::new(Shaped {
            buffer: run.shape(fs),
        });
    }
    let key = Key::of(run);
    if let Some(s) = shapes().get(&key, fonts) {
        return s;
    }
    let s = Arc::new(Shaped {
        buffer: run.shape(fs),
    });
    shapes().insert(key, s.clone(), fonts);
    s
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
    /// One line cut at its end with "…" when its box is narrower than it (`cut`), and willing
    /// to be laid out that narrow: a row's title or detail stays inside the row, however long.
    pub truncate: bool,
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
            truncate: false,
        }
    }

    /// Cut with "…" to the width it is laid out at (see `truncate`).
    #[must_use]
    pub fn truncated(mut self) -> TextRun {
        self.truncate = true;
        self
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
        buffer.set_size(self.wrap, None);
        if self.wrap.is_some() {
            buffer.set_wrap(cosmic_text::Wrap::WordOrGlyph);
        }
        // A run that is not wrapped is one line, whatever it was handed: a line break in it
        // (a browser's title that is a whole post, a window title, a device's name) is a space,
        // so it never spills out of its row over what is above and below it (the user's screenshot
        // 2026-12-17). Each break is one byte, as its space is: a cut's positions still match.
        if self.wrap.is_none() && self.text.contains(['\n', '\r', '\t']) {
            let one = self.text.replace(['\n', '\r', '\t'], " ");
            buffer.set_text(&one, &attrs, Shaping::Advanced, None);
        } else {
            buffer.set_text(&self.text, &attrs, Shaping::Advanced, None);
        }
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
    let size = with_system(|fs, fonts| {
        let shaped = shaped(run, fs, fonts);
        let buffer = &shaped.buffer;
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

/// `run` cut at its end with "…" to fit `width` (Core Text's tail truncation, CSS's
/// `text-overflow: ellipsis`), or `None` when it fits as it is. Cut where the shaped glyph
/// that would run past the room starts (a whole cluster, never inside a letter), then checked
/// by measuring what is drawn, a character back at a time while it is still too wide.
pub fn cut(run: &TextRun, width: f32) -> Option<TextRun> {
    let (w, _) = measure(run);
    if w <= width + 0.5 || !have_fonts() {
        return None;
    }
    let ellipsis = measure(&TextRun {
        text: "\u{2026}".into(),
        ..run.clone()
    })
    .0;
    let room = (width - ellipsis).max(0.0);
    // An unwrapped run is shaped as one line (`shape`): all of it is the line cut.
    let line = if run.wrap.is_none() {
        run.text.as_str()
    } else {
        run.text.lines().next().unwrap_or("")
    };
    let mut end = with_system(|fs, fonts| {
        let shaped = shaped(run, fs, fonts);
        shaped
            .buffer
            .layout_runs()
            .next()
            .and_then(|r| r.glyphs.iter().find(|g| g.x + g.w > room).map(|g| g.start))
            .unwrap_or(line.len())
            .min(line.len())
    });
    while !line.is_char_boundary(end) {
        end -= 1;
    }
    loop {
        let head = line[..end].trim_end();
        let shown = TextRun {
            text: format!("{head}\u{2026}"),
            ..run.clone()
        };
        if head.is_empty() || measure(&shown).0 <= width + 0.5 {
            return Some(shown);
        }
        end = head.char_indices().next_back().map_or(0, |(i, _)| i);
    }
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
        &mut out,
        None,
    );
    Some(out)
}

/// Shaped runs for drawing (each shaped once, while a layer holds it) and the glyph
/// rasteriser: what the CPU painter and the GPU's glyph atlas both draw from.
#[derive(Default)]
pub(crate) struct Shaper {
    shaped: HashMap<usize, (Arc<TextRun>, Arc<Shaped>)>,
    swash: Option<SwashCache>,
    /// The font set its shapes are from (`GENERATION`).
    fonts: u64,
}

impl Shaper {
    /// Calls `each` with every glyph of `run` laid out with its line's top-left at `at`,
    /// `scale` times its size (rounded to 1/64, so scales close together share their glyphs):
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
        with_system(|fs, fonts| {
            let (_, s) = shaped
                .entry(key)
                .or_insert_with(|| (run.clone(), self::shaped(run, fs, fonts)));
            let swash = swash.get_or_insert_with(SwashCache::new);
            let scale = (scale * 64.0).round() / 64.0;
            for line in s.buffer.layout_runs() {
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
    /// Each text colour's coverage correction (`Gamma::table`), made once per colour, not per
    /// glyph image.
    tables: HashMap<[u8; 3], [u8; 256]>,
    /// The font set its glyph images are from (`font_set`).
    fonts: u64,
}

impl Painter {
    /// Draws `run` with its line's top-left at `at`, `scale` times its size (sharp: glyphs are
    /// rasterised at that size), in `color` (straight RGBA, 0..1), inside `mask`.
    pub(crate) fn draw(
        &mut self,
        run: &Arc<TextRun>,
        at: (f32, f32),
        scale: f32,
        color: [f32; 4],
        pixmap: &mut Pixmap,
        mask: Option<&Mask>,
    ) {
        let (transform, quality) = (Transform::identity(), tiny_skia::FilterQuality::Nearest);
        let rgb = rgb8(color);
        // A new font set: glyph keys name its font ids, so images kept from the old set could
        // be another font's glyph under the same key.
        let set = font_set();
        if self.fonts != set {
            self.fonts = set;
            self.glyphs.clear();
        }
        let Self {
            shaper,
            glyphs,
            tables,
            ..
        } = self;
        shaper.glyphs(run, at, scale, |fs, swash, key, x, y| {
            let entry = glyphs.entry((key, rgb));
            let (data, placement) = match entry {
                std::collections::hash_map::Entry::Occupied(e) => e.into_mut(),
                std::collections::hash_map::Entry::Vacant(e) => {
                    let Some(image) = swash.get_image_uncached(fs, key) else {
                        return;
                    };
                    let table = tables
                        .entry(rgb)
                        .or_insert_with(|| Gamma::of_rgb(rgb).table());
                    e.insert((rasterise(&image, rgb, table), image.placement))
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
        // A colour's table is 256 bytes; text takes a few inks, but a fading colour takes many.
        if self.tables.len() > 64 {
            self.tables.clear();
        }
    }
}

/// The text colour's correction of glyph coverage: Skia's mask gamma
/// (`src/core/SkMaskGamma.cpp`, `SkTMaskGamma_build_correcting_lut`, BSD), with Skia's own
/// defaults (`include/core/SkTypes.h`: `SK_GAMMA_EXPONENT` 0, the sRGB curve;
/// `SK_GAMMA_CONTRAST` 0.5).
///
/// kestrel blends in sRGB space (tiny-skia, and the GPU's `premul(colour) * coverage`), so a
/// glyph's edge pixel half covered by near-white text on a dark surface came out at sRGB 0.5,
/// 21 % luminance instead of 50 %: light text was drawn thinner than its weight, and every word
/// was set a weight heavier to make up for it (DESIGN-SYSTEM §0.2 fact 3). Skia guesses the
/// background as the text's opposite luminance, works out the colour the pixel should have
/// had if covered in linear light, and gives the blend the coverage that produces it; then it
/// adds `CONTRAST`, tapering to nothing as the text gets lighter, so dark text on light keeps
/// its stems. The same correction on both paths: the CPU's glyph images (`rasterise`) and the
/// GPU's mask glyphs (`gpu/shader.rs`, `text_cover`, from [`Gamma::packed`]).
///
/// Skia rounds the luminance to eight steps to bound its table cache; here it is exact (the
/// CPU keeps glyphs per colour anyway, and the GPU computes per pixel). Colour glyphs (emoji)
/// are drawn as they are, as Skia's are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Gamma {
    /// The text's luminance, sRGB-encoded (Skia's `src`).
    src: f32,
    /// It in linear light (`linSrc`).
    lin_src: f32,
    /// The guessed background's, `1 - src`, in linear light (`linDst`).
    lin_dst: f32,
    /// `CONTRAST` tapered by the background's luminance (`adjustedContrast`).
    contrast: f32,
}

/// Skia's `SK_GAMMA_CONTRAST`: "a good compromise. With lower values small text appears
/// washed out (though correctly so)".
const CONTRAST: f32 = 0.5;

impl Gamma {
    /// The correction for text in `color` (straight, 0..1; its alpha plays no part, as in
    /// Skia), from its 8-bit channels: what the CPU keeps its glyph images by.
    pub(crate) fn of(color: [f32; 4]) -> Gamma {
        Gamma::of_rgb(rgb8(color))
    }

    fn of_rgb(rgb: [u8; 3]) -> Gamma {
        // `SkComputeLuminance`: BT.709's weights in 1.8 fixed point, on the encoded channels
        // (`SkScalerContext::PreprocessRec` for 8-bit masks).
        let lum = (u32::from(rgb[0]) * 54 + u32::from(rgb[1]) * 183 + u32::from(rgb[2]) * 19) >> 8;
        let src = lum as f32 / 255.0;
        let lin_dst = srgb_to_linear(1.0 - src);
        Gamma {
            src,
            lin_src: srgb_to_linear(src),
            lin_dst,
            contrast: CONTRAST * lin_dst,
        }
    }

    /// For the GPU's instance (`text_cover` reads them in this order).
    pub(crate) fn packed(self) -> [f32; 4] {
        [self.src, self.lin_src, self.lin_dst, self.contrast]
    }

    /// `correct` for every 8-bit coverage: what the CPU's glyph images are made with.
    fn table(self) -> [u8; 256] {
        std::array::from_fn(|i| (self.correct(i as f32 / 255.0) * 255.0).round() as u8)
    }

    /// Coverage `a` (0..1) as the blend must be given it.
    pub(crate) fn correct(self, a: f32) -> f32 {
        let srca = a + (1.0 - a) * self.contrast * a;
        let dst = 1.0 - self.src;
        // Text and its guessed background alike: only the contrast, as Skia (the division
        // below is unstable there).
        if (self.src - dst).abs() < 1.0 / 256.0 {
            return srca;
        }
        let out = linear_to_srgb(self.lin_src * srca + (1.0 - srca) * self.lin_dst);
        ((out - dst) / (self.src - dst)).clamp(0.0, 1.0)
    }
}

/// The sRGB curve (`SkSRGBColorSpaceLuminance`).
fn srgb_to_linear(v: f32) -> f32 {
    if v <= 0.04045 {
        v / 12.92
    } else {
        ((v + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(l: f32) -> f32 {
    if l <= 0.003_130_8 {
        l * 12.92
    } else {
        1.055 * l.powf(1.0 / 2.4) - 0.055
    }
}

/// A straight colour's 8-bit channels.
fn rgb8(color: [f32; 4]) -> [u8; 3] {
    [
        (color[0] * 255.0).round() as u8,
        (color[1] * 255.0).round() as u8,
        (color[2] * 255.0).round() as u8,
    ]
}

/// A glyph image as premultiplied RGBA in `rgb`, its coverage corrected for that colour by
/// `table` (`Gamma::table`).
fn rasterise(image: &cosmic_text::SwashImage, rgb: [u8; 3], table: &[u8; 256]) -> Vec<u8> {
    let n = image.placement.width as usize * image.placement.height as usize;
    let mut out = Vec::with_capacity(n * 4);
    match image.content {
        cosmic_text::SwashContent::Mask => {
            for &a in image.data.iter().take(n) {
                let a = table[usize::from(a)];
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
                include_bytes!("../../../assets/fonts/kestrel-Inter-Regular.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-Inter-SemiBold.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-InterDisplay-Regular.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-InterDisplay-SemiBold.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-icons.ttf"),
            ],
            "kestrel Inter",
        );
    }

    /// A run that is not wrapped is one line whatever it holds (a title that is a whole post),
    /// and is cut as one; a wrapped run keeps its breaks.
    #[test]
    fn an_unwrapped_run_is_one_line() {
        fonts();
        let one = TextRun::new("Day one\n\nI looked at my director", 13.0, 400);
        let (_, h) = measure(&one);
        assert_eq!(h, one.line_height(), "one line tall");
        let cut = cut(&one, 60.0).expect("cut");
        assert!(
            cut.text.ends_with('\u{2026}') && cut.text.len() > 4,
            "{:?}",
            cut.text
        );
        let para = one.clone().wrapped(1000.0, 1.3);
        assert!(
            measure(&para).1 > one.line_height(),
            "a paragraph keeps its lines"
        );
    }

    /// The family of the font that drew each glyph of `run`.
    fn drawn_by(run: &TextRun) -> Vec<String> {
        with_system(|fs, _| {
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

    /// kestrel's icons and text come from kestrel's own fonts at every weight asked, with the
    /// system's fonts in too: a font weight that did not match exactly once handed the icons'
    /// code points to other installed fonts (a Nerd Font's magnet for the thermometer,
    /// 2026-11-23), and the system's own Inter (36 cuts) must never stand in for kestrel's.
    #[test]
    fn icons_and_text_are_drawn_by_kestrels_own_fonts() {
        fonts();
        wait_for_system_fonts();
        for weight in [300, 400, 500, 600, 700] {
            // Thermometer, and the CPU and memory marks kestrel draws itself in the private-use area,
            // where Nerd Fonts have glyphs of their own (crates/kestrel-icons, tools/icons).
            let mut icons = TextRun::new("\u{f076}\u{f8fa}\u{f8f9}", 16.0, weight);
            icons.family = Some("kestrel Icons".into());
            let by = drawn_by(&icons);
            assert!(
                !by.is_empty() && by.iter().all(|f| f == "kestrel Icons"),
                "icons at weight {weight} drawn by {by:?}"
            );
            let by = drawn_by(&TextRun::new("Settings Il1 12:05", 13.0, weight));
            assert!(
                !by.is_empty() && by.iter().all(|f| f == "kestrel Inter"),
                "text at weight {weight} drawn by {by:?}"
            );
            let mut display = TextRun::new("21:45 Il1", 48.0, weight);
            display.family = Some("kestrel Inter Display".into());
            let by = drawn_by(&display);
            assert!(
                !by.is_empty() && by.iter().all(|f| f == "kestrel Inter Display"),
                "display text at weight {weight} drawn by {by:?}"
            );
        }
    }

    /// A label measured on one thread (the logic thread laying it out) is drawn on another (a
    /// render thread) from the same shape, not shaped again.
    #[test]
    fn a_run_measured_on_one_thread_is_drawn_from_its_shape_on_another() {
        fonts();
        // One font set on both threads (shapes are kept within one).
        wait_for_system_fonts();
        let run = Arc::new(TextRun::new("Shaped once 4711", 13.0, 500));
        measure(&run);
        let kept = with_system(|fs, set| shaped(&run, fs, set));
        let drawn = std::thread::spawn(move || {
            let mut s = Shaper::default();
            s.glyphs(&run, (0.0, 0.0), 1.0, |_, _, _, _, _| {});
            s.shaped.values().next().map(|(_, s)| s.clone())
        })
        .join()
        .ok()
        .flatten();
        assert!(drawn.is_some_and(|d| Arc::ptr_eq(&d, &kept)));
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

#[cfg(test)]
mod timing {
    use super::*;
    use std::time::Instant;

    #[test]
    #[ignore]
    fn open_costs() {
        register_fonts(
            &[
                include_bytes!("../../../assets/fonts/kestrel-Inter-Regular.ttf"),
                include_bytes!("../../../assets/fonts/kestrel-icons.ttf"),
            ],
            "kestrel Inter",
        );
        wait_for_system_fonts();
        let words = [
            "Wi-Fi",
            "Bluetooth",
            "Do Not Disturb",
            "Night Light",
            "Airplane mode",
            "Volume",
            "Brightness",
            "Battery 82%",
            "Connected",
            "Not connected",
            "Settings",
            "Power",
            "Headphones",
            "Speakers",
            "Microphone",
            "Screen recording",
            "Dark style",
            "12:30 PM",
            "Monday, 2 December",
            "Calendar",
            "No events",
            "Weather 21°",
            "Clipboard",
            "Files",
        ];
        let runs = move || -> Vec<Arc<TextRun>> {
            (0..100)
                .map(|i| {
                    let w = words[i % words.len()];
                    let mut r = TextRun::new(
                        format!("{w} {}", i / words.len()),
                        13.0 + (i % 3) as f32,
                        [400, 500, 600][i % 3],
                    );
                    if i % 10 == 0 {
                        r = TextRun::new("\u{f076}\u{f8fa}", 16.0, 400);
                        r.family = Some("kestrel Icons".into());
                    }
                    Arc::new(r)
                })
                .collect()
        };
        let shape_all = |runs: &[Arc<TextRun>]| {
            let mut s = Shaper::default();
            let mut n = 0;
            for r in runs {
                s.glyphs(r, (0.0, 0.0), 1.0, |_, _, _, _, _| n += 1);
            }
            n
        };
        let ms = |t: Instant| t.elapsed().as_secs_f64() * 1e3;
        let t = Instant::now();
        let spawned = std::thread::spawn(Instant::now).join().unwrap();
        eprintln!(
            "thread spawn to running: {:.3} ms",
            (spawned - t).as_secs_f64() * 1e3
        );
        let t = Instant::now();
        let fs = font_system(1);
        eprintln!("font system from {} faces: {:.3} ms", fs.db().len(), ms(t));
        drop(fs);
        for round in 0..3 {
            std::thread::spawn(move || {
                forget_sizes();
                let t = Instant::now();
                let n = shape_all(&runs());
                eprintln!(
                    "{round} new thread, nothing kept, 100 runs ({n} glyphs): {:.3} ms",
                    ms(t)
                );
                forget_sizes();
                let t = Instant::now();
                shape_all(&runs());
                eprintln!("{round} same thread, nothing kept: {:.3} ms", ms(t));
                let t = Instant::now();
                shape_all(&runs());
                eprintln!("{round} same thread, shapes kept: {:.3} ms", ms(t));
            })
            .join()
            .unwrap();
            std::thread::spawn(move || {
                let t = Instant::now();
                shape_all(&runs());
                eprintln!("{round} new thread, shapes kept: {:.3} ms", ms(t));
            })
            .join()
            .unwrap();
        }
    }
}
