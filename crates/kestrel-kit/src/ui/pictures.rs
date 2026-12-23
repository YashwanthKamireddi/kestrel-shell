//! Pictures for the kit: files and app icons drawn sharp at their size (SVG rasterised, PNGs
//! scaled once), rounded and fitted copies kept so a list never decodes twice, and
//! notification pixel data.

/// A picture ready to draw: premultiplied RGBA, as the scene shows it, shared by every layer
/// that shows it (one copy in memory, made once).
pub type Picture = std::sync::Arc<kestrel_scene::tiny_skia::Pixmap>;

/// A picture from straight (not premultiplied) RGBA pixels, `w` × `h`, premultiplied as the
/// scene draws it (an opaque pixel is left as it is: most of a photo or a screenshot). None if
/// they do not make one (no pixels, or fewer than `w` × `h`). The one conversion: the
/// renderer's own copy (`render::pixmap`) went.
pub fn picture_rgba(w: u32, h: u32, mut px: Vec<u8>) -> Option<Picture> {
    for c in px.as_chunks_mut::<4>().0 {
        let a = u16::from(c[3]);
        if a < 255 {
            for v in &mut c[..3] {
                *v = ((u16::from(*v) * a + 127) / 255) as u8;
            }
        }
    }
    let size = kestrel_scene::tiny_skia::IntSize::from_wh(w, h)?;
    kestrel_scene::tiny_skia::Pixmap::from_vec(px, size).map(std::sync::Arc::new)
}

/// Device pixels per logical pixel to prepare pictures for: every screen here runs at scale 1,
/// and a picture made larger is shrunk by the renderer's plain filter (jagged round edges).
pub(super) const PICTURE_SCALE: f32 = 1.0;

/// `img` resized to `size` logical px with a high-quality filter. The renderer scales
/// pictures with a plain bilinear filter, which turns a 256 px app icon drawn at 20 px into a
/// jagged, pixelated one; done here once, it stays smooth.
pub fn sharp_image(img: &::image::RgbaImage, size: f32) -> Option<Picture> {
    let px = (size * PICTURE_SCALE).round().max(1.0) as u32;
    let (w, h) = img.dimensions();
    let out = if w > px || h > px {
        let (tw, th) = if w >= h {
            (
                px,
                (u64::from(h) * u64::from(px) / u64::from(w)).max(1) as u32,
            )
        } else {
            (
                (u64::from(w) * u64::from(px) / u64::from(h)).max(1) as u32,
                px,
            )
        };
        ::image::imageops::resize(img, tw, th, ::image::imageops::FilterType::Lanczos3)
    } else {
        img.clone()
    };
    let (w, h) = out.dimensions();
    picture_rgba(w, h, out.into_raw())
}

/// A picture file prepared by `sharp_image` (decoded by content, once per file and size).
/// None when it does not decode (the renderer aborts on undecodable pictures).
/// An SVG file rendered to `size` logical px (aspect kept, centred in a square).
pub fn svg_pixels(path: &std::path::Path, size: f32) -> Option<Picture> {
    read_on_ui_thread(&path.to_string_lossy());
    let data = std::fs::read(path)
        .map_err(|e| undecodable(path, &format!("it can't be read: {e}")))
        .ok()?;
    let made = svg_data(&data, size);
    if made.is_none() {
        undecodable(path, "it is not an SVG picture resvg can draw");
    }
    made
}

/// A picture file that could not be made into a picture: said in the journal once per file,
/// naming it and why. The miss is cached for good (it is not read again), and before, nothing
/// said which file a generic glyph or a blank tile stood for (QA 2026-12-05). A file that is no
/// longer there is not an error (a notification's picture in /tmp, an image since deleted: it
/// was said as one at every start, 2026-12-17); only a debug line.
fn undecodable(path: &std::path::Path, why: &str) {
    use std::collections::HashSet;
    use std::sync::{LazyLock, Mutex};
    if !path.exists() {
        log::debug!("picture {}: gone", path.display());
        return;
    }
    static TOLD: LazyLock<Mutex<HashSet<std::path::PathBuf>>> = LazyLock::new(Default::default);
    if let Ok(mut told) = TOLD.lock()
        && told.insert(path.to_path_buf())
    {
        log::error!("picture {}: {why}", path.display());
    }
}

/// The view or handler that asked for a picture: the first frame of the call stack in
/// kestrel's own code outside the picture helpers (the installed build keeps its symbols).
fn asked_by() -> String {
    let trace = std::backtrace::Backtrace::force_capture().to_string();
    trace
        .lines()
        .map(str::trim)
        .filter_map(|l| l.split_once(": ").map(|(_, f)| f))
        .find(|f| {
            f.starts_with("kestrel::")
                && !f.starts_with("kestrel::ui::pictures")
                && !f.contains("read_on_ui_thread")
                && !f.contains("art_data")
                && !f.contains("art_at")
                && !f.contains("art_pixmap")
        })
        .map_or_else(
            || "unknown".into(),
            |f| f.split('<').next().unwrap_or(f).to_string(),
        )
}

/// A picture file about to be read and decoded: on the UI thread that is a stall (a disk read
/// and a decode while a frame waits, the covers', icons' and tray's stalls of 2026-11-22/23),
/// so it is logged, once per file, naming it. Pictures are prepared off the thread
/// (`warm_picture` and the like) before the views that show them are built.
pub fn read_on_ui_thread(what: &str) {
    use std::collections::HashSet;
    use std::sync::{LazyLock, Mutex};
    static TOLD: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(Default::default);
    if std::thread::current().name() != Some("main") {
        return;
    }
    if let Ok(mut told) = TOLD.lock()
        && told.insert(what.to_string())
    {
        log::warn!("picture read on the UI thread: {what} (for {})", asked_by());
    }
}

/// SVG source `data` rendered to `size` logical px (aspect kept, centred in a square).
pub fn svg_data(data: &[u8], size: f32) -> Option<Picture> {
    use resvg::{tiny_skia, usvg};
    let tree = usvg::Tree::from_data(data, &usvg::Options::default()).ok()?;
    let px = (size * PICTURE_SCALE).round().max(1.0) as u32;
    let mut pixmap = tiny_skia::Pixmap::new(px, px)?;
    let s = tree.size();
    let k = px as f32 / s.width().max(s.height());
    let (dx, dy) = (
        (px as f32 - s.width() * k) / 2.0,
        (px as f32 - s.height() * k) / 2.0,
    );
    resvg::render(
        &tree,
        tiny_skia::Transform::from_row(k, 0.0, 0.0, k, dx, dy),
        &mut pixmap.as_mut(),
    );
    // resvg's tiny-skia is the scene's (one version in the build): its pixels are already
    // premultiplied, as the scene takes them.
    Some(std::sync::Arc::new(pixmap))
}

/// Pictures kept by key up to a memory budget: past it, the least recently used go first
/// (down to three quarters of it, so it is not trimmed at every new picture). The caches used
/// to be emptied whole at a count (512, 256): every icon prepared off the UI thread went with
/// them, and the next draw read them from disk on the UI thread (the journal: Thunar's, mpv's,
/// Zed's and Brave's icons, 2026-11-23; the launcher's last rows came a few frames late).
pub struct Kept<K> {
    map: std::collections::HashMap<K, (Option<Picture>, u64)>,
    /// Use counter: each look-up and insert stamps its entry.
    tick: u64,
    bytes: usize,
    budget: usize,
}

impl<K: Eq + std::hash::Hash + Clone> Kept<K> {
    pub fn new(budget: usize) -> Self {
        Kept {
            map: std::collections::HashMap::new(),
            tick: 0,
            bytes: 0,
            budget,
        }
    }

    fn size(p: &Option<Picture>) -> usize {
        // A miss (`None`) is kept too, at the cost of its key.
        64 + p
            .as_ref()
            .map_or(0, |p| p.width() as usize * p.height() as usize * 4)
    }

    pub fn get(&mut self, k: &K) -> Option<Option<Picture>> {
        self.tick += 1;
        let tick = self.tick;
        self.map.get_mut(k).map(|(p, used)| {
            *used = tick;
            p.clone()
        })
    }

    /// Memory is short: only the most recently used quarter of the budget stays (what is on
    /// screen now), so nothing shown has to be read again while drawing.
    pub fn shrink(&mut self) {
        let keep = self.budget / 4;
        let mut by_age: Vec<(u64, K)> =
            self.map.iter().map(|(k, (_, t))| (*t, k.clone())).collect();
        by_age.sort_unstable_by_key(|(t, _)| std::cmp::Reverse(*t));
        let mut kept = 0;
        for (_, k) in by_age {
            let size = self.map.get(&k).map_or(0, |(p, _)| Self::size(p));
            if kept + size <= keep {
                kept += size;
            } else if let Some((p, _)) = self.map.remove(&k) {
                self.bytes -= Self::size(&p);
            }
        }
        self.map.shrink_to_fit();
    }

    /// Keeps only the entries `keep` says yes to.
    fn retain(&mut self, mut keep: impl FnMut(&K) -> bool) {
        let mut freed = 0;
        self.map.retain(|k, (p, _)| {
            let kept = keep(k);
            if !kept {
                freed += Self::size(p);
            }
            kept
        });
        self.bytes -= freed;
    }

    pub fn put(&mut self, k: K, p: Option<Picture>) {
        self.tick += 1;
        self.bytes += Self::size(&p);
        if let Some((old, _)) = self.map.insert(k, (p, self.tick)) {
            self.bytes -= Self::size(&old);
        }
        if self.bytes > self.budget {
            let mut by_age: Vec<(u64, K)> =
                self.map.iter().map(|(k, (_, t))| (*t, k.clone())).collect();
            by_age.sort_unstable_by_key(|(t, _)| *t);
            for (_, k) in by_age {
                if self.bytes <= self.budget / 4 * 3 {
                    break;
                }
                if let Some((p, _)) = self.map.remove(&k) {
                    self.bytes -= Self::size(&p);
                }
            }
        }
    }
}

/// Makes `path`'s picture at `size` ahead of time (off the UI thread), so drawing it later
/// is only a cache look-up.
pub fn warm_picture(path: &std::path::Path, size: f32) {
    let _ = sharp_file(path, size);
}

/// Icons and pictures from files (`sharp_file`): every app's icon at a few sizes fits many
/// times over.
static SHARP: std::sync::LazyLock<std::sync::Mutex<Kept<(std::path::PathBuf, u32)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Kept::new(24 << 20)));
/// Pixels sent by apps, prepared for a size (`pixels_at`).
static PIXELS_AT: std::sync::LazyLock<std::sync::Mutex<Kept<(u64, u32)>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Kept::new(8 << 20)));
/// Pixels sent by apps, by content (`pixels`).
static PIXELS: std::sync::LazyLock<std::sync::Mutex<Kept<u64>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Kept::new(16 << 20)));

/// Memory is short (`services::pressure`): every picture cache keeps only what was used last
/// (what is on screen), and the previews, made again off the UI thread when next asked, go.
pub fn shrink_caches() {
    if let Ok(mut c) = SHARP.lock() {
        c.shrink();
    }
    if let Ok(mut c) = PIXELS_AT.lock() {
        c.shrink();
    }
    if let Ok(mut c) = PIXELS.lock() {
        c.shrink();
    }
    if let Ok(mut c) = ROUNDED.lock() {
        c.shrink();
    }
    if let Ok(mut c) = FITTED.lock() {
        c.clear();
        c.shrink_to_fit();
    }
}

pub fn sharp_file(path: &std::path::Path, size: f32) -> Option<Picture> {
    static CACHE: &std::sync::LazyLock<std::sync::Mutex<Kept<(std::path::PathBuf, u32)>>> = &SHARP;
    forget_changed_icons();
    let key = (path.to_path_buf(), size as u32);
    if let Some(hit) = CACHE.lock().ok()?.get(&key) {
        return hit;
    }
    let decoded = std::time::SystemTime::now();
    let made = make_sharp(path, size);
    if let Ok(mut m) = CACHE.lock() {
        m.put(key, made.clone());
    }
    if let Ok(mut d) = DECODED.lock() {
        d.insert(path.to_path_buf(), decoded);
    }
    made
}

/// `path` decoded and drawn at `size` logical px, as `sharp_file` keeps it.
fn make_sharp(path: &std::path::Path, size: f32) -> Option<Picture> {
    if path.extension().is_some_and(|e| e == "svg" || e == "svgz") {
        // Drawn once at the size it shows, then only those pixels are kept: the renderer's own
        // SVG path held every parsed icon for good (a panel full of app icons left ~8 MB).
        svg_pixels(path, size)
    } else {
        decoded(path, size, size, Fit::Inside).and_then(|i| sharp_image(&i, size))
    }
}

/// When each file in `SHARP` was decoded, so a changed file's copies can be found.
static DECODED: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<std::path::PathBuf, std::time::SystemTime>>,
> = std::sync::LazyLock::new(Default::default);

/// The icon folders changed (`icons::changes`): files rewritten since they were decoded (an
/// app updated in place, its new icon at the same path) are decoded again at every size kept,
/// off the UI thread, and replace the old pictures in place. Before, the old pixels stayed
/// for the life of the shell (Skykeep 0.1.53's new tray icon, 2026-12-02); then they were
/// dropped, and the next draw read the new files on the UI thread (Skykeep's five icons in
/// the launcher, 2026-12-03's journal).
fn forget_changed_icons() {
    static SEEN: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let now = crate::services::icons::changes();
    if SEEN.swap(now, std::sync::atomic::Ordering::AcqRel) == now {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("kestrel-icons".into())
        .spawn(|| {
            let kept: Vec<(std::path::PathBuf, std::time::SystemTime)> = DECODED
                .lock()
                .map(|d| d.iter().map(|(p, t)| (p.clone(), *t)).collect())
                .unwrap_or_default();
            let changed: std::collections::HashSet<std::path::PathBuf> = kept
                .into_iter()
                .filter(|(p, t)| {
                    std::fs::metadata(p)
                        .and_then(|m| m.modified())
                        .map_or(true, |m| m > *t)
                })
                .map(|(p, _)| p)
                .collect();
            if changed.is_empty() {
                return;
            }
            let keys: Vec<(std::path::PathBuf, u32)> = SHARP
                .lock()
                .map(|c| {
                    c.map
                        .keys()
                        .filter(|(p, _)| changed.contains(p))
                        .cloned()
                        .collect()
                })
                .unwrap_or_default();
            for (path, size) in keys {
                let decoded = std::time::SystemTime::now();
                let made = make_sharp(&path, size as f32);
                if let Ok(mut c) = SHARP.lock() {
                    c.put((path.clone(), size), made);
                }
                if let Ok(mut d) = DECODED.lock() {
                    d.insert(path, decoded);
                }
            }
        });
}

/// `pixels`, prepared for drawing at `size` logical px (see `sharp_image`).
pub fn pixels_at(p: &crate::services::notifications::Pixels, size: f32) -> Option<Picture> {
    static CACHE: &std::sync::LazyLock<std::sync::Mutex<Kept<(u64, u32)>>> = &PIXELS_AT;
    let key = (p.id, size as u32);
    if let Some(h) = CACHE.lock().ok().and_then(|mut m| m.get(&key)) {
        return h;
    }
    // Pixels fewer than their size says make no picture at any size (the plain `pixels` it
    // tried next failed on the same count): said, and nothing drawn.
    let made = match ::image::RgbaImage::from_raw(p.width, p.height, p.data.as_ref().clone()) {
        Some(img) => sharp_image(&img, size),
        None => {
            log::error!(
                "an app's picture of {} × {} came with {} bytes, too few to draw",
                p.width,
                p.height,
                p.data.len()
            );
            None
        }
    };
    if let Ok(mut m) = CACHE.lock() {
        m.put(key, made.clone());
    }
    made
}

/// One picture per distinct image (by content id), so pixels re-read by a service are not
/// converted again.
pub fn pixels(p: &crate::services::notifications::Pixels) -> Option<Picture> {
    static CACHE: &std::sync::LazyLock<std::sync::Mutex<Kept<u64>>> = &PIXELS;
    let mut map = CACHE.lock().ok()?;
    if let Some(hit) = map.get(&p.id) {
        return hit;
    }
    let made = picture_rgba(p.width, p.height, p.data.as_ref().clone());
    map.put(p.id, made.clone());
    made
}

/// `img` cropped to fill `w` × `h` (logical px), made at the screen's pixel size, with its
/// corners rounded in the pixels themselves (anti-aliased): the CPU renderer does not round
/// images, so this is what keeps artwork and thumbnails from showing square, cut-off corners.
pub fn rounded_cover(img: &::image::RgbaImage, w: f32, h: f32, radius: f32) -> ::image::RgbaImage {
    let (tw, th) = (
        (w * PICTURE_SCALE).round().max(1.0) as u32,
        (h * PICTURE_SCALE).round().max(1.0) as u32,
    );
    let (sw, sh) = img.dimensions();
    // Crop to the target's shape, centred.
    let (cw, ch) = if u64::from(sw) * u64::from(th) > u64::from(sh) * u64::from(tw) {
        ((u64::from(sh) * u64::from(tw) / u64::from(th)) as u32, sh)
    } else {
        (sw, (u64::from(sw) * u64::from(th) / u64::from(tw)) as u32)
    };
    let crop = ::image::imageops::crop_imm(img, (sw - cw) / 2, (sh - ch) / 2, cw.max(1), ch.max(1))
        .to_image();
    let mut out = ::image::imageops::resize(&crop, tw, th, ::image::imageops::FilterType::Triangle);
    let r = (radius * PICTURE_SCALE)
        .min(tw as f32 / 2.0)
        .min(th as f32 / 2.0);
    if r > 0.5 {
        for y in 0..th {
            for x in 0..tw {
                // Distance outside the rounded rectangle, measured from the nearest corner centre.
                let cx = (x as f32 + 0.5).clamp(r, tw as f32 - r);
                let cy = (y as f32 + 0.5).clamp(r, th as f32 - r);
                let d = ((x as f32 + 0.5 - cx).powi(2) + (y as f32 + 0.5 - cy).powi(2)).sqrt();
                let cover = (r - d + 0.5).clamp(0.0, 1.0);
                if cover < 1.0 {
                    let px = out.get_pixel_mut(x, y);
                    px[3] = (f32::from(px[3]) * cover) as u8;
                }
            }
        }
    }
    out
}

/// An image file shown at `w` × `h` with rounded corners (see `rounded_cover`), decoded once
/// per file and size.
pub(super) type RoundedKey = (std::path::PathBuf, u32, u32, u32);

/// Kept up to 24 MB, the least used going first (`Kept`): emptied whole when full, it threw out
/// notifications' pictures made on their arrival, and opening the list read them again on the
/// UI thread (22-33 ms, 2026-11-26).
static ROUNDED: std::sync::LazyLock<std::sync::Mutex<Kept<RoundedKey>>> =
    std::sync::LazyLock::new(|| std::sync::Mutex::new(Kept::new(24 << 20)));

/// Forgets the pictures made from `path` (the file changed under the same name).
pub fn forget_picture(path: &std::path::Path) {
    if let Ok(mut c) = ROUNDED.lock() {
        c.retain(|(p, ..)| p != path);
    }
}

pub fn rounded_file(path: &std::path::Path, w: f32, h: f32, radius: f32) -> Option<Picture> {
    let key = (path.to_path_buf(), w as u32, h as u32, radius as u32);
    if let Some(hit) = ROUNDED.lock().ok()?.get(&key) {
        return hit.clone();
    }
    let made = decoded(path, w, h, Fit::Cover).and_then(|img| {
        let r = rounded_cover(&img, w, h, radius);
        picture_rgba(r.width(), r.height(), r.into_raw())
    });
    ROUNDED.lock().ok()?.put(key, made.clone());
    made
}

/// A picture file shown whole (never cropped) inside `max_w` × `max_h`, its corners rounded:
/// the handle and the size it takes. For previews where the whole picture matters (a
/// screenshot in the clipboard).
pub(super) type FittedKey = (std::path::PathBuf, u32, u32);

pub(super) type FittedHit = Option<(Picture, f32, f32)>;

pub(super) static FITTED: std::sync::LazyLock<
    std::sync::Mutex<std::collections::HashMap<FittedKey, FittedHit>>,
> = std::sync::LazyLock::new(Default::default);

/// `fitted_file`, only if it is already made (never decodes: safe to call from `view`).
/// `None` = not made yet; `Some(None)` = made, and the file could not be read.
pub fn fitted_file_ready(path: &std::path::Path, max_w: f32, max_h: f32) -> Option<FittedHit> {
    FITTED
        .lock()
        .ok()?
        .get(&(path.to_path_buf(), max_w as u32, max_h as u32))
        .cloned()
}

pub fn fitted_file(
    path: &std::path::Path,
    max_w: f32,
    max_h: f32,
    radius: f32,
) -> Option<(Picture, f32, f32)> {
    fitted_file_from(path, path, max_w, max_h, radius)
}

/// `fitted_file` of `path`, made from `source`: a smaller copy of the same picture (the
/// desktop's thumbnail of it, `services::thumbnails`), kept as `path`'s so drawing finds it
/// (`fitted_file_ready`) as it would the original's. A camera's 12-megapixel photo was decoded
/// for a 24 px row.
pub fn fitted_file_from(
    path: &std::path::Path,
    source: &std::path::Path,
    max_w: f32,
    max_h: f32,
    radius: f32,
) -> Option<(Picture, f32, f32)> {
    static CACHE: &std::sync::LazyLock<
        std::sync::Mutex<std::collections::HashMap<FittedKey, FittedHit>>,
    > = &FITTED;
    let key = (path.to_path_buf(), max_w as u32, max_h as u32);
    if let Some(hit) = CACHE.lock().ok()?.get(&key) {
        return hit.clone();
    }
    // Already being made by another job: that one fills the cache. Before, every list update
    // started a job for every picture not yet ready, so a scrolled folder of wallpapers
    // decoded the same files on dozens of threads at once (10 GB, every core, 2026-11-18).
    let _making = Making::start(&key)?;
    // One background decode at a time, whole shell: a picture's full size is in memory only
    // while it is shrunk, and only one is.
    let _turn = DECODE_TURN.lock();
    let made = decoded(source, max_w, max_h, Fit::Inside).and_then(|img| {
        let (iw, ih) = (img.width() as f32, img.height() as f32);
        let k = (max_w / iw).min(max_h / ih);
        // At least a few pixels each way, so a thin strip stays visible.
        let (w, h) = ((iw * k).round().max(4.0), (ih * k).round().max(4.0));
        let r = rounded_cover(&img, w, h, radius.min(w / 2.0).min(h / 2.0));
        Some((picture_rgba(r.width(), r.height(), r.into_raw())?, w, h))
    });
    let mut cache = CACHE.lock().ok()?;
    // Capped by size, not count: a clipboard preview is up to ~1 MB, a row thumbnail ~10 KB.
    // At most ~24 MB of pictures; then it starts over (pictures are cheap to make again).
    let bytes: f32 = cache
        .values()
        .filter_map(Option::as_ref)
        .map(|(_, w, h)| w * h * 4.0)
        .sum();
    if bytes > 24.0 * 1024.0 * 1024.0 {
        cache.clear();
    }
    cache.insert(key, made.clone());
    made
}

/// How a picture is to be shown: whole inside the box, or filling it (cropped).
#[derive(Clone, Copy)]
pub enum Fit {
    Inside,
    Cover,
}

/// Taken by background picture jobs for the length of one decode (see `fitted_file`).
static DECODE_TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// The pictures being made right now, so a second job for the same one does nothing.
static MAKING: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<FittedKey>>> =
    std::sync::LazyLock::new(Default::default);

/// One picture marked as being made, until dropped (even by a panic).
struct Making(FittedKey);

impl Making {
    fn start(key: &FittedKey) -> Option<Making> {
        MAKING
            .lock()
            .ok()?
            .insert(key.clone())
            .then(|| Making(key.clone()))
    }
}

impl Drop for Making {
    fn drop(&mut self) {
        if let Ok(mut m) = MAKING.lock() {
            m.remove(&self.0);
        }
    }
}

/// `path` decoded and, before anything else is done with it, shrunk to twice what a `w` × `h`
/// (logical px) box needs, so the full-size picture is never copied: an 8K wallpaper is
/// ~200 MB decoded, and converting it to RGBA or resizing it whole doubled that per picture.
/// The final, smooth resize (and the rounding) is done on the small copy. A photo is turned
/// the way its camera says it was held (its EXIF orientation), as every viewer shows it: a
/// phone's portrait shot lay on its side.
pub fn decode_shrunk(
    path: &std::path::Path,
    w: f32,
    h: f32,
    fit: Fit,
) -> Result<::image::RgbaImage, String> {
    read_on_ui_thread(&path.to_string_lossy());
    let reader = ::image::ImageReader::open(path).map_err(|e| format!("it can't be read: {e}"))?;
    shrunk(reader, &path.display().to_string(), w, h, fit)
}

/// `decode_shrunk` of a picture already in memory (`name` for the log): one never kept on disk
/// in the clear (a sealed clipboard entry).
pub fn decode_shrunk_bytes(
    bytes: &[u8],
    name: &str,
    w: f32,
    h: f32,
    fit: Fit,
) -> Result<::image::RgbaImage, String> {
    let reader = ::image::ImageReader::new(std::io::Cursor::new(bytes));
    shrunk(reader, name, w, h, fit)
}

fn shrunk<R: std::io::BufRead + std::io::Seek>(
    reader: ::image::ImageReader<R>,
    name: &str,
    w: f32,
    h: f32,
    fit: Fit,
) -> Result<::image::RgbaImage, String> {
    use ::image::ImageDecoder;
    use ::image::metadata::Orientation;
    let mut decoder = reader
        .with_guessed_format()
        .map_err(|e| format!("it can't be read: {e}"))?
        .into_decoder()
        .map_err(|e| format!("it is not a picture kestrel reads: {e}"))?;
    // A file whose orientation can't be read is said, and shown as it is stored (a file with
    // no orientation at all is upright, and reads as that, not as an error).
    let turn = decoder.orientation().unwrap_or_else(|e| {
        log::warn!("picture {name}: its orientation can't be read: {e}");
        Orientation::NoTransforms
    });
    let img = ::image::DynamicImage::from_decoder(decoder)
        .map_err(|e| format!("it doesn't decode: {e}"))?;
    if img.width() == 0 || img.height() == 0 {
        return Err("it has no pixels".into());
    }
    let (iw, ih) = (img.width() as f32, img.height() as f32);
    // Its size as shown: a quarter turn swaps its sides.
    let sideways = matches!(
        turn,
        Orientation::Rotate90
            | Orientation::Rotate270
            | Orientation::Rotate90FlipH
            | Orientation::Rotate270FlipH
    );
    let (sw, sh) = if sideways { (ih, iw) } else { (iw, ih) };
    let (bw, bh) = (2.0 * w * PICTURE_SCALE, 2.0 * h * PICTURE_SCALE);
    let k = match fit {
        Fit::Inside => (bw / sw).min(bh / sh),
        Fit::Cover => (bw / sw).max(bh / sh),
    };
    let mut img = if k < 1.0 {
        let (nw, nh) = (
            (iw * k).ceil().max(1.0) as u32,
            (ih * k).ceil().max(1.0) as u32,
        );
        img.thumbnail(nw, nh)
    } else {
        img
    };
    // Turned once small: the same result, a fraction of the pixels moved.
    img.apply_orientation(turn);
    Ok(img.into_rgba8())
}

/// `decode_shrunk` for the caches: a file that does not decode is said once (`undecodable`)
/// and is a miss.
fn decoded(path: &std::path::Path, w: f32, h: f32, fit: Fit) -> Option<::image::RgbaImage> {
    decode_shrunk(path, w, h, fit)
        .map_err(|why| undecodable(path, &why))
        .ok()
}
