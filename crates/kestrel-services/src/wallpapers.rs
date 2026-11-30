//! Live wallpapers already on this machine: Wallpaper Engine's Steam Workshop items and its own
//! projects (any Steam library: Linux, Flatpak, and Windows libraries on mounted drives), Lively
//! Wallpaper's library on mounted Windows drives (its classic and its Microsoft Store folder,
//! and a library moved elsewhere in its settings), and plain video files, animated GIFs and
//! shaders in the given folders. Read only: nothing is mounted (that is the user's call) and nothing written.
//!
//! What each library's metadata says:
//! - Wallpaper Engine (app 431960): each item is a folder with a `project.json` whose `title`,
//!   `type` ("video", "scene", "web", "application"), `file` and `preview` (an image or GIF)
//!   are read. Only "video" items are clips; a scene is Wallpaper Engine's own renderer's.
//! - Lively Wallpaper (lively-community/lively, `Lively.Models/LivelyInfoModel.cs`): each item
//!   is a folder with `LivelyInfo.json`: `Title`, `Type` (`WallpaperType`, serialised by
//!   Newtonsoft as its number: app 0, web 1, webaudio 2, url 3, bizhawk 4, unity 5, godot 6,
//!   video 7, gif 8, unityaudio 9, videostream 10, picture 11), `FileName` (in the folder, or a
//!   Windows path when `IsAbsolutePath`), `Thumbnail` and `Preview`. The library is
//!   `%LOCALAPPDATA%\Lively Wallpaper\Library\wallpapers` (`Constants.CommonPartialPaths`), or
//!   under `Packages\12030rocksdanister.LivelyWallpaper_*\LocalCache\Local` for the Store build,
//!   or wherever `Settings.json`'s `WallpaperDir` moved it.
//!
//! Blocking file reads: call `scan` off the UI thread.

use serde::Deserialize;
use std::path::{Path, PathBuf};

/// Where an item comes from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    WallpaperEngine,
    Lively,
    /// A video file or a shader in a folder.
    Folder,
}

impl Source {
    pub fn name(self) -> &'static str {
        match self {
            Source::WallpaperEngine => "Wallpaper Engine",
            Source::Lively => "Lively Wallpaper",
            Source::Folder => "Folder",
        }
    }
}

/// What kestrel can do with an item.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Play {
    /// A clip kestrel decodes.
    Video,
    /// An animated GIF.
    Gif,
    /// A Shadertoy shader.
    Shader,
    /// A still picture.
    Picture,
    /// Not playable here, and why.
    No(String),
}

/// One wallpaper of a library.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Item {
    pub source: Source,
    pub title: String,
    /// The file that is the wallpaper (none: the library does not say, or it is not there).
    pub file: Option<PathBuf>,
    /// The library's own preview picture (JPEG, PNG, GIF...).
    pub preview: Option<PathBuf>,
    pub play: Play,
}

/// Wallpaper Engine's `project.json` (the parts read).
#[derive(Debug, Default, Deserialize)]
#[serde(default)]
struct Project {
    title: String,
    #[serde(rename = "type")]
    kind: String,
    file: String,
    preview: String,
}

/// Lively's `LivelyInfo.json` (the parts read).
#[derive(Debug, Default, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
struct LivelyInfo {
    title: Option<String>,
    thumbnail: Option<String>,
    preview: Option<String>,
    #[serde(rename = "Type")]
    kind: Option<serde_json::Value>,
    file_name: Option<String>,
    is_absolute_path: bool,
}

/// Lively's `WallpaperType` names, by their number.
const LIVELY_TYPES: [&str; 12] = [
    "app",
    "web",
    "webaudio",
    "url",
    "bizhawk",
    "unity",
    "godot",
    "video",
    "gif",
    "unityaudio",
    "videostream",
    "picture",
];

/// Wallpaper Engine's Steam app id (its workshop folder's name).
const WALLPAPER_ENGINE: &str = "431960";

/// Everything found, each library's items sorted by title: Wallpaper Engine's, then
/// Lively's, then the folders'. `home`: the user's home; `user`: their login (the removable
/// drives' mount folder); `folders`: plain folders to list videos and shaders from.
pub fn scan(home: &Path, user: &str, folders: &[PathBuf]) -> Vec<Item> {
    scan_on(home, &windows_drives(user), folders)
}

/// `scan` with the drives given.
fn scan_on(home: &Path, drives: &[PathBuf], folders: &[PathBuf]) -> Vec<Item> {
    let mut out = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    let mut fresh = |p: &Path| {
        let c = p.canonicalize().unwrap_or_else(|_| p.to_path_buf());
        if seen.contains(&c) {
            false
        } else {
            seen.push(c);
            true
        }
    };
    let mut we = Vec::new();
    for lib in steam_libraries(home, drives) {
        let steamapps = lib.join("steamapps");
        for dir in [
            steamapps.join("workshop/content").join(WALLPAPER_ENGINE),
            steamapps.join("common/wallpaper_engine/projects/myprojects"),
        ] {
            for item in subdirs(&dir) {
                if fresh(&item)
                    && let Some(i) = wallpaper_engine_item(&item)
                {
                    we.push(i);
                }
            }
        }
    }
    sort(&mut we);
    out.extend(we);
    let mut lively = Vec::new();
    for lib in lively_libraries(drives) {
        for item in subdirs(&lib) {
            if fresh(&item)
                && let Some(i) = lively_item(&item, drives)
            {
                lively.push(i);
            }
        }
    }
    sort(&mut lively);
    out.extend(lively);
    let mut plain = Vec::new();
    for dir in folders {
        let Ok(rd) = std::fs::read_dir(dir) else {
            continue;
        };
        for e in rd.flatten() {
            let p = e.path();
            if !p.is_file() || !fresh(&p) {
                continue;
            }
            // Live: what moves (a folder's pictures are the folder view's).
            let play = match classify(&p) {
                Some(Play::Picture) | None => continue,
                Some(play) => play,
            };
            plain.push(Item {
                source: Source::Folder,
                title: p
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default(),
                file: Some(p),
                preview: None,
                play,
            });
        }
    }
    sort(&mut plain);
    out.extend(plain);
    out
}

fn sort(items: &mut [Item]) {
    items.sort_by_key(|i| i.title.to_lowercase());
}

/// The folders in `dir` (none if it is not there).
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
        .map(|rd| {
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir())
                .collect()
        })
        .unwrap_or_default();
    v.sort();
    v
}

/// The mounted drives that hold a Windows installation or a Steam library: every folder
/// mounted under `/run/media/<user>`, `/media/<user>` and `/mnt` (udisks' and the usual
/// places). Read as they are; nothing is mounted here.
pub fn windows_drives(user: &str) -> Vec<PathBuf> {
    let mut v = Vec::new();
    for base in [
        PathBuf::from("/run/media").join(user),
        PathBuf::from("/media").join(user),
        PathBuf::from("/mnt"),
    ] {
        v.extend(subdirs(&base));
    }
    v
}

/// Every Steam library folder (the one that has `steamapps`): the Linux client's (native and
/// Flatpak) and its `libraryfolders.vdf` entries, and Windows clients' on mounted drives with
/// theirs (a Windows path is looked for on every mounted drive, its drive letter dropped).
fn steam_libraries(home: &Path, drives: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = vec![
        home.join(".local/share/Steam"),
        home.join(".steam/steam"),
        home.join(".var/app/com.valvesoftware.Steam/.local/share/Steam"),
        home.join(".var/app/com.valvesoftware.Steam/data/Steam"),
    ];
    for d in drives {
        roots.push(d.join("Program Files (x86)/Steam"));
        roots.push(d.join("Program Files/Steam"));
        roots.push(d.join("Steam"));
        roots.push(d.join("SteamLibrary"));
    }
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if p.join("steamapps").is_dir() && !libs.contains(&p) {
            libs.push(p);
        }
    };
    for r in roots {
        let vdf = std::fs::read_to_string(r.join("steamapps/libraryfolders.vdf"))
            .or_else(|_| std::fs::read_to_string(r.join("config/libraryfolders.vdf")));
        add(r);
        if let Ok(vdf) = vdf {
            for path in library_paths(&vdf) {
                for p in on_drives(&path, drives) {
                    add(p);
                }
            }
        }
    }
    libs
}

/// Where a path from a library's metadata is on this machine: a Linux path as it is; a
/// Windows one (`D:\SteamLibrary`) on each mounted drive, its letter dropped.
fn on_drives(path: &str, drives: &[PathBuf]) -> Vec<PathBuf> {
    let b = path.as_bytes();
    if b.len() >= 2 && b[1] == b':' {
        let rest = path[2..].trim_start_matches(['\\', '/']).replace('\\', "/");
        drives.iter().map(|d| d.join(&rest)).collect()
    } else {
        vec![PathBuf::from(path)]
    }
}

/// The `"path"` values of a `libraryfolders.vdf` (Valve's KeyValues text: quoted keys and
/// values, backslashes escaped).
pub fn library_paths(vdf: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in vdf.lines() {
        let mut parts = quoted(line).into_iter();
        if parts.next().as_deref() == Some("path")
            && let Some(v) = parts.next()
        {
            out.push(v);
        }
    }
    out
}

/// The quoted strings of one KeyValues line, unescaped.
fn quoted(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur: Option<String> = None;
    let mut chars = line.chars();
    while let Some(c) = chars.next() {
        match (c, cur.as_mut()) {
            ('"', None) => cur = Some(String::new()),
            ('"', Some(_)) => out.extend(cur.take()),
            ('\\', Some(s)) => {
                if let Some(n) = chars.next() {
                    s.push(n);
                }
            }
            (c, Some(s)) => s.push(c),
            _ => {}
        }
    }
    out
}

/// A Wallpaper Engine item folder's wallpaper, from its `project.json`.
fn wallpaper_engine_item(dir: &Path) -> Option<Item> {
    let text = std::fs::read_to_string(dir.join("project.json")).ok()?;
    let p: Project = serde_json::from_str(&text).ok()?;
    let title = if p.title.trim().is_empty() {
        dir.file_name()?.to_string_lossy().into_owned()
    } else {
        p.title.trim().to_string()
    };
    let file = (!p.file.is_empty())
        .then(|| dir.join(p.file.replace('\\', "/")))
        .filter(|f| f.is_file());
    let preview = (!p.preview.is_empty())
        .then(|| dir.join(p.preview.replace('\\', "/")))
        .filter(|f| f.is_file());
    let play = match p.kind.to_lowercase().as_str() {
        "video" => match &file {
            Some(f) if is_video(f) => Play::Video,
            Some(_) => Play::No("its video is in a format kestrel does not read".into()),
            None => Play::No("its video file is missing".into()),
        },
        "scene" => Play::No("a Wallpaper Engine scene (drawn by Wallpaper Engine itself)".into()),
        "web" => Play::No("a web page".into()),
        "application" => Play::No("a Windows program".into()),
        "" => Play::No("its project does not say what it is".into()),
        other => Play::No(format!("a Wallpaper Engine {other}")),
    };
    Some(Item {
        source: Source::WallpaperEngine,
        title,
        file,
        preview,
        play,
    })
}

/// Lively's libraries on the mounted Windows drives: each user's classic and Store folder, and
/// one moved in Lively's settings.
fn lively_libraries(drives: &[PathBuf]) -> Vec<PathBuf> {
    let mut libs: Vec<PathBuf> = Vec::new();
    let mut add = |p: PathBuf| {
        if p.is_dir() && !libs.contains(&p) {
            libs.push(p);
        }
    };
    for d in drives {
        for user in subdirs(&d.join("Users")) {
            let local = user.join("AppData/Local");
            let mut data = vec![local.join("Lively Wallpaper")];
            for pkg in subdirs(&local.join("Packages")) {
                if pkg.file_name().is_some_and(|n| {
                    n.to_string_lossy()
                        .starts_with("12030rocksdanister.LivelyWallpaper_")
                }) {
                    data.push(pkg.join("LocalCache/Local/Lively Wallpaper"));
                }
            }
            for dir in data {
                add(dir.join("Library/wallpapers"));
                // A library moved elsewhere (Settings.json's WallpaperDir).
                if let Ok(text) = std::fs::read_to_string(dir.join("Settings.json"))
                    && let Some(moved) = settings_wallpaper_dir(&text)
                {
                    for p in on_drives(&moved, drives) {
                        add(p.join("wallpapers"));
                    }
                }
            }
        }
    }
    libs
}

/// Lively's `Settings.json` `WallpaperDir`.
fn settings_wallpaper_dir(text: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    v.get("WallpaperDir")?
        .as_str()
        .filter(|s| !s.is_empty())
        .map(String::from)
}

/// Lively's `Type` as its name (Newtonsoft writes the number; a string is taken too).
fn lively_type(v: Option<&serde_json::Value>) -> String {
    match v {
        Some(serde_json::Value::Number(n)) => n
            .as_u64()
            .and_then(|i| LIVELY_TYPES.get(i as usize))
            .map_or_else(|| format!("type {n}"), |s| (*s).to_string()),
        Some(serde_json::Value::String(s)) => s.to_lowercase(),
        _ => "web".into(),
    }
}

/// A Lively item folder's wallpaper, from its `LivelyInfo.json`.
fn lively_item(dir: &Path, drives: &[PathBuf]) -> Option<Item> {
    let text = std::fs::read_to_string(dir.join("LivelyInfo.json")).ok()?;
    let info: LivelyInfo = serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()?;
    let here = |name: &str| -> Option<PathBuf> {
        if name.is_empty() {
            return None;
        }
        let p = dir.join(name.replace('\\', "/"));
        p.is_file().then_some(p)
    };
    let file = info.file_name.as_deref().and_then(|f| {
        if info.is_absolute_path {
            on_drives(f, drives).into_iter().find(|p| p.is_file())
        } else {
            here(f)
        }
    });
    let preview = info
        .thumbnail
        .as_deref()
        .and_then(here)
        .or_else(|| info.preview.as_deref().and_then(here));
    let kind = lively_type(info.kind.as_ref());
    let play = match kind.as_str() {
        "video" => match &file {
            Some(f) if is_video(f) => Play::Video,
            Some(_) => Play::No("its video is in a format kestrel does not read".into()),
            None => Play::No("its video file is not on a mounted drive".into()),
        },
        "picture" => match &file {
            Some(f) if is_picture(f) => Play::Picture,
            _ => Play::No("its picture is missing or in a format kestrel does not read".into()),
        },
        "gif" => match &file {
            Some(f) if is_gif(f) => Play::Gif,
            Some(_) => Play::No("its file is not a GIF".into()),
            None => Play::No("its GIF is not on a mounted drive".into()),
        },
        "web" | "webaudio" | "url" => Play::No("a web page".into()),
        "videostream" => Play::No("a video stream from the web".into()),
        "app" | "unity" | "unityaudio" | "godot" | "bizhawk" => {
            Play::No("a Windows program".into())
        }
        other => Play::No(format!("a Lively {other}")),
    };
    let title = info
        .title
        .filter(|t| !t.trim().is_empty())
        .map(|t| t.trim().to_string())
        .or_else(|| Some(dir.file_name()?.to_string_lossy().into_owned()))?;
    Some(Item {
        source: Source::Lively,
        title,
        file,
        preview,
        play,
    })
}

/// What kestrel can set `p` as, the one rule for every list of wallpapers (the picker's folder
/// and its live wallpapers): a shader by its name (`.frag`, `.glsl`), a clip by its first bytes
/// (MP4/MOV, Matroska/WebM), a GIF by its first bytes, a picture by its name (JPEG, PNG,
/// WebP); none: nothing kestrel sets. Reads 12 bytes of a file that is not a shader or a
/// picture by name: call it off the UI thread.
pub fn classify(p: &Path) -> Option<Play> {
    if is_shader(p) {
        Some(Play::Shader)
    } else if is_picture(p) {
        Some(Play::Picture)
    } else if is_video(p) {
        Some(Play::Video)
    } else if is_gif(p) {
        Some(Play::Gif)
    } else {
        None
    }
}

/// Whether the picker opens on its live wallpapers for `current` (the wallpaper set now), with
/// `folder` its wallpaper folder: a wallpaper in the folder is shown there, one elsewhere that
/// is not a picture (by its name: no file is read) in the live view.
pub fn opens_live(current: Option<&Path>, folder: &Path) -> bool {
    match current {
        Some(c) if c.parent() == Some(folder) => false,
        Some(c) => !is_picture(c),
        None => false,
    }
}

/// A file's first 12 bytes (fewer if it is shorter; none if it cannot be read).
fn head(p: &Path) -> ([u8; 12], usize) {
    use std::io::Read;
    let mut head = [0u8; 12];
    let n = std::fs::File::open(p)
        .and_then(|mut f| f.read(&mut head))
        .unwrap_or(0);
    (head, n)
}

/// A video kestrel reads, by its first bytes (MP4/MOV or Matroska/WebM).
fn is_video(p: &Path) -> bool {
    let (head, n) = head(p);
    (n >= 4 && head[..4] == [0x1a, 0x45, 0xdf, 0xa3]) || (n >= 8 && &head[4..8] == b"ftyp")
}

/// A GIF, by its first bytes (`GIF87a` / `GIF89a`).
fn is_gif(p: &Path) -> bool {
    let (head, n) = head(p);
    n >= 6 && (&head[..6] == b"GIF87a" || &head[..6] == b"GIF89a")
}

fn is_shader(p: &Path) -> bool {
    p.extension()
        .is_some_and(|e| matches!(e.to_string_lossy().to_lowercase().as_str(), "frag" | "glsl"))
}

fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| {
        matches!(
            e.to_string_lossy().to_lowercase().as_str(),
            "jpg" | "jpeg" | "png" | "webp"
        )
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-wp-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn library_folders_are_read_from_the_vdf() {
        let vdf = r#""libraryfolders"
{
	"0"
	{
		"path"		"C:\\Program Files (x86)\\Steam"
		"label"		""
	}
	"1"
	{
		"path"		"/home/someone/Games/SteamLibrary"
	}
}"#;
        assert_eq!(
            library_paths(vdf),
            [
                "C:\\Program Files (x86)\\Steam",
                "/home/someone/Games/SteamLibrary"
            ]
        );
        let drives = [PathBuf::from("/run/media/u/Windows")];
        assert_eq!(
            on_drives("D:\\SteamLibrary", &drives),
            [PathBuf::from("/run/media/u/Windows/SteamLibrary")]
        );
    }

    #[test]
    fn wallpaper_engine_items_say_what_they_are() {
        let d = temp("we");
        let video = d.join("111");
        std::fs::create_dir_all(&video).unwrap();
        std::fs::write(video.join("rain.mp4"), b"\0\0\0\x20ftypisom\0\0").unwrap();
        std::fs::write(video.join("preview.gif"), b"GIF89a").unwrap();
        std::fs::write(
            video.join("project.json"),
            r#"{"title":"Rain","type":"Video","file":"rain.mp4","preview":"preview.gif"}"#,
        )
        .unwrap();
        let i = wallpaper_engine_item(&video).unwrap();
        assert_eq!((i.title.as_str(), &i.play), ("Rain", &Play::Video));
        assert!(i.preview.is_some() && i.file.is_some());
        let scene = d.join("222");
        std::fs::create_dir_all(&scene).unwrap();
        std::fs::write(
            scene.join("project.json"),
            r#"{"title":"City","type":"scene","file":"scene.json"}"#,
        )
        .unwrap();
        let i = wallpaper_engine_item(&scene).unwrap();
        assert!(matches!(i.play, Play::No(ref why) if why.contains("scene")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn lively_items_by_their_type_number_or_name() {
        let d = temp("lively");
        let video = d.join("abc");
        std::fs::create_dir_all(&video).unwrap();
        std::fs::write(video.join("waves.webm"), [0x1a, 0x45, 0xdf, 0xa3, 0, 0]).unwrap();
        std::fs::write(video.join("thumbnail.jpg"), b"x").unwrap();
        std::fs::write(
            video.join("LivelyInfo.json"),
            "\u{feff}{\"AppVersion\":\"2.0.0.0\",\"Title\":\"Waves\",\"Thumbnail\":\"thumbnail.jpg\",\
             \"Type\":7,\"FileName\":\"waves.webm\",\"IsAbsolutePath\":false}",
        )
        .unwrap();
        let i = lively_item(&video, &[]).unwrap();
        assert_eq!((i.title.as_str(), &i.play), ("Waves", &Play::Video));
        assert!(i.preview.is_some());
        let web = d.join("def");
        std::fs::create_dir_all(&web).unwrap();
        std::fs::write(
            web.join("LivelyInfo.json"),
            r#"{"Title":"Clock","Type":1,"FileName":"index.html"}"#,
        )
        .unwrap();
        assert!(
            matches!(lively_item(&web, &[]).unwrap().play, Play::No(ref w) if w.contains("web"))
        );
        let gif = d.join("ghi");
        std::fs::create_dir_all(&gif).unwrap();
        std::fs::write(
            gif.join("LivelyInfo.json"),
            r#"{"Title":"Cat","Type":"gif","FileName":"cat.gif"}"#,
        )
        .unwrap();
        // Its file not there: said why.
        assert!(
            matches!(lively_item(&gif, &[]).unwrap().play, Play::No(ref w) if w.contains("GIF"))
        );
        // There, a GIF by its first bytes: played.
        std::fs::write(gif.join("cat.gif"), b"GIF89a\x01\x00\x01\x00").unwrap();
        assert_eq!(lively_item(&gif, &[]).unwrap().play, Play::Gif);
        assert_eq!(
            settings_wallpaper_dir(r#"{"WallpaperDir":"D:\\Lively"}"#).as_deref(),
            Some("D:\\Lively")
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn one_rule_says_what_each_file_is() {
        let d = temp("classify");
        let write = |n: &str, b: &[u8]| {
            std::fs::write(d.join(n), b).unwrap();
            d.join(n)
        };
        // By content for clips and GIFs (a clip named .jpg is a clip), by name for the rest.
        assert_eq!(
            classify(&write("a.mov", b"\0\0\0\x20ftypqt  \0\0")),
            Some(Play::Video)
        );
        assert_eq!(
            classify(&write("b.webm", &[0x1a, 0x45, 0xdf, 0xa3, 0, 0])),
            Some(Play::Video)
        );
        assert_eq!(
            classify(&write("c.gif", b"GIF89a\x01\x00")),
            Some(Play::Gif)
        );
        assert_eq!(
            classify(&write("d.frag", b"void mainImage")),
            Some(Play::Shader)
        );
        assert_eq!(
            classify(&write("e.JPG", b"\xff\xd8\xff")),
            Some(Play::Picture)
        );
        assert_eq!(classify(&write("f.txt", b"text")), None);
        assert_eq!(
            classify(&write("g.bin", b"\0\0\0\x20ftypisom")),
            Some(Play::Video)
        );
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn the_picker_opens_where_the_wallpaper_is() {
        let folder = Path::new("/home/u/Videos/Wallpapers");
        // In the folder (a picture or a clip): the folder view.
        assert!(!opens_live(Some(&folder.join("rain.mp4")), folder));
        assert!(!opens_live(Some(&folder.join("sea.jpg")), folder));
        // Elsewhere: a clip or shader in the live view, a picture in the folder view.
        assert!(opens_live(
            Some(Path::new("/w/workshop/1/scene.mp4")),
            folder
        ));
        assert!(opens_live(Some(Path::new("/home/u/plasma.frag")), folder));
        assert!(!opens_live(
            Some(Path::new("/home/u/Pictures/a.png")),
            folder
        ));
        assert!(!opens_live(None, folder));
    }

    #[test]
    fn folders_list_videos_gifs_and_shaders_only() {
        let d = temp("folder");
        std::fs::write(d.join("a.mp4"), b"\0\0\0\x20ftypisom\0\0").unwrap();
        std::fs::write(d.join("b.frag"), b"void mainImage(out vec4 c, in vec2 p){}").unwrap();
        std::fs::write(d.join("c.txt"), b"no").unwrap();
        std::fs::write(d.join("d.gif"), b"GIF87a\x01\x00\x01\x00").unwrap();
        let items = scan_on(
            Path::new("/nonexistent-home"),
            &[],
            std::slice::from_ref(&d),
        );
        let names: Vec<_> = items
            .iter()
            .map(|i| (i.title.as_str(), i.play.clone()))
            .collect();
        assert_eq!(
            names,
            [("a", Play::Video), ("b", Play::Shader), ("d", Play::Gif)]
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}
