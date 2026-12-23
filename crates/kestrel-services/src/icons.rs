//! Freedesktop icon lookup: name → file, searching the user's theme, then hicolor, then
//! pixmaps. Results (including misses) are cached, and searched again (off the caller's
//! thread) when an icon folder changes (an app installed, updated or removed: see
//! crate::stale). Cached for the life of the process, a
//! removed package's icon stayed the answer and drew nothing: an app reinstalled from another
//! package showed an empty tray icon until the shell restarted.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const SIZES: &[&str] = &[
    "scalable", "48x48", "64x64", "96x96", "128x128", "256x256", "32x32", "24x24", "512x512",
    "symbolic",
];
const KINDS: &[&str] = &[
    "apps",
    "devices",
    "status",
    "panel",
    "actions",
    "places",
    "mimetypes",
];

fn theme() -> String {
    // GTK settings carry the user's chosen theme.
    let home = std::env::var("HOME").unwrap_or_default();
    for f in [
        ".config/gtk-4.0/settings.ini",
        ".config/gtk-3.0/settings.ini",
    ] {
        if let Ok(s) = std::fs::read_to_string(Path::new(&home).join(f)) {
            for line in s.lines() {
                if let Some(v) = line.trim().strip_prefix("gtk-icon-theme-name") {
                    let v = v.trim_start_matches([' ', '=']).trim();
                    if !v.is_empty() {
                        return v.to_string();
                    }
                }
            }
        }
    }
    "Adwaita".into()
}

fn roots() -> &'static Vec<PathBuf> {
    static R: OnceLock<Vec<PathBuf>> = OnceLock::new();
    R.get_or_init(|| {
        let mut bases = Vec::new();
        // The icon theme spec's order: ~/.icons, then each data directory's icons.
        if let Some(h) = std::env::var_os("HOME") {
            bases.push(Path::new(&h).join(".icons"));
        }
        bases.extend(crate::xdg::data_all().into_iter().map(|d| d.join("icons")));
        let mut themes = vec![theme()];
        for t in ["hicolor", "Adwaita", "breeze"] {
            if !themes.iter().any(|x| x == t) {
                themes.push(t.into());
            }
        }
        let mut roots = Vec::new();
        for t in &themes {
            for b in &bases {
                let p = b.join(t);
                if p.is_dir() {
                    roots.push(p);
                }
            }
        }
        roots
    })
}

/// `name` in these theme folders, in the freedesktop layouts (size/kind or kind/size), SVG
/// before PNG, the sizes in `SIZES`' order.
fn search_roots<'a>(roots: impl IntoIterator<Item = &'a PathBuf>, name: &str) -> Option<PathBuf> {
    for root in roots {
        for size in SIZES {
            for kind in KINDS {
                for (layout, ext) in [
                    (root.join(size).join(kind), "svg"),
                    (root.join(size).join(kind), "png"),
                    (root.join(kind).join(size), "svg"),
                    (root.join(kind).join(size), "png"),
                ] {
                    let f = layout.join(format!("{name}.{ext}"));
                    if f.is_file() {
                        return Some(f);
                    }
                }
            }
        }
    }
    None
}

/// `name` in an app's own icon theme path (a tray item's `IconThemePath`, as the
/// StatusNotifierItem spec has it: a folder searched before the system themes). It may be a
/// theme folder itself, a folder of themes (`…/icons` holding `hicolor`), or hold the file flat.
/// Blocking: off the UI thread.
pub fn lookup_in(theme_path: &Path, name: &str) -> Option<PathBuf> {
    if name.is_empty() || !theme_path.is_dir() {
        return None;
    }
    for ext in ["svg", "png"] {
        let f = theme_path.join(format!("{name}.{ext}"));
        if f.is_file() {
            return Some(f);
        }
    }
    let mut roots = vec![theme_path.to_path_buf(), theme_path.join("hicolor")];
    if let Ok(rd) = std::fs::read_dir(theme_path) {
        roots.extend(
            rd.flatten()
                .map(|e| e.path())
                .filter(|p| p.is_dir() && !roots_contains_size(p)),
        );
    }
    // An app's own folder holds whatever sizes it ships (tray marks are often only 16 or 22
    // px, which the system search's list leaves out): every size folder found, scalable
    // first, then the largest.
    for root in &roots {
        let Ok(rd) = std::fs::read_dir(root) else {
            continue;
        };
        let mut sizes: Vec<PathBuf> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| roots_contains_size(p))
            .collect();
        sizes.sort_by_key(|p| {
            let n = p.file_name().and_then(|n| n.to_str()).unwrap_or_default();
            std::cmp::Reverse(if n == "scalable" {
                u32::MAX
            } else {
                n.split('x')
                    .next()
                    .and_then(|w| w.parse().ok())
                    .unwrap_or(0)
            })
        });
        for size in sizes {
            for kind in KINDS {
                for ext in ["svg", "png"] {
                    let f = size.join(kind).join(format!("{name}.{ext}"));
                    if f.is_file() {
                        return Some(f);
                    }
                }
            }
        }
    }
    search_roots(&roots, name)
}

/// Whether `p` is a size folder (`22x22`, `scalable`, …), not a theme.
fn roots_contains_size(p: &Path) -> bool {
    p.file_name().and_then(|n| n.to_str()).is_some_and(|n| {
        n == "scalable"
            || (n.split('x').count() == 2 && n.chars().next().is_some_and(|c| c.is_ascii_digit()))
    })
}

fn search(name: &str) -> Option<PathBuf> {
    let p = Path::new(name);
    if p.is_absolute() {
        return p.is_file().then(|| p.to_path_buf());
    }
    if let Some(f) = search_roots(roots(), name) {
        return Some(f);
    }
    for ext in ["svg", "png", "xpm"] {
        let f = Path::new("/usr/share/pixmaps").join(format!("{name}.{ext}"));
        if f.is_file() && ext != "xpm" {
            return Some(f);
        }
    }
    None
}

/// The folders an icon is found in: each theme root and its size/kind folders (where a
/// package puts its icons), and the pixmaps folders. Of the size/kind folders that could be
/// there (3360 places with six data folders), only those that exist are kept (~70), found
/// once and again only when a theme root or one of its first-level folders changed (making a
/// folder changes its parent's time). Probing every place on each check was 3360 `stat` calls
/// on the UI thread every few seconds (Settings › Default apps: 16.5 ms of CPU to show).
fn watched() -> Vec<PathBuf> {
    type Found = (
        Vec<Option<std::time::SystemTime>>,
        Vec<PathBuf>,
        Vec<PathBuf>,
    );
    static FOUND: Mutex<Option<Found>> = Mutex::new(None);
    let mtime = |d: &Path| std::fs::metadata(d).and_then(|m| m.modified()).ok();
    let mut found = FOUND
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // The roots and their first-level folders: what changes when a folder is added.
    let upper = |levels: &[PathBuf]| levels.iter().map(|d| mtime(d)).collect::<Vec<_>>();
    let fresh = match found.as_ref() {
        Some((times, levels, _)) => upper(levels) != *times,
        None => true,
    };
    if fresh {
        let mut levels = Vec::new();
        let mut dirs = Vec::new();
        for root in roots() {
            levels.push(root.clone());
            for first in SIZES.iter().chain(KINDS) {
                let d = root.join(first);
                if !d.is_dir() {
                    continue;
                }
                let inner: &[&str] = if SIZES.contains(first) { KINDS } else { SIZES };
                for second in inner {
                    let d2 = d.join(second);
                    if d2.is_dir() {
                        dirs.push(d2);
                    }
                }
                levels.push(d);
            }
        }
        *found = Some((upper(&levels), levels, dirs));
    }
    let Some((_, levels, dirs)) = found.as_ref() else {
        return Vec::new();
    };
    let mut out: Vec<PathBuf> = roots().clone();
    out.extend(dirs.iter().cloned());
    // The first-level folders too: one made under a root shows as that root's change, one
    // made under them as theirs.
    out.extend(levels.iter().filter(|d| !roots().contains(d)).cloned());
    out.extend(
        crate::xdg::data_all()
            .into_iter()
            .map(|d| d.join("pixmaps")),
    );
    out
}

/// Every name looked up, with what was found (or not).
static CACHE: Mutex<Option<HashMap<String, Option<PathBuf>>>> = Mutex::new(None);
static READ: crate::stale::Stamp = crate::stale::Stamp::new();

fn find(name: &str) -> Option<PathBuf> {
    search(name).or_else(|| search(&name.to_lowercase()))
}

/// Every name looked up so far searched again, on the stale thread, and the answers swapped in
/// together: the callers keep the old ones until then (the cache was emptied, and each name
/// searched again by whichever caller asked next, which could be the bar's view). A name first
/// looked up meanwhile was searched after the change, so it stays as found.
/// Bumped each time the icon folders changed and the names were searched again: pictures
/// decoded from icon files watch it to drop their copies of files that changed (an app updated
/// in place keeps the same path for its new icon).
static CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// How many times the icon folders have changed (see `CHANGES`).
pub fn changes() -> u64 {
    CHANGES.load(std::sync::atomic::Ordering::Acquire)
}

fn research() {
    let names: Vec<String> = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .map(|c| c.keys().cloned().collect())
        .unwrap_or_default();
    let fresh: Vec<(String, Option<PathBuf>)> = names
        .into_iter()
        .map(|n| {
            let f = find(&n);
            (n, f)
        })
        .collect();
    CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .get_or_insert_default()
        .extend(fresh);
    CHANGES.fetch_add(1, std::sync::atomic::Ordering::Release);
}

pub fn lookup(name: &str) -> Option<PathBuf> {
    if name.is_empty() {
        return None;
    }
    READ.check(watched, research);
    if let Some(hit) = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        .and_then(|c| c.get(name))
    {
        return hit.clone();
    }
    let found = find(name);
    let mut cache = CACHE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let cache = cache.get_or_insert_default();
    // Bounded: a notification's icon can be any string or file an app sends (a picture in /tmp
    // named for that message), and each was kept, and searched again at every theme change,
    // for the life of the shell.
    if cache.len() >= NAMES_MAX {
        cache.clear();
    }
    cache.insert(name.to_string(), found.clone());
    found
}

/// The most names `lookup` keeps answers for (the apps, tray items and sounds in use are a few
/// hundred).
const NAMES_MAX: usize = 4096;

#[cfg(test)]
mod theme_path_tests {
    #[test]
    fn an_apps_own_theme_path_is_searched_in_every_layout() {
        let d = std::env::temp_dir().join(format!("kestrel-icons-{}", std::process::id()));
        let file = d.join("hicolor/22x22/apps/app.Tray.png");
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, b"png").unwrap();
        // A folder of themes, and the theme folder itself.
        assert_eq!(super::lookup_in(&d, "app.Tray"), Some(file.clone()));
        assert_eq!(super::lookup_in(&d.join("hicolor"), "app.Tray"), Some(file));
        // Flat.
        std::fs::write(d.join("flat.svg"), b"svg").unwrap();
        assert_eq!(super::lookup_in(&d, "flat"), Some(d.join("flat.svg")));
        assert_eq!(super::lookup_in(&d, "missing"), None);
        let _ = std::fs::remove_dir_all(&d);
    }
}
