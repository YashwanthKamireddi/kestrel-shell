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

use super::cx::Cx;
use crate::config;
use crate::theme::text;
use crate::theme::tok;
use crate::ui::{self, Icon};
use kestrel_runtime::Task;
use std::path::{Path, PathBuf};

const COLS: usize = 4;
const THUMB_W: f32 = 188.0;
const THUMB_H: f32 = 106.0;
/// Around each picture (its hover and ring room), between tiles, and the panel's sides: the
/// sizes below are made of exactly what the view lays out (they were older numbers, and the
/// grid ran past the panel's edge and its last row under the bottom).
const CELL_PAD: f32 = tok::XS;
const GAP: f32 = tok::L;
const SIDE: f32 = tok::XL;
const CELL_W: f32 = THUMB_W + 2.0 * CELL_PAD;
const CELL_H: f32 = THUMB_H + 2.0 * CELL_PAD;
pub const WIDTH: f32 = COLS as f32 * CELL_W + (COLS - 1) as f32 * GAP + 2.0 * SIDE;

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
    }
}

/// The grid's visible height: three whole rows.
const VIEW_H: f32 = 3.0 * CELL_H + 2.0 * GAP;

#[derive(Clone, Debug)]
pub enum Message {
    /// The folder as it is now (files and times), to compare with what is shown.
    Listed(Vec<(PathBuf, u64)>),
    /// Tiles for the files that were new or changed (what each is, a clip checked for this
    /// GPU, its thumbnail made and rounded off the drawing thread), with the folder's order.
    Loaded(Vec<(PathBuf, u64)>, Vec<LiveTile>),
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
    /// The live wallpapers found.
    LiveFound(Vec<crate::services::wallpapers::Item>),
    /// Thumbnails made for live wallpapers, by their key.
    LiveThumbs(Vec<(String, crate::ui::Picture)>),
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

fn cache_dir() -> PathBuf {
    std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .unwrap_or_default()
        .join("kestrel")
        .join("thumbs")
}

/// Thumbnails are cached by file name and modification time.
fn thumbnail(src: &Path) -> Option<PathBuf> {
    let meta = std::fs::metadata(src).ok()?;
    let stamp = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let name = format!(
        "{}-{stamp}.jpg",
        src.file_name()?.to_string_lossy().replace(['/', ' '], "_")
    );
    let out = cache_dir().join(name);
    if out.is_file() {
        return Some(out);
    }
    let img = ::image::open(src)
        .ok()?
        .resize_to_fill(
            (THUMB_W * 2.0) as u32,
            (THUMB_H * 2.0) as u32,
            ::image::imageops::FilterType::Triangle,
        )
        .into_rgb8();
    // Encoded, then written whole: a thumbnail being written is already a file the check
    // above would hand out (two pages asking at once), and a cut one stayed cut.
    let mut jpg = std::io::Cursor::new(Vec::new());
    img.write_to(&mut jpg, ::image::ImageFormat::Jpeg).ok()?;
    crate::services::files::write_atomic(&out, jpg.get_ref()).ok()?;
    Some(out)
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
async fn list(dir: PathBuf) -> Vec<(PathBuf, u64)> {
    tokio::task::spawn_blocking(move || {
        let mut files: Vec<(PathBuf, u64)> = std::fs::read_dir(&dir)
            .map(|rd| {
                rd.flatten()
                    .map(|e| e.path())
                    .filter(|p| p.is_file())
                    .filter(|p| crate::services::wallpapers::classify(p).is_some())
                    .map(|p| {
                        let t = stamp(&p);
                        (p, t)
                    })
                    .collect()
            })
            .unwrap_or_default();
        files.sort();
        files
    })
    .await
    .unwrap_or_default()
}

/// Tiles for the folder's `files`: what each is, a clip checked for this GPU (`checked`), and
/// its thumbnail (a picture's own, a clip's first picture, none for a shader), decoded and
/// rounded off the drawing thread (done on it, the picker stuttered as it opened).
async fn folder_tiles(files: Vec<PathBuf>, node: PathBuf) -> Vec<LiveTile> {
    use crate::services::wallpapers::{Item, Play, Source, classify};
    tokio::task::spawn_blocking(move || {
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
                let thumb = match item.play {
                    Play::Picture => thumbnail(&f),
                    Play::Shader => None,
                    _ => live_thumbnail(&item),
                }
                .and_then(|t| rounded(&t));
                Some(LiveTile { item, thumb })
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// A thumbnail file decoded and rounded to a tile's picture.
fn rounded(file: &Path) -> Option<crate::ui::Picture> {
    let img = ::image::ImageReader::open(file)
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    let r = ui::rounded_cover(&img.into_rgba8(), THUMB_W, THUMB_H, tok::R_ROW() - 3.0);
    ui::picture_rgba(r.width(), r.height(), r.into_raw())
}

/// The picker showing live wallpapers `tiles` (none: still being read), `sel` marked: for the
/// screen pictures (`screens`).
#[cfg(test)]
pub fn show_live_for_shots(st: &mut State, tiles: Option<Vec<LiveTile>>, sel: Option<usize>) {
    st.live = true;
    st.lives = tiles;
    st.sel = sel;
}

/// The picker showing the folder's `tiles`, `sel` marked: for the screen pictures.
#[cfg(test)]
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
async fn scan_live(folders: Vec<PathBuf>, node: PathBuf) -> Vec<crate::services::wallpapers::Item> {
    tokio::task::spawn_blocking(move || {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        let user = std::env::var("USER").unwrap_or_default();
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
        items
    })
    .await
    .unwrap_or_default()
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
/// video's own first picture (decoded on the GPU), cached by the file's path and time.
fn live_thumbnail(item: &crate::services::wallpapers::Item) -> Option<PathBuf> {
    use std::hash::{Hash, Hasher};
    let src = item.preview.as_ref().or(item.file.as_ref())?;
    let mut h = std::collections::hash_map::DefaultHasher::new();
    src.hash(&mut h);
    let out = cache_dir().join(format!("live-{:016x}-{}.jpg", h.finish(), stamp(src)));
    if out.is_file() {
        return Some(out);
    }
    let (w, h) = ((THUMB_W * 2.0) as u32, (THUMB_H * 2.0) as u32);
    let img = match &item.preview {
        Some(p) => ::image::open(p)
            .ok()?
            .resize_to_fill(w, h, ::image::imageops::FilterType::Triangle)
            .into_rgb8(),
        None if item.play == crate::services::wallpapers::Play::Video => {
            let rgba = kestrel_scene::live::first_picture(item.file.as_ref()?, w, h)
                .inspect_err(|e| log::info!("live thumbnail {}: {e}", src.display()))
                .ok()?;
            ::image::DynamicImage::ImageRgba8(::image::RgbaImage::from_raw(w, h, rgba)?).into_rgb8()
        }
        // A GIF's first frame (the CPU's decoder: no GPU needed for one frame).
        None if item.play == crate::services::wallpapers::Play::Gif => {
            ::image::open(item.file.as_ref()?)
                .ok()?
                .resize_to_fill(w, h, ::image::imageops::FilterType::Triangle)
                .into_rgb8()
        }
        None => return None,
    };
    let mut jpg = std::io::Cursor::new(Vec::new());
    img.write_to(&mut jpg, ::image::ImageFormat::Jpeg).ok()?;
    crate::services::files::write_atomic(&out, jpg.get_ref()).ok()?;
    Some(out)
}

/// Thumbnails for live wallpapers, by key, made and rounded off the drawing thread.
async fn live_thumbs(items: Vec<LiveTile>) -> Vec<(String, crate::ui::Picture)> {
    tokio::task::spawn_blocking(move || {
        items
            .into_iter()
            .filter_map(|t| {
                let file = live_thumbnail(&t.item)?;
                Some((t.key(), rounded(&file)?))
            })
            .collect()
    })
    .await
    .unwrap_or_default()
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
                crate::app::live::render_node(&cx.config.live),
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
        Message::Listed(now) => {
            if st.items.is_some() && now == st.stamps {
                return Act::None;
            }
            // Only new or changed files are read; the rest keep their tiles.
            let need: Vec<PathBuf> = now
                .iter()
                .filter(|f| !st.stamps.contains(f))
                .map(|(p, _)| p.clone())
                .collect();
            let node = crate::app::live::render_node(&cx.config.live);
            Act::Run(Task::perform(folder_tiles(need, node), move |made| {
                Message::Loaded(now.clone(), made)
            }))
        }
        Message::Loaded(now, made) => {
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
                        crate::app::live::render_node(&cx.config.live),
                    ),
                    Message::LiveFound,
                ))
            } else {
                Act::Run(Task::perform(list(folder(cx.config)), Message::Listed))
            }
        }
        Message::LiveFound(found) => {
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
        Message::LiveThumbs(made) => {
            if let Some(v) = st.lives.as_mut() {
                for (key, pic) in made {
                    if let Some(t) = v.iter_mut().find(|t| t.key() == key) {
                        t.thumb = Some(pic);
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
/// it is over (`El::on_hover`). "Live" shows the live wallpapers in the same grid, with a line
/// under it naming the marked one and, when kestrel cannot play it, why.
pub fn core_view(app: &crate::app::App) -> crate::ui::core::View {
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, section, send};
    use kestrel_ui::{col, el, row};
    let st = &app.panels.wallpaper;
    let s = app.scheme;
    let msg = |m: Message| App::Panel(super::Message::Wallpaper(m));
    let name = folder(&app.config)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let pill = |i: Icon, words: String, m: Message| {
        k::pill(
            s,
            row()
                .gap(tok::S)
                .center_cross()
                .child(k::icon(i, tok::ICON_S, s.ink_dim))
                .child(k::label(words, text::SMALL, s.ink)),
            Kind::Tonal,
        )
        .on_press(send(msg(m)))
    };
    let trailing = if st.live {
        vec![pill(
            Icon::Image,
            "Pictures".into(),
            Message::ShowLive(false),
        )]
    } else {
        let mut t = vec![
            pill(Icon::Folder, name, Message::ChooseFolder),
            pill(Icon::Play, "Live".into(), Message::ShowLive(true)),
        ];
        // Shuffle only with something to shuffle to.
        if st
            .items
            .as_ref()
            .is_some_and(|v| v.iter().filter(|t| t.playable()).count() > 1)
        {
            t.push(pill(Icon::Shuffle, "Shuffle".into(), Message::Shuffle));
        }
        t
    };
    // Inset as the pictures are inside their tiles, so the title and the buttons line up with
    // the grid's edges.
    let title = if st.live {
        "Live wallpapers"
    } else {
        "Wallpaper"
    };
    let header = k::panel_header(s, title, CELL_PAD, trailing);
    let current = app.config.wallpaper.as_deref().map(config::expand);
    let body = if st.live {
        live_body(app, current.as_deref())
    } else {
        pictures_body(app, current.as_deref())
    };
    let mut c = col()
        .w_full()
        .padding(SIDE, tok::L)
        .gap(tok::L)
        .child(section(header, "header"))
        .child(section(body, "body"));
    // Live: the marked (or current) one's title, library and kind, always; the folder: only
    // why a marked one cannot be set.
    let line = if st.live {
        live_line(app, st.lives.as_deref(), current.as_deref())
    } else {
        st.sel
            .and_then(|i| st.items.as_ref()?.get(i))
            .filter(|t| !t.playable())
            .and_then(|_| live_line(app, st.items.as_deref(), current.as_deref()))
    };
    if let Some(line) = line {
        c = c.child(section(
            el().w_full().padding(CELL_PAD, tok::NONE).child(line),
            "about",
        ));
    }
    c
}

/// A tile: its picture (or an icon on a faint fill), the current one's check, one ring for the
/// marked or current one, dimmed when it cannot be chosen.
#[allow(clippy::too_many_arguments)]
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
    use crate::app::Message as App;
    use crate::ui::control::Kind;
    use crate::ui::core::{self as k, rgba, send};
    use kestrel_ui::{el, row};
    let msg = |m: Message| App::Panel(super::Message::Wallpaper(m));
    let dim = if usable { 1.0 } else { tok::DISABLED };
    let face = match picture {
        Some(p) => el().size(THUMB_W, THUMB_H).child(
            kestrel_ui::image(p.clone())
                .size(THUMB_W, THUMB_H)
                .opacity(s.opacity * dim),
        ),
        None => el()
            .size(THUMB_W, THUMB_H)
            .center()
            .radius(tok::R_ROW() - 3.0)
            .fill(rgba(s.ink.scale_alpha(tok::FILL)))
            .child(k::icon(icon, tok::ICON_XL, s.ink_faint.scale_alpha(dim))),
    };
    let mut t = el().size(THUMB_W, THUMB_H).child(face);
    // The current one: a check in its corner.
    if on {
        t = t.child(
            row().layer().padding(tok::S, tok::S).end().child(
                el().size(20.0, 20.0)
                    .center()
                    .radius(tok::FULL)
                    .fill(rgba(s.ink))
                    .child(k::icon(Icon::Check, tok::ICON_S, s.base)),
            ),
        );
    }
    // One ring: the tile under the pointer or the keys (the current one has its check).
    if marked || on {
        let ring = if marked { 0.9 } else { 0.5 };
        t = t.child(
            el().layer()
                .radius(tok::R_ROW() - 3.0)
                .border(2.0, rgba(s.ink.scale_alpha(ring * s.opacity))),
        );
    }
    let mut cell = k::kind(
        el().key(key)
            .padding(CELL_PAD, CELL_PAD)
            .radius(tok::R_ROW())
            .child(t),
        s,
        Kind::Bare,
    )
    .on_hover(send(msg(hover)))
    .on_press(send(msg(press)));
    if marked {
        cell = cell.reveal();
    }
    cell
}

/// The grid of `tiles` (each made from its index), scrolling, three rows high.
fn grid(n: usize, mut tile: impl FnMut(usize) -> crate::ui::core::View) -> crate::ui::core::View {
    use crate::ui::core as k;
    use kestrel_ui::{col, el, row};
    let rows: Vec<_> = (0..n)
        .collect::<Vec<_>>()
        .chunks(COLS)
        .map(|chunk| row().gap(GAP).children(chunk.iter().map(|&i| tile(i))))
        .collect();
    el().w_full().h(VIEW_H).scroll(VIEW_H).child(
        col()
            .key("grid")
            .w_full()
            .gap(GAP)
            .glide(k::scroll_motion())
            .children(rows),
    )
}

/// The faint image icon while a list is read for the first time.
fn waiting(s: crate::theme::Scheme) -> crate::ui::core::View {
    use crate::ui::core as k;
    use kestrel_ui::el;
    el().w_full()
        .padding(tok::NONE, tok::XXL)
        .center()
        .child(k::icon(Icon::Image, tok::ICON_XL, s.ink_faint))
}

/// The empty grid's place, saying why: one line, and smaller ones under it.
fn empty(s: crate::theme::Scheme, line: String, more: &[String]) -> crate::ui::core::View {
    use crate::ui::core as k;
    use kestrel_ui::{col, el};
    let mut c = col()
        .w_full()
        .h(3.0 * tok::XXXL * 2.0)
        .center_cross()
        .gap(tok::S)
        .child(el().h(2.0 * tok::XXXL))
        .child(k::label(line, text::BODY, s.ink_dim));
    for m in more {
        c = c.child(k::label(m.clone(), text::SMALL, s.ink_faint));
    }
    c
}

/// A path with the home folder as `~`.
fn shown_path(p: &Path) -> String {
    let h = std::env::var("HOME").unwrap_or_default();
    match p.strip_prefix(&h) {
        Ok(rest) => format!("~/{}", rest.display()),
        Err(_) => p.display().to_string(),
    }
}

fn pictures_body(app: &crate::app::App, current: Option<&Path>) -> crate::ui::core::View {
    let st = &app.panels.wallpaper;
    let s = app.scheme;
    match &st.items {
        None => waiting(s),
        // A folder with nothing to set (or none at all) says which.
        Some(v) if v.is_empty() => {
            let f = folder(&app.config);
            empty(s, empty_folder_line(&f, f.is_dir()), &[])
        }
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

/// What an empty folder view says: nothing kestrel can set in it, or no such folder.
fn empty_folder_line(f: &Path, exists: bool) -> String {
    if exists {
        format!("Nothing to set in {}", shown_path(f))
    } else {
        format!("No folder {}", shown_path(f))
    }
}

fn live_body(app: &crate::app::App, current: Option<&Path>) -> crate::ui::core::View {
    let st = &app.panels.wallpaper;
    let s = app.scheme;
    match &st.lives {
        None => waiting(s),
        Some(v) if v.is_empty() => empty(
            s,
            "No live wallpapers found".into(),
            &[
                "Wallpaper Engine and Lively libraries on a Windows drive show here once the \
                 drive is open (open it from the file picker's sidebar)."
                    .into(),
                format!(
                    "Videos, GIFs and shaders go in {}.",
                    shown_path(&config::expand("~/Videos/Wallpapers"))
                ),
            ],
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
    app: &crate::app::App,
    tiles: Option<&[LiveTile]>,
    current: Option<&Path>,
) -> Option<crate::ui::core::View> {
    use crate::services::wallpapers::Play;
    use crate::ui::core as k;
    use kestrel_ui::row;
    let st = &app.panels.wallpaper;
    let s = app.scheme;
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
    let ink = if t.playable() { s.ink_dim } else { s.ink_faint };
    Some(
        row()
            .w_full()
            .gap(tok::S)
            .center_cross()
            .child(k::label(t.item.title.clone(), text::SMALL, s.ink))
            .child(k::label(
                format!("{} · {what}", t.item.source.name()),
                text::SMALL,
                ink,
            )),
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
            empty_folder_line(&f, true),
            "Nothing to set in ~/Videos/Wallpapers"
        );
        assert_eq!(
            empty_folder_line(&f, false),
            "No folder ~/Videos/Wallpapers"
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
        let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/kestrel-video/tests/data");
        for (from, to) in [("h264-444.mp4", "c-444.mp4"), ("anim.gif", "b-anim.gif")] {
            std::fs::copy(data.join(from), d.join(to)).unwrap();
        }
        std::fs::write(
            d.join("a-plasma.frag"),
            b"void mainImage(out vec4 c, in vec2 p){}",
        )
        .unwrap();
        std::fs::write(d.join("notes.txt"), b"no").unwrap();
        let files = list(d.clone()).await;
        let names: Vec<String> = files
            .iter()
            .map(|(p, _)| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        assert_eq!(names, ["a-plasma.frag", "b-anim.gif", "c-444.mp4"]);
        let tiles = folder_tiles(
            files.into_iter().map(|(p, _)| p).collect(),
            kestrel_video::caps::default_node(),
        )
        .await;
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
