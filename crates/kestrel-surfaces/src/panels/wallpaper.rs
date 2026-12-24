//! Wallpaper picker: large thumbnails of everything the wallpaper folder holds that kestrel can
//! set (pictures, clips, animated GIFs, shaders: `services::wallpapers::classify`, the one rule
//! for both views), the current one ringed in white with a check; a click sets the wallpaper
//! (and with it the colours) and saves the choice. The folder's name chooses another folder
//! (kestrel's file picker, folders only; saved as `wallpaper_dir`); a folder with nothing to
//! set says so. "Live" lists the live wallpapers already on the machine (Wallpaper Engine's
//! workshop, Lively's library, clips, GIFs and shaders in ~/Videos/Wallpapers and the folder),
//! each with its library's preview. In both views a clip is checked against this GPU first
//! (`kestrel_video::playable`): one kestrel cannot play is shown dimmed with the reason under
//! the grid, never offered. The picker opens on the view that holds the current wallpaper.
#![deny(clippy::disallowed_methods)]

use super::cx::Cx;
use crate::config;
use crate::theme::{Height, Ink, Role, Space, Surface, tok};
use crate::ui::{self, Icon, Kit, Shape, Well};
use kestrel_runtime::Task;
use std::path::{Path, PathBuf};

const COLS: usize = 4;
const THUMB_W: f32 = 188.0;
const THUMB_H: f32 = 106.0;
/// Around each picture (its hover and ring room), between tiles, and the panel's sides (the
/// sheet's own inset and the view's): the sizes below are made of exactly what the view lays
/// out (they were older numbers, and the grid ran past the panel's edge and its last row
/// under the bottom).
const CELL_PAD: Space = Space::Tight;
const GAP: Space = Space::Inset;
const SIDE: f32 = 2.0 * Space::Related.px();
const CELL_W: f32 = THUMB_W + 2.0 * CELL_PAD.px();
const CELL_H: f32 = THUMB_H + 2.0 * CELL_PAD.px();
/// The picker's width, derived from its content (O18): four tiles a row, the gaps between
/// them and its sides.
pub const WIDTH: f32 = COLS as f32 * CELL_W + (COLS - 1) as f32 * GAP.px() + 2.0 * SIDE;

#[derive(Default)]
pub struct State {
    /// The folder's tiles (each file, what it is, its thumbnail), kept between opens so the
    /// picker shows them at once.
    items: Option<Vec<LiveTile>>,
    /// The one tile marked: under the pointer, or where the arrow keys moved (one ring, never
    /// two).
    sel: Option<usize>,
    /// The folder as last read: each file with its modification time. A re-read that finds the
    /// same files changes nothing (it used to redecode and replace every picture on each open).
    stamps: Vec<(PathBuf, u64)>,
    /// Showing the live wallpapers instead of the folder (set on each open: the view that
    /// holds the current wallpaper, `services::wallpapers::opens_live`).
    live: bool,
    /// The live wallpapers found (none: not read yet), each with its thumbnail once made.
    lives: Option<Vec<LiveTile>>,
    /// Why the folder can't be shown (it can't be read, or the job reading it failed): said in
    /// the grid's place. Read as an empty list, an unplugged drive said "Nothing to set".
    why: Option<String>,
    /// Why the live wallpapers can't be shown, the same way.
    live_why: Option<String>,
    /// Tiles (by key) whose thumbnail could not be made, and why: said on the line under the
    /// grid when one is marked (its kind's icon shows in its place).
    no_thumb: std::collections::HashMap<String, String>,
}

/// A wallpaper in the grid (the folder's or a live one: the same file is the same tile in
/// both, with the same key, thumbnail and check).
#[derive(Clone, Debug)]
pub struct LiveTile {
    pub item: crate::services::wallpapers::Item,
    pub thumb: Option<crate::ui::Picture>,
}

impl LiveTile {
    /// What tells it apart for its thumbnail and its key in the grid.
    fn key(&self) -> String {
        let i = &self.item;
        format!("{:?}|{:?}|{}", i.file, i.preview, i.title)
    }

    fn playable(&self) -> bool {
        !matches!(self.item.play, crate::services::wallpapers::Play::No(_))
            && self.item.file.is_some()
    }

    /// Its icon where it has no picture (and on a dimmed one).
    fn icon(&self) -> Icon {
        use crate::services::wallpapers::Play;
        match self.item.play {
            Play::Shader => Icon::Code,
            Play::Video => Icon::Video,
            Play::Picture | Play::Gif => Icon::Image,
            Play::No(_) => Icon::Ban,
        }
    }

    fn is(&self, path: Option<&Path>) -> bool {
        self.item.file.is_some() && self.item.file.as_deref() == path
    }
}

impl State {
    /// Forgets the folder's pictures and what was read of it, together: dropping the pictures
    /// but keeping `stamps` made a re-read think every file was already made, and the picker
    /// showed "No pictures" for a full folder.
    fn forget(&mut self) {
        self.items = None;
        self.stamps.clear();
        self.sel = None;
        self.why = None;
    }
}

/// The grid's visible height: three whole rows.
const VIEW_H: f32 = 3.0 * CELL_H + 2.0 * GAP.px();

/// A live wallpaper's thumbnail made, by its key, or why it couldn't be.
pub type LiveThumb = (String, Result<crate::ui::Picture, String>);

#[derive(Clone, Debug)]
pub enum Message {
    /// The folder as it is now (files and times), to compare with what is shown; or why it
    /// can't be read.
    Listed(Result<Vec<(PathBuf, u64)>, String>),
    /// Tiles for the files that were new or changed (what each is, a clip checked for this
    /// GPU, its thumbnail made and rounded off the drawing thread, or why it couldn't be), with
    /// the folder's order.
    Loaded(Vec<(PathBuf, u64)>, Result<Vec<Made>, String>),
    /// The pointer came onto a tile.
    Hover(usize),
    /// A random one other than the current.
    Shuffle,
    Set(PathBuf),
    /// Choose another folder (the file picker).
    ChooseFolder,
    /// The folder chosen.
    Folder(PathBuf),
    /// Show the live wallpapers (true) or the folder's pictures.
    ShowLive(bool),
    /// The live wallpapers found, or why they couldn't be looked for.
    LiveFound(Result<Vec<crate::services::wallpapers::Item>, String>),
    /// Thumbnails made for live wallpapers (or why one couldn't be), by their key.
    LiveThumbs(Result<Vec<LiveThumb>, String>),
    /// Set live wallpaper number `i` (a playable one).
    SetLive(usize),
}

type Act = super::action::Action<Message>;

pub fn folder(config: &config::Config) -> PathBuf {
    if let Some(d) = &config.wallpaper_dir {
        return config::expand(d);
    }
    // Default: the folder of the current wallpaper, else ~/Pictures/Wallpapers.
    config
        .wallpaper
        .as_deref()
        .map(config::expand)
        .and_then(|p| p.parent().map(Path::to_path_buf))
        .unwrap_or_else(|| config::expand("~/Pictures/Wallpapers"))
}

/// `$XDG_CACHE_HOME/kestrel/thumbs` (`~/.cache` without it). With neither variable set there
/// is no cache folder, and that is said: it was a relative `kestrel/thumbs` under whatever
/// folder the shell was started in (QA 2026-12-05).
fn cache_dir() -> Result<PathBuf, String> {
    let set = |v: &str| std::env::var_os(v).filter(|v| !v.is_empty());
    set("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| set("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .map(|c| c.join("kestrel").join("thumbs"))
        .ok_or_else(|| "neither XDG_CACHE_HOME nor HOME is set: no folder for thumbnails".into())
}

/// The cache file for a thumbnail of `src`: named by a hash of its whole path and its
/// modification time (by its file name alone, two folders holding an `a.jpg` with the same
/// time, as `cp -a` leaves them, showed each other's thumbnail).
fn cache_file(prefix: &str, src: &Path) -> Result<PathBuf, String> {
    use std::hash::{Hash, Hasher};
    let stamp = std::fs::metadata(src)
        .and_then(|m| m.modified())
        .map_err(|e| format!("{} can’t be read: {e}", src.display()))?
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    Ok(cache_dir()?.join(format!("{prefix}{:016x}-{stamp}.jpg", h.finish())))
}

/// `src` decoded as the kit decodes pictures (shrunk first, turned upright by its EXIF
/// orientation: `ui::decode_shrunk`) and cut to the thumbnail's shape at twice its size. A
/// full `image::open` held an 8K picture whole (~200 MB) and laid phone portraits on their
/// side.
fn thumb_pixels(src: &Path) -> Result<::image::RgbImage, String> {
    let img = ui::decode_shrunk(src, THUMB_W, THUMB_H, ui::Fit::Cover)
        .map_err(|why| format!("{}: {why}", src.display()))?;
    Ok(::image::DynamicImage::ImageRgba8(img)
        .resize_to_fill(
            (THUMB_W * 2.0) as u32,
            (THUMB_H * 2.0) as u32,
            ::image::imageops::FilterType::Triangle,
        )
        .into_rgb8())
}

/// `img` saved as `out`: encoded, then written whole (a thumbnail being written is already a
/// file the cache's check would hand out to a second page asking, and a cut one stayed cut).
fn save_thumb(out: &Path, img: &::image::RgbImage) -> Result<(), String> {
    let mut jpg = std::io::Cursor::new(Vec::new());
    img.write_to(&mut jpg, ::image::ImageFormat::Jpeg)
        .map_err(|e| format!("its thumbnail can’t be encoded: {e}"))?;
    crate::services::files::write_atomic(out, jpg.get_ref())
        .map_err(|e| format!("{} can’t be written: {e}", out.display()))
}

/// A picture's thumbnail file, made once per path and modification time.
fn thumbnail(src: &Path) -> Result<PathBuf, String> {
    let out = cache_file("", src)?;
    if out.is_file() {
        return Ok(out);
    }
    save_thumb(&out, &thumb_pixels(src)?)?;
    Ok(out)
}

fn stamp(p: &Path) -> u64 {
    std::fs::metadata(p)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs())
}

/// The folder's files kestrel can set (`classify`: pictures and shaders by name, clips and
/// GIFs by their first 12 bytes) and their modification times, sorted (no image is read).
/// A folder that can't be read is said: an error read as an empty list made an unplugged
/// drive's folder say it had nothing to set (QA 2026-12-05).
async fn list(dir: PathBuf) -> Result<Vec<(PathBuf, u64)>, String> {
    super::blocking("Reading the wallpaper folder", move || {
        let rd = std::fs::read_dir(&dir).map_err(|e| unreadable(&dir, &e))?;
        let mut files: Vec<(PathBuf, u64)> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.is_file())
            .filter(|p| crate::services::wallpapers::classify(p).is_some())
            .map(|p| {
                let t = stamp(&p);
                (p, t)
            })
            .collect();
        files.sort();
        Ok(files)
    })
    .await?
}

/// Why the wallpaper folder `dir` can't be read, in words.
fn unreadable(dir: &Path, e: &std::io::Error) -> String {
    let p = ui::home_path(dir);
    match e.kind() {
        std::io::ErrorKind::NotFound => format!("No folder {p}"),
        std::io::ErrorKind::PermissionDenied => format!("No permission to read {p}"),
        _ => format!("{p} can’t be read: {e}"),
    }
}

/// A tile made for the grid, and why its thumbnail couldn't be made (if it couldn't).
pub type Made = (LiveTile, Option<String>);

/// A thumbnail's outcome as a tile keeps it: the picture (none for a shader), or none and why
/// (said in the journal too).
fn kept_thumb(
    file: &Path,
    r: Result<Option<crate::ui::Picture>, String>,
) -> (Option<crate::ui::Picture>, Option<String>) {
    match r {
        Ok(p) => (p, None),
        Err(why) => {
            log::error!("wallpaper thumbnail for {}: {why}", file.display());
            (None, Some(why))
        }
    }
}

/// Tiles for the folder's `files`: what each is, a clip checked for this GPU (`checked`), and
/// its thumbnail (a picture's own, a clip's first picture, none for a shader), decoded and
/// rounded off the drawing thread (done on it, the picker stuttered as it opened).
async fn folder_tiles(files: Vec<PathBuf>, node: PathBuf) -> Result<Vec<Made>, String> {
    use crate::services::wallpapers::{Item, Play, Source, classify};
    super::blocking("Making the wallpaper thumbnails", move || {
        files
            .into_iter()
            .filter_map(|f| {
                let mut play = classify(&f)?;
                if matches!(play, Play::Video | Play::Gif)
                    && let Err(why) = checked(&f, &node)
                {
                    play = Play::No(why);
                }
                let item = Item {
                    source: Source::Folder,
                    title: f
                        .file_stem()
                        .map(|s| s.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                    file: Some(f.clone()),
                    preview: None,
                    play,
                };
                let made = match item.play {
                    Play::Picture => thumbnail(&f).map(Some),
                    Play::Shader => Ok(None),
                    _ => live_thumbnail(&item),
                }
                .and_then(|t| t.map(|t| rounded(&t)).transpose());
                let (thumb, why) = kept_thumb(&f, made);
                Some((LiveTile { item, thumb }, why))
            })
            .collect()
    })
    .await
}

/// A thumbnail file decoded and rounded to a tile's picture.
fn rounded(file: &Path) -> Result<crate::ui::Picture, String> {
    let img = ::image::ImageReader::open(file)
        .and_then(|r| r.with_guessed_format())
        .map_err(|e| format!("{} can’t be read: {e}", file.display()))?
        .decode()
        .map_err(|e| format!("{} doesn’t decode: {e}", file.display()))?;
    let r = ui::rounded_cover(&img.into_rgba8(), THUMB_W, THUMB_H, picture_radius());
    ui::picture_rgba(r.width(), r.height(), r.into_raw())
        .ok_or_else(|| format!("{} has no pixels", file.display()))
}

/// The picker showing live wallpapers `tiles` (none: still being read), `sel` marked: for the
/// screen pictures (`screens`).
#[cfg(any(test, feature = "testing"))]
pub fn show_live_for_shots(st: &mut State, tiles: Option<Vec<LiveTile>>, sel: Option<usize>) {
    st.live = true;
    st.lives = tiles;
    st.sel = sel;
}

/// The picker showing the folder's `tiles`, `sel` marked: for the screen pictures.
#[cfg(any(test, feature = "testing"))]
pub fn show_folder_for_shots(st: &mut State, tiles: Option<Vec<LiveTile>>, sel: Option<usize>) {
    st.live = false;
    st.items = tiles;
    st.sel = sel;
}

/// The folders plain live wallpapers (video files, shaders) are listed from: ~/Videos/Wallpapers
/// and the wallpaper folder.
fn live_folders(config: &config::Config) -> Vec<PathBuf> {
    let mut v = vec![config::expand("~/Videos/Wallpapers")];
    let f = folder(config);
    if !v.contains(&f) {
        v.push(f);
    }
    v
}

/// The live wallpapers on the machine (`services::wallpapers::scan`), read off the UI thread,
/// each clip checked against what this GPU decodes and kestrel draws (`kestrel_video::
/// playable`: its container and first key picture, nothing decoded), so one that cannot play
/// is shown dimmed with the reason, never offered.
async fn scan_live(
    folders: Vec<PathBuf>,
    node: PathBuf,
) -> Result<Vec<crate::services::wallpapers::Item>, String> {
    super::blocking("Looking for live wallpapers", move || {
        // Without them the libraries were looked for under made-up places (an empty home is
        // the folder the shell started in): said instead.
        let home = std::env::var_os("HOME")
            .filter(|h| !h.is_empty())
            .map(PathBuf::from)
            .ok_or("HOME is not set, so the libraries can’t be looked for")?;
        // The drives' libraries are under `/run/media/<name>`: the name is the account's.
        let user = crate::services::account::current()
            .map(|(name, _)| name)
            .ok_or("this account has no name in the password database")?;
        let mut items = crate::services::wallpapers::scan(&home, &user, &folders);
        for item in &mut items {
            use crate::services::wallpapers::Play;
            if matches!(item.play, Play::Video | Play::Gif)
                && let Some(file) = &item.file
                && let Err(why) = checked(file, &node)
            {
                item.play = Play::No(why);
            }
        }
        Ok(items)
    })
    .await?
}

/// `kestrel_video::playable` for `file`, remembered by its path, size and time (a library of
/// large clips is read once a session, not at each open of the picker).
fn checked(file: &Path, node: &Path) -> Result<(), String> {
    type Seen = std::collections::HashMap<(PathBuf, u64, u64), Result<(), String>>;
    static SEEN: std::sync::OnceLock<std::sync::Mutex<Seen>> = std::sync::OnceLock::new();
    let meta = std::fs::metadata(file).map_err(|e| format!("it could not be read ({e})"))?;
    let key = (file.to_path_buf(), meta.len(), stamp(file));
    let seen = SEEN.get_or_init(Default::default);
    if let Some(r) = seen.lock().ok().and_then(|s| s.get(&key).cloned()) {
        return r;
    }
    let r = kestrel_video::playable(file, node).map(drop);
    if let Ok(mut s) = seen.lock() {
        s.insert(key, r.clone());
    }
    r
}

/// A live wallpaper's thumbnail file: its library's preview (a GIF's first frame), else the
/// video's own first picture (decoded on the GPU), cached by the file's path and time. None:
/// it has none to make (a shader, or a clip this machine can't play with no preview).
fn live_thumbnail(item: &crate::services::wallpapers::Item) -> Result<Option<PathBuf>, String> {
    use crate::services::wallpapers::Play;
    let Some(src) = item.preview.as_ref().or(item.file.as_ref()) else {
        return Ok(None);
    };
    let out = cache_file("live-", src)?;
    if out.is_file() {
        return Ok(Some(out));
    }
    let (w, h) = ((THUMB_W * 2.0) as u32, (THUMB_H * 2.0) as u32);
    let img = match (&item.preview, &item.file) {
        (Some(p), _) => thumb_pixels(p)?,
        (None, Some(file)) if item.play == Play::Video => {
            let node = crate::shell::live::render_node(&crate::config::load().live);
            let rgba = kestrel_scene::live::first_picture(file, &node, w, h)
                .map_err(|e| format!("its first picture can’t be decoded: {e}"))?;
            let img = ::image::RgbaImage::from_raw(w, h, rgba)
                .ok_or("its first picture came back smaller than asked")?;
            ::image::DynamicImage::ImageRgba8(img).into_rgb8()
        }
        // A GIF's first frame (the CPU's decoder: no GPU needed for one frame).
        (None, Some(file)) if item.play == Play::Gif => thumb_pixels(file)?,
        _ => return Ok(None),
    };
    save_thumb(&out, &img)?;
    Ok(Some(out))
}

/// Thumbnails for live wallpapers, by key, made and rounded off the drawing thread.
/// One that can't be made comes back with why (said in the journal too).
async fn live_thumbs(items: Vec<LiveTile>) -> Result<Vec<LiveThumb>, String> {
    super::blocking("Making the live wallpapers’ thumbnails", move || {
        items
            .into_iter()
            .filter_map(|t| {
                let made = live_thumbnail(&t.item).and_then(|f| f.map(|f| rounded(&f)).transpose());
                let what = t.item.title.clone();
                match made {
                    Ok(None) => None,
                    Ok(Some(p)) => Some((t.key(), Ok(p))),
                    Err(why) => {
                        log::error!("live wallpaper thumbnail for {what}: {why}");
                        Some((t.key(), Err(why)))
                    }
                }
            })
            .collect()
    })
    .await
}

/// Read the folder and make its thumbnails in the background when the shell starts, so the
/// first open shows them at once (it was empty for a second while 96 pictures decoded).
pub fn preload(config: &config::Config) -> Task<Message> {
    Task::perform(list(folder(config)), Message::Listed)
}

pub fn open(st: &mut State, cx: &Cx) -> Act {
    // The kept thumbnails show at once; the folder is read again behind them. The view is the
    // one that holds the current wallpaper (it was the last one used, which may not).
    let current = cx.config.wallpaper.as_deref().map(config::expand);
    st.live = crate::services::wallpapers::opens_live(current.as_deref(), &folder(cx.config));
    // The marked tile's row is kept in view by the grid itself (`El::reveal`).
    let tiles = if st.live { &st.lives } else { &st.items };
    st.sel = tiles
        .as_ref()
        .and_then(|v| v.iter().position(|t| t.is(current.as_deref())));
    if st.live {
        return Act::Run(Task::perform(
            scan_live(
                live_folders(cx.config),
                crate::shell::live::render_node(&cx.config.live),
            ),
            Message::LiveFound,
        ));
    }
    Act::Run(Task::perform(list(folder(cx.config)), Message::Listed))
}

/// Arrows move over the tiles, Enter sets the one they are on.
pub fn key(st: &mut State, k: super::Key, cx: &Cx) -> Act {
    use super::Key;
    let n = if st.live {
        st.lives.as_ref().map_or(0, Vec::len)
    } else {
        st.items.as_ref().map_or(0, Vec::len)
    };
    if n == 0 {
        return Act::None;
    }
    let current = cx.config.wallpaper.as_deref().map(config::expand);
    // Keys start from the current wallpaper when nothing is marked.
    let tiles = if st.live { &st.lives } else { &st.items };
    let at = st
        .sel
        .or_else(|| {
            tiles
                .as_ref()?
                .iter()
                .position(|t| t.is(current.as_deref()))
        })
        .unwrap_or(0) as i64;
    let to = match k {
        Key::Left => at - 1,
        Key::Right | Key::Tab => at + 1,
        Key::BackTab => at - 1,
        Key::Up => at - COLS as i64,
        Key::Down => at + COLS as i64,
        Key::Home => 0,
        Key::End => n as i64 - 1,
        Key::Enter | Key::Space if st.live => {
            return update(st, Message::SetLive(at as usize), cx);
        }
        Key::Enter | Key::Space => {
            let path = st
                .items
                .as_ref()
                .and_then(|v| v.get(at as usize))
                .and_then(|t| t.item.file.clone());
            return match path {
                Some(p) => update(st, Message::Set(p), cx),
                None => Act::None,
            };
        }
        _ => return Act::None,
    };
    st.sel = Some(to.clamp(0, n as i64 - 1) as usize);
    Act::None
}

pub fn update(st: &mut State, m: Message, cx: &Cx) -> Act {
    match m {
        Message::Listed(Err(why)) => {
            log::error!("wallpaper picker: {why}");
            st.forget();
            st.why = Some(why);
            Act::None
        }
        Message::Listed(Ok(now)) => {
            st.why = None;
            if st.items.is_some() && now == st.stamps {
                return Act::None;
            }
            // Only new or changed files are read; the rest keep their tiles.
            let need: Vec<PathBuf> = now
                .iter()
                .filter(|f| !st.stamps.contains(f))
                .map(|(p, _)| p.clone())
                .collect();
            let node = crate::shell::live::render_node(&cx.config.live);
            Act::Run(Task::perform(folder_tiles(need, node), move |made| {
                Message::Loaded(now.clone(), made)
            }))
        }
        Message::Loaded(_, Err(why)) => {
            st.forget();
            st.why = Some(why);
            Act::None
        }
        Message::Loaded(now, Ok(made)) => {
            let made: Vec<LiveTile> = made
                .into_iter()
                .map(|(t, why)| {
                    match why {
                        Some(why) => st.no_thumb.insert(t.key(), why),
                        None => st.no_thumb.remove(&t.key()),
                    };
                    t
                })
                .collect();
            let mut have: std::collections::HashMap<PathBuf, LiveTile> = st
                .items
                .take()
                .unwrap_or_default()
                .into_iter()
                .chain(made)
                .filter_map(|t| Some((t.item.file.clone()?, t)))
                .collect();
            st.items = Some(now.iter().filter_map(|(p, _)| have.remove(p)).collect());
            st.stamps = now;
            Act::None
        }
        Message::Hover(i) => {
            st.sel = Some(i);
            Act::None
        }
        Message::Shuffle => {
            let current = cx.config.wallpaper.as_deref().map(config::expand);
            let pick = st.items.as_ref().and_then(|v| {
                let others: Vec<&PathBuf> = v
                    .iter()
                    .filter(|t| t.playable())
                    .filter_map(|t| t.item.file.as_ref())
                    .filter(|p| Some(p.as_path()) != current.as_deref())
                    .collect();
                if others.is_empty() {
                    return None;
                }
                let n = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.subsec_nanos() as usize);
                Some(others[n % others.len()].clone())
            });
            match pick {
                Some(p) => update(st, Message::Set(p), cx),
                None => Act::None,
            }
        }
        Message::ChooseFolder => Act::AskFile {
            request: crate::services::filechooser::Request {
                id: crate::services::filechooser::OWN,
                title: "Wallpaper folder".into(),
                directory: true,
                folder: Some(folder(cx.config)),
                accept: "Choose".into(),
                ..Default::default()
            },
            reply: Message::Folder,
        },
        // Back to the pictures, now from there.
        Message::Folder(p) => {
            // Its pictures were of the old folder.
            st.forget();
            Act::WallpaperFolder(p)
        }
        Message::ShowLive(on) => {
            st.live = on;
            st.sel = None;
            if on {
                Act::Run(Task::perform(
                    scan_live(
                        live_folders(cx.config),
                        crate::shell::live::render_node(&cx.config.live),
                    ),
                    Message::LiveFound,
                ))
            } else {
                Act::Run(Task::perform(list(folder(cx.config)), Message::Listed))
            }
        }
        Message::LiveFound(Err(why)) => {
            log::error!("wallpaper picker: {why}");
            st.live_why = Some(why);
            st.lives = None;
            Act::None
        }
        Message::LiveFound(Ok(found)) => {
            st.live_why = None;
            // Thumbnails already made are kept; the others are made behind.
            let had: std::collections::HashMap<String, crate::ui::Picture> = st
                .lives
                .take()
                .unwrap_or_default()
                .into_iter()
                .filter_map(|t| Some((t.key(), t.thumb?)))
                .collect();
            let tiles: Vec<LiveTile> = found
                .into_iter()
                .map(|item| {
                    let mut t = LiveTile { item, thumb: None };
                    t.thumb = had.get(&t.key()).cloned();
                    t
                })
                .collect();
            let need: Vec<LiveTile> = tiles
                .iter()
                .filter(|t| t.thumb.is_none())
                .cloned()
                .collect();
            st.lives = Some(tiles);
            if need.is_empty() {
                Act::None
            } else {
                Act::Run(Task::perform(live_thumbs(need), Message::LiveThumbs))
            }
        }
        Message::LiveThumbs(Err(why)) => {
            st.live_why = Some(why);
            Act::None
        }
        Message::LiveThumbs(Ok(made)) => {
            for (key, pic) in made {
                match pic {
                    Ok(pic) => {
                        st.no_thumb.remove(&key);
                        if let Some(t) = st
                            .lives
                            .as_mut()
                            .and_then(|v| v.iter_mut().find(|t| t.key() == key))
                        {
                            t.thumb = Some(pic);
                        }
                    }
                    Err(why) => {
                        st.no_thumb.insert(key, why);
                    }
                }
            }
            Act::None
        }
        Message::SetLive(i) => {
            let file = st
                .lives
                .as_ref()
                .and_then(|v| v.get(i))
                .filter(|t| t.playable())
                .and_then(|t| t.item.file.clone());
            st.sel = Some(i);
            match file {
                Some(f) => Act::SetWallpaper(f),
                // Not playable: the line under the grid says why.
                None => Act::None,
            }
        }
        Message::Set(p) => {
            if let Some(v) = &st.items
                && let Some(i) = v.iter().position(|t| t.is(Some(&p)))
            {
                st.sel = Some(i);
                // Not playable: the line under the grid says why.
                if !v[i].playable() {
                    return Act::None;
                }
            }
            Act::SetWallpaper(p)
        }
    }
}

/// The wallpaper picker on kestrel's own core: the same header and grid; the grid scrolls,
/// the marked tile (keys or pointer) is kept in view (`El::reveal`), the pointer marks the tile
/// it is over (`El::on_pointed`). "Live" shows the live wallpapers in the same grid, with a line
/// under it naming the marked one and, when kestrel cannot play it, why.
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, send};
    use kestrel_ui::el;
    let st = &p.wallpaper;
    let s = cx.scheme;
    let msg = super::Message::Wallpaper;
    let name = folder(cx.config)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    // The heading's buttons in the hairline look: a glyph and its words, quiet with an
    // outline (a quiet button), never a tonal pill.
    let pill = |i: Icon, words: String, m: Message| {
        k::kind(
            ui::row(Space::Tight)
                .tall(Height::Small)
                .inset(Space::Related, Space::None)
                .center_cross()
                .shaped(Shape::Sized(Height::Small))
                .border(tok::HAIR, k::rgba(s.ink.scale_alpha(tok::OUTLINE)))
                .child(ui::icon(s, i, Role::Caption, Ink::Secondary))
                .child(ui::text_cut(s, words, Role::Body, Ink::Primary)),
            s,
            Kind::Ghost,
        )
        .on_press(send(msg(m)))
    };
    // Pictures or Live: one choice of two, the kit's segments (two buttons each naming the
    // other mode read as two actions: AUDIT-SURFACES §3 #14); the folder and Shuffle after it
    // while pictures show.
    let modes = ui::segments(
        s,
        Height::Small,
        vec![
            (
                ui::Seg::Words("Pictures".into()),
                !st.live,
                msg(Message::ShowLive(false)),
            ),
            (
                ui::Seg::Words("Live".into()),
                st.live,
                msg(Message::ShowLive(true)),
            ),
        ],
    )
    .key("modes");
    let mut trailing = vec![modes];
    if !st.live {
        trailing.push(pill(Icon::Folder, name, Message::ChooseFolder));
        // Shuffle only with something to shuffle to.
        if st
            .items
            .as_ref()
            .is_some_and(|v| v.iter().filter(|t| t.playable()).count() > 1)
        {
            trailing.push(pill(Icon::Shuffle, "Shuffle".into(), Message::Shuffle));
        }
    }
    // Inset as the pictures are inside their tiles, so the title and the buttons line up with
    // the grid's edges. A surface's head is its title (as the Desk's pages' and Settings'),
    // not a section's label.
    let title = "Wallpaper";
    let header = ui::row(Space::Tight)
        .w_full()
        .tall(Height::Control)
        .inset(CELL_PAD, Space::None)
        .center_cross()
        .child(
            el().grow()
                .child(ui::text_cut(s, title, Role::Title, Ink::Primary)),
        )
        .children(trailing);
    let current = cx.config.wallpaper.as_deref().map(config::expand);
    let body = if st.live {
        live_body(p, cx, current.as_deref())
    } else {
        pictures_body(p, cx, current.as_deref())
    };
    let mut c = ui::stack(Space::Related)
        .w_full()
        .inset(Space::Related, Space::None)
        .child(header.key("header"))
        .child(k::rule(s))
        .child(body.key("body"));
    // Live: the marked (or current) one's title, library and kind, always; the folder: only
    // why a marked one cannot be set, or has no thumbnail.
    let line = if st.live {
        live_line(p, cx, st.lives.as_deref(), current.as_deref())
    } else {
        st.sel
            .and_then(|i| st.items.as_ref()?.get(i))
            .filter(|t| !t.playable() || st.no_thumb.contains_key(&t.key()))
            .and_then(|_| live_line(p, cx, st.items.as_deref(), current.as_deref()))
    };
    if let Some(line) = line {
        c = c.child(
            el().w_full()
                .inset(CELL_PAD, Space::None)
                .child(line)
                .key("about"),
        );
    }
    k::sheet(c)
}

/// A tile's corner: concentric on the panel's inset; its picture's, concentric in the tile
/// (the thumbnails are made rounded to it: `rounded`).
fn tile_radius() -> f32 {
    Shape::On(Surface::Panel).radius()
}

fn picture_radius() -> f32 {
    tile_radius() - CELL_PAD.px()
}

/// A tile: its picture (or an icon on a faint fill), the current one's check, the keyboard's
/// place (its fill and edge) on the marked one, the current one's outline, dimmed when it
/// cannot be chosen.
#[allow(clippy::too_many_arguments)]
#[expect(
    clippy::disallowed_methods,
    reason = "a tile is a thumbnail's size; its corners concentric in its cell"
)]
fn tile(
    s: crate::theme::Scheme,
    key: String,
    picture: Option<&crate::ui::Picture>,
    icon: Icon,
    on: bool,
    marked: bool,
    usable: bool,
    hover: Message,
    press: Message,
) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::el;
    let msg = super::Message::Wallpaper;
    let dim = if usable { 1.0 } else { tok::DISABLED };
    let face = match picture {
        Some(p) => el().size(THUMB_W, THUMB_H).child(
            // Rounded as it is drawn, whatever made it (a live wallpaper's preview, not only
            // the thumbnails `rounded` makes): square ones sat beside rounded placeholders
            // (shot sweep 2026-12-17).
            kestrel_ui::image(p.clone())
                .size(THUMB_W, THUMB_H)
                .radius(picture_radius())
                .opacity(dim),
        ),
        None => el()
            .size(THUMB_W, THUMB_H)
            .center()
            .radius(picture_radius())
            .fill(rgba(s.ink.scale_alpha(tok::FILL)))
            .child(k::icon(
                icon,
                Role::Title.icon(),
                Ink::Tertiary.color(s).scale_alpha(dim),
            )),
    };
    let mut t = el().size(THUMB_W, THUMB_H).child(face);
    // The current one: a check in its corner, on an ink disc (chosen, never the accent).
    if on {
        let px = Well::Small.px();
        t = t.child(
            ui::row(Space::None)
                .layer()
                .inset(Space::Related, Space::Related)
                .end()
                .child(
                    el().size(px, px)
                        .center()
                        .shaped(Shape::Pill)
                        .fill(rgba(s.ink))
                        .child(k::icon(Icon::Check, Role::Caption.icon(), s.base)),
                ),
        );
    }
    // The keyboard's place (the tile under the pointer or the keys): the kit's fill and edge
    // over the picture; the current one (with its check): the outline.
    if marked {
        let st = Kind::Ghost.states(s);
        let mut ring = el().layer().radius(picture_radius()).fill(rgba(st.key));
        if let Some(edge) = st.edge {
            ring = ring.border(tok::HAIR, rgba(edge));
        }
        t = t.child(ring);
    } else if on {
        t = t.child(
            el().layer()
                .radius(picture_radius())
                .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE))),
        );
    }
    let mut cell = k::kind(
        el().key(key)
            .inset(CELL_PAD, CELL_PAD)
            .radius(tile_radius())
            .child(t),
        s,
        Kind::Bare,
    )
    .on_pointed(send(msg(hover)))
    .on_press(send(msg(press)));
    if marked {
        cell = cell.reveal();
    }
    cell
}

/// The grid of `tiles` (each made from its index), scrolling, three rows high.
#[expect(
    clippy::disallowed_methods,
    reason = "the grid shows three rows of tiles, then scrolls"
)]
fn grid(n: usize, mut tile: impl FnMut(usize) -> crate::ui::core::View) -> crate::ui::core::View {
    use kestrel_ui::el;
    let rows: Vec<_> = (0..n)
        .collect::<Vec<_>>()
        .chunks(COLS)
        .map(|chunk| ui::row(GAP).children(chunk.iter().map(|&i| tile(i))))
        .collect();
    el().w_full()
        .h(VIEW_H)
        .scroll(VIEW_H)
        .child(ui::stack(GAP).key("grid").w_full().children(rows))
}

/// The faint image icon while a list is read for the first time, at the grid's height (so
/// nothing moves when it comes).
#[expect(
    clippy::disallowed_methods,
    reason = "the first read keeps the grid's height, so nothing moves"
)]
fn waiting(s: crate::theme::Scheme, glyph: Icon) -> crate::ui::core::View {
    ui::stack(Space::None)
        .w_full()
        .h(VIEW_H)
        .inset(Space::None, Space::Section)
        .center_cross()
        .child(ui::icon(s, glyph, Role::Title, Ink::Tertiary))
}

/// The empty grid's place, saying why in one line.
#[expect(
    clippy::disallowed_methods,
    reason = "an empty grid keeps the grid's height, so nothing moves"
)]
fn empty(s: crate::theme::Scheme, line: String) -> crate::ui::core::View {
    ui::stack(Space::None)
        .w_full()
        .h(VIEW_H)
        .inset(Space::None, Space::Section)
        .center_cross()
        .child(ui::text(s, line, Role::Body, Ink::Secondary))
}

fn pictures_body(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
    current: Option<&Path>,
) -> crate::ui::core::View {
    let st = &p.wallpaper;
    let s = cx.scheme;
    // A folder that can't be read says why (none at all, no permission, a read error), from
    // the read itself: the view looks at no disk.
    if let Some(why) = &st.why {
        return empty(s, why.clone());
    }
    match &st.items {
        None => waiting(s, Icon::Image),
        Some(v) if v.is_empty() => empty(s, empty_folder_line(&folder(cx.config))),
        Some(v) => grid(v.len(), |i| {
            let t = &v[i];
            tile(
                s,
                t.key(),
                t.thumb.as_ref(),
                t.icon(),
                t.is(current),
                st.sel == Some(i),
                t.playable(),
                Message::Hover(i),
                match &t.item.file {
                    Some(f) => Message::Set(f.clone()),
                    None => Message::Hover(i),
                },
            )
        }),
    }
}

/// What an empty folder view says: nothing kestrel can set in it.
fn empty_folder_line(f: &Path) -> String {
    format!("Nothing to set in {}", ui::home_path(f))
}

fn live_body(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
    current: Option<&Path>,
) -> crate::ui::core::View {
    let st = &p.wallpaper;
    let s = cx.scheme;
    if let Some(why) = &st.live_why {
        return empty(s, why.clone());
    }
    match &st.lives {
        // Its own mode's glyph while read (the pictures' stood for it).
        None => waiting(s, Icon::Play),
        // Where it looked, as the pictures' empty folder says (no instructions, no hint text).
        Some(v) if v.is_empty() => empty(
            s,
            format!(
                "Nothing to play in {}",
                live_folders(cx.config)
                    .iter()
                    .map(|f| ui::home_path(f))
                    .collect::<Vec<_>>()
                    .join(" or ")
            ),
        ),
        Some(v) => grid(v.len(), |i| {
            let t = &v[i];
            tile(
                s,
                t.key(),
                t.thumb.as_ref(),
                t.icon(),
                t.is(current),
                st.sel == Some(i),
                t.playable(),
                Message::Hover(i),
                Message::SetLive(i),
            )
        }),
    }
}

/// The line under the grid: the marked (or current) wallpaper of `tiles`, its title and
/// library, and why kestrel cannot play it when it cannot.
fn live_line(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
    tiles: Option<&[LiveTile]>,
    current: Option<&Path>,
) -> Option<crate::ui::core::View> {
    use crate::services::wallpapers::Play;
    let st = &p.wallpaper;
    let s = cx.scheme;
    let v = tiles?;
    let t = st
        .sel
        .and_then(|i| v.get(i))
        .or_else(|| v.iter().find(|t| t.is(current)))?;
    let what = match &t.item.play {
        Play::Video => "video".to_string(),
        Play::Shader => "shader".to_string(),
        Play::Picture => "picture".to_string(),
        Play::Gif => "animated GIF".to_string(),
        Play::No(why) => format!("cannot play here: {why}"),
    };
    let what = match st.no_thumb.get(&t.key()) {
        Some(why) => format!("{what} · no thumbnail: {why}"),
        None => what,
    };
    Some(
        ui::row(Space::Related)
            .w_full()
            .center_cross()
            .child(ui::text(s, t.item.title.clone(), Role::Body, Ink::Primary))
            .child(kestrel_ui::el().grow().child(ui::text_cut(
                s,
                format!("{} · {what}", t.item.source.name()),
                Role::Caption,
                Ink::Secondary,
            ))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_folder_says_nothing_can_be_set_in_it() {
        let home = std::env::var("HOME").unwrap_or_default();
        let f = Path::new(&home).join("Videos/Wallpapers");
        assert_eq!(
            empty_folder_line(&f),
            "Nothing to set in ~/Videos/Wallpapers"
        );
    }

    /// A folder that can't be read says why, never that it has nothing to set.
    #[tokio::test]
    async fn an_unreadable_folder_says_why() {
        let home = std::env::var("HOME").unwrap_or_default();
        let f = Path::new(&home).join("no-such-kestrel-folder");
        assert_eq!(
            list(f).await,
            Err("No folder ~/no-such-kestrel-folder".into())
        );
    }

    /// The folder lists every file kestrel can set (clips, GIFs, shaders, pictures), each what
    /// the one rule says, sorted; a clip this machine cannot play is dimmed with the reason.
    #[tokio::test]
    async fn a_folder_of_clips_lists_its_clips() {
        use crate::services::wallpapers::Play;
        let d = std::env::temp_dir().join(format!("kestrel-picker-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("../kestrel-video/tests/data");
        for (from, to) in [("h264-444.mp4", "c-444.mp4"), ("anim.gif", "b-anim.gif")] {
            std::fs::copy(data.join(from), d.join(to)).unwrap();
        }
        std::fs::write(
            d.join("a-plasma.frag"),
            b"void mainImage(out vec4 c, in vec2 p){}",
        )
        .unwrap();
        std::fs::write(d.join("notes.txt"), b"no").unwrap();
        let files = list(d.clone()).await.unwrap();
        let names: Vec<String> = files
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a-plasma.frag", "b-anim.gif", "c-444.mp4"]);
        let tiles = folder_tiles(
            files.into_iter().map(|(p, _)| p).collect(),
            kestrel_video::caps::default_node(),
        )
        .await
        .unwrap();
        let tiles: Vec<LiveTile> = tiles.into_iter().map(|(t, _)| t).collect();
        assert_eq!(tiles[0].item.play, Play::Shader);
        assert_eq!(tiles[1].item.play, Play::Gif);
        assert!(tiles[1].playable());
        assert!(
            matches!(&tiles[2].item.play, Play::No(why) if why.contains("4:4:4")),
            "{:?}",
            tiles[2].item.play
        );
        assert!(!tiles[2].playable());
        let _ = std::fs::remove_dir_all(&d);
    }
}
