//! Reading folders: their items, sorted and searched, the app's file types applied.

use super::*;

pub(super) fn last_folder(app: &str) -> Option<PathBuf> {
    crate::state::get(|s| {
        if app.is_empty() {
            s.files.last_folder.clone()
        } else {
            s.files.last_by_app.get(app).cloned()
        }
    })
    .map(PathBuf::from)
}

pub(super) fn item(path: PathBuf, rel: Option<String>) -> Option<Item> {
    // A link is what it points to; a link to nothing is still listed, as itself (it vanished
    // from the list, unsaid).
    let meta = std::fs::metadata(&path)
        .or_else(|_| std::fs::symlink_metadata(&path))
        .ok()?;
    let name = path.file_name()?.to_string_lossy().into_owned();
    let mime = (!meta.is_dir())
        .then(|| crate::services::open::type_by_name(&name))
        .flatten();
    Some(Item {
        low: name.to_lowercase(),
        group: Group::Here,
        name,
        mime,
        dir: meta.is_dir(),
        size: meta.len(),
        modified: meta.modified().ok(),
        path,
        rel,
    })
}

/// Folders before files when sorted by name (as every file manager does); by date or size
/// they mix in, so the newest download is at the top even with folders around it. Names
/// compare like people count: "Shot 2" before "Shot 10".
pub(super) fn sort(items: &mut [Item], s: Sort) {
    use std::cmp::Ordering;
    items.sort_by(|a, b| {
        let by_name = || natural(&a.name, &b.name);
        let o = match s.by {
            By::Name => {
                let o = by_name();
                return b.dir.cmp(&a.dir).then(if s.desc { o.reverse() } else { o });
            }
            By::Modified => a.modified.cmp(&b.modified),
            // Folders have no size of their own: after the files.
            By::Size => match (a.dir, b.dir) {
                (false, true) => return Ordering::Less,
                (true, false) => return Ordering::Greater,
                (true, true) => return by_name(),
                _ => a.size.cmp(&b.size),
            },
        };
        (if s.desc { o.reverse() } else { o }).then_with(by_name)
    });
}

/// Case-insensitive, with runs of digits compared as numbers.
pub(super) fn natural(a: &str, b: &str) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let (a, b) = (a.to_lowercase(), b.to_lowercase());
    let (mut x, mut y) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (x.peek().copied(), y.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(c), Some(d)) if c.is_ascii_digit() && d.is_ascii_digit() => {
                let mut n = String::new();
                while let Some(c) = x.next_if(char::is_ascii_digit) {
                    n.push(c);
                }
                let mut m = String::new();
                while let Some(c) = y.next_if(char::is_ascii_digit) {
                    m.push(c);
                }
                let (n, m) = (n.trim_start_matches('0'), m.trim_start_matches('0'));
                let o = n.len().cmp(&m.len()).then_with(|| n.cmp(m));
                if o != Ordering::Equal {
                    return o;
                }
            }
            (Some(c), Some(d)) => {
                if c != d {
                    return c.cmp(&d);
                }
                x.next();
                y.next();
            }
        }
    }
}

/// What is in `dir`, sorted by `s`, or why it cannot be read: a read and a stat per entry,
/// slow on a big folder, a cold disk or a network drive. Blocking: for a background thread.
pub(super) fn read(dir: &Path, hidden: bool, s: Sort) -> Read {
    let rd = std::fs::read_dir(dir).map_err(|e| unreadable(&e))?;
    let mut listing: Vec<Item> = rd
        .flatten()
        .filter(|e| hidden || !e.file_name().to_string_lossy().starts_with('.'))
        .filter_map(|e| item(e.path(), None))
        .collect();
    sort(&mut listing, s);
    Ok(listing)
}

/// Why a folder could not be read, in words.
fn unreadable(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::PermissionDenied => {
            "You don’t have permission to open this folder".into()
        }
        std::io::ErrorKind::NotFound => "This folder is no longer there".into(),
        _ => format!("This folder can’t be read: {e}"),
    }
}

/// Why something could not be made or saved, in words.
pub(super) fn cannot(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::AlreadyExists => "already exists here".into(),
        std::io::ErrorKind::PermissionDenied => "you can’t write in this folder".into(),
        _ => e.to_string(),
    }
}

/// Goes to `dir` at once (its path, its sort, a new list) and reads what is in it off the UI
/// thread (`Message::Listed`), as GTK's and macOS's pickers do; the rows shown stay until
/// then, so no empty list flashes.
pub(super) fn load(st: &mut State, dir: PathBuf) -> Task<Message> {
    enter(st, dir);
    st.reading += 1;
    let (token, dir, hidden, sort) = (st.reading, st.dir.clone(), st.hidden, st.sort);
    reading_dir(
        move || read(&dir, hidden, sort),
        move |items| Message::Listed(token, items),
    )
}

/// `dir` is the folder shown: everything but its items (`listed`).
pub(super) fn enter(st: &mut State, dir: PathBuf) {
    st.sort = sort_for(&dir);
    st.dir = dir;
    set_items(st, st.listing.clone());
    st.mode = Mode::Folder;
    st.query.clear();
    new_list(st);
    st.click = None;
    st.shut(|r| matches!(r, Route::NewFolder(_)));
    // Arrived: the path bar shows where.
    st.shut(|r| *r == Route::Path);
}

/// The folder's items are in (read for `enter`): its list, and what is shown of it.
pub(super) fn listed(st: &mut State, read: Read) {
    let (items, why) = match read {
        Ok(v) => (v, None),
        Err(why) => (Vec::new(), Some(why)),
    };
    st.unreadable = why;
    st.listing = items;
    st.listing_of = st.dir.clone();
    match st.mode {
        Mode::Folder => set_items(st, st.listing.clone()),
        // Typed while it was read: found again, with this folder's own now.
        Mode::Search => {
            find(st);
            return;
        }
        Mode::Path | Mode::Recent => return,
    }
    new_list(st);
}

/// The rows shown are `items` now (the one place they change), the visible ones worked out
/// with them (`State::visible`).
pub(super) fn set_items(st: &mut State, items: Vec<Item>) {
    st.items = items;
    refresh_visible(st);
}

/// `State::visible` worked out again: after the rows or the app's file type changed.
pub(super) fn refresh_visible(st: &mut State) {
    let v: Vec<usize> = st
        .items
        .iter()
        .enumerate()
        .filter(|(_, it)| passes(st, it))
        .map(|(i, _)| i)
        .collect();
    st.visible = v;
}

/// The words typed (not a path), found: this folder's matches first, then the files used
/// lately, then anything in home, each group best first (`services::search::rank_by`: the
/// whole name, then its start, then a word's start; the usual folders, then what changed
/// lately). All in memory, in the same frame as the key: the folder's group never waits for
/// the others, so what Enter takes never moves (a walk per key, as before, merged results in
/// late and re-sorted them under Enter). The first row is the keys' place.
pub(super) fn find(st: &mut State) {
    use crate::services::search::{rank, rank_by};
    let q = st.query.trim().to_string();
    let now = SystemTime::now();
    let keep = st
        .selected
        .and_then(|i| st.items.get(i))
        .map(|i| i.path.clone());
    let mut seen: std::collections::HashSet<PathBuf> = std::collections::HashSet::new();
    let mut out: Vec<Item> = rank_by(
        &st.listing,
        |i| (i.path.as_path(), i.low.as_str(), i.modified),
        &q,
        now,
        usize::MAX,
    )
    .into_iter()
    .cloned()
    .collect();
    seen.extend(out.iter().map(|i| i.path.clone()));
    for it in rank_by(
        &st.recent_pool,
        |i| (i.path.as_path(), i.low.as_str(), i.modified),
        &q,
        now,
        FOUND_RECENT,
    ) {
        if seen.insert(it.path.clone()) {
            out.push(Item {
                group: Group::Recent,
                ..it.clone()
            });
        }
    }
    if let Some(home) = st.home.clone() {
        let hidden = st.hidden;
        let mut added = 0;
        for l in rank(&home, &q, now, FOUND_HOME + seen.len()) {
            if added == FOUND_HOME {
                break;
            }
            // Already shown (this folder's, or used lately).
            if !seen.insert(l.path.clone()) {
                continue;
            }
            let Some(name) = l.path.file_name().map(|n| n.to_string_lossy().into_owned()) else {
                continue;
            };
            if !hidden && name.starts_with('.') {
                continue;
            }
            out.push(Item {
                mime: crate::services::open::type_by_name(&name),
                low: l.name.clone(),
                name,
                group: Group::Home,
                dir: false,
                size: l.size,
                modified: l.modified,
                rel: l.path.parent().map(super::view::pretty),
                path: l.path.clone(),
            });
            added += 1;
        }
    }
    set_items(st, out);
    st.mode = Mode::Search;
    // The row the keys were on stays theirs while it is still found; else the best.
    st.selected = keep
        .and_then(|p| st.items.iter().position(|i| i.path == p))
        .or_else(|| st.visible.first().copied());
}

/// The most results of a search from the files used lately, and from home.
const FOUND_RECENT: usize = 20;
const FOUND_HOME: usize = 60;

/// The folder shown read again (it changed on disk), everything else kept: what was selected
/// and picked (those still there), where the list is, the search or path typed.
pub(super) fn refresh(st: &mut State) -> Task<Message> {
    st.reading += 1;
    let (token, dir, hidden, sort) = (st.reading, st.dir.clone(), st.hidden, st.sort);
    reading_dir(
        move || read(&dir, hidden, sort),
        move |items| Message::Refreshed(token, items),
    )
}

/// `refresh`'s read is in.
pub(super) fn refreshed(st: &mut State, read: Read) {
    let keep = st
        .selected
        .and_then(|i| st.items.get(i))
        .map(|i| i.path.clone());
    let (pos, picked, anchor) = (st.pos, st.picked.clone(), st.anchor.clone());
    let (look, list_keys) = (st.look().is_some(), st.list_keys);
    match st.mode {
        Mode::Folder | Mode::Search => listed(st, read),
        // A typed path's list is its own, recent files are not this folder's.
        Mode::Path | Mode::Recent => {
            st.unreadable = read.as_ref().err().cloned();
            st.listing = read.unwrap_or_default();
            return;
        }
    }
    st.selected = keep.and_then(|p| st.items.iter().position(|i| i.path == p));
    st.picked = picked
        .into_iter()
        .filter(|p| st.items.iter().any(|i| i.path == *p))
        .collect();
    st.anchor = anchor.filter(|p| st.items.iter().any(|i| i.path == *p));
    st.list_keys = list_keys;
    // Where it was, as far as the list still reaches.
    let max = max_pos(st);
    st.pos = pos.min(max);
    // Quick Look stays on a file still there.
    if look && st.selected.is_none() {
        st.look_away();
    }
}

/// How far the list scrolls, in pixels: its content (headings and a new folder's row counted)
/// past the list's height.
pub(super) fn max_pos(st: &State) -> f32 {
    (content_h(st) - LIST_H).max(0.0)
}

/// A different list is shown (a folder, recent files, a search, another filter): nothing in it
/// is selected or picked yet, and it starts at its top. The one place a list starts, so no
/// choice made in one list is carried into another (a file picked in one folder was sent
/// with the next one's).
pub(super) fn new_list(st: &mut State) {
    st.selected = None;
    // Nothing selected: nothing to look at.
    st.look_away();
    st.picked.clear();
    st.anchor = None;
    st.pos = 0.0;
}

/// Goes to `dir`, remembering where it came from (Back).
pub(super) fn go(st: &mut State, dir: PathBuf) -> Task<Message> {
    if dir != st.dir && !st.dir.as_os_str().is_empty() {
        st.back.push(st.dir.clone());
        st.forward.clear();
    }
    load(st, dir)
}

/// `~/x` and `/x` as a path.
pub(super) fn expand(p: &str) -> PathBuf {
    match p.strip_prefix('~') {
        Some(rest) => home().join(rest.trim_start_matches('/')),
        None => PathBuf::from(p),
    }
}

/// A path in the form another app hands it over, as the plain path: a `file://` URI (what file
/// managers and browsers copy; percent-encoded, `file://localhost/` too) or a path in quotes
/// (a shell's quoting, Windows' "Copy as path"). `None`: `q` is not one of those (a plain path,
/// a name, a search), taken as it is.
pub(super) fn plain_path(q: &str) -> Option<String> {
    let t = q.trim();
    let bare = ['\'', '"']
        .into_iter()
        .find_map(|c| t.strip_prefix(c)?.strip_suffix(c))
        .unwrap_or(t);
    if let Some(rest) = bare.strip_prefix("file://") {
        let rest = rest.strip_prefix("localhost").unwrap_or(rest);
        return rest.starts_with('/').then(|| decode(rest));
    }
    (bare.len() < t.len() && (bare.starts_with('/') || bare.starts_with('~')))
        .then(|| bare.to_string())
}

/// What is typed in the path bar as a whole path: `/…` and `~/…` as they are, anything else in
/// the folder shown (`Documents/Notes`, as Files' location field takes it).
pub(super) fn typed_path(dir: &Path, q: &str) -> String {
    if q.starts_with('/') || q.starts_with('~') {
        q.to_string()
    } else {
        format!("{}/{q}", dir.display())
    }
}

/// A typed path's folder and what its last part starts with.
pub(super) fn split_typed(q: &str) -> (PathBuf, String) {
    let full = expand(q.trim());
    if q.ends_with('/') {
        return (full, String::new());
    }
    let prefix = full
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let dir = full
        .parent()
        .map_or_else(|| PathBuf::from("/"), Path::to_path_buf);
    (dir, prefix)
}

/// Whether `name` in a typed path's folder is one of its completions (`completions`).
pub(super) fn completes(name: &str, low_prefix: &str, hidden: bool) -> bool {
    let n = name.to_lowercase();
    n.starts_with(low_prefix) && (hidden || low_prefix.starts_with('.') || !n.starts_with('.'))
}

/// What is on disk at a typed path, looked at with its completions (the view and the confirm
/// button read this, never the disk: a stat per frame froze the shell on a dead mount).
#[derive(Clone, Debug, Default)]
pub struct Probe {
    /// The path itself is there, and is a folder.
    pub exists: bool,
    pub dir: bool,
    /// Its folder is there (a name typed to save as).
    pub parent_dir: bool,
    /// The nearest folder up from the typed one that is there (the path bar's crumbs).
    pub nearest: Option<PathBuf>,
}

/// A typed path's completions (or why its folder can't be read) and what is there.
pub(super) type Completed = (Result<Vec<Item>, String>, Probe);

/// The entries of a typed path's folder that start like it, or why the folder can't be read
/// (an error read as an empty list said "Nothing in root starts with …" for `/root/`), and
/// what is at the path. Blocking: for a background thread.
pub(super) fn completions(q: &str, hidden: bool) -> Completed {
    let (dir, prefix) = split_typed(q);
    let low = prefix.to_lowercase();
    let full = expand(q.trim());
    let probe = Probe {
        exists: full.exists(),
        dir: full.is_dir(),
        parent_dir: full.parent().is_some_and(Path::is_dir),
        nearest: dir.ancestors().find(|p| p.is_dir()).map(Path::to_path_buf),
    };
    let items = match std::fs::read_dir(&dir) {
        Ok(rd) => {
            let mut v: Vec<Item> = rd
                .flatten()
                .filter(|e| completes(&e.file_name().to_string_lossy(), &low, hidden))
                .filter_map(|e| item(e.path(), None))
                .collect();
            sort(&mut v, sort_for(&dir));
            v.truncate(200);
            Ok(v)
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            Err(format!("No folder {}", super::view::pretty(&dir)))
        }
        Err(e) => Err(unreadable(&e)),
    };
    (items, probe)
}

/// Files opened lately: the desktop's recently-used list, newest first, those still there.
/// Blocking (the list can be large, and each file is looked at): for a background thread.
pub(super) fn recent() -> Vec<Item> {
    let mut out: Vec<Item> = crate::services::recent::files()
        .into_iter()
        .filter_map(|path| {
            let rel = path
                .parent()
                .map(|d| d.strip_prefix(home()).unwrap_or(d).display().to_string());
            item(path, rel)
        })
        .collect();
    out.sort_by_key(|i| std::cmp::Reverse(i.modified));
    out.truncate(80);
    out
}

/// `%20` and friends back to bytes.
pub(super) fn decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let Some(v) = s
                .get(i + 1..i + 3)
                .and_then(|h| u8::from_str_radix(h, 16).ok())
        {
            out.push(v);
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A blocking read's items as a message, on a background thread; or why the job failed (a
/// panic in it read as an empty list).
pub(super) fn reading(
    what: &'static str,
    read: impl FnOnce() -> Vec<Item> + Send + 'static,
    then: impl FnOnce(Result<Vec<Item>, String>) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(super::super::blocking(what, read), then)
}

/// A folder's read (`read`) as a message, on a background thread.
fn reading_dir(
    read: impl FnOnce() -> Read + Send + 'static,
    then: impl FnOnce(Read) -> Message + Send + 'static,
) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(read)
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
        },
        then,
    )
}

/// A shell pattern (`*`, `?`, and `[…]` classes with ranges and `!`/`^`), any case. Classes
/// matter: Chromium sends every extension as one (`*.[jJ][pP][gG]`), and without them its
/// "*.jpg" filter showed a folder of pictures as empty.
pub(super) fn glob(pattern: &str, name: &str) -> bool {
    /// The class at the start of `p` (just past its `[`): whether `c` is in it, and its
    /// length up to and including the `]`. `None`: no closing `]`, so `[` is a plain character.
    fn class(p: &[char], c: char) -> Option<(bool, usize)> {
        let not = matches!(p.first(), Some('!' | '^'));
        let mut i = usize::from(not);
        let mut hit = false;
        let mut first = true;
        loop {
            let a = *p.get(i)?;
            if a == ']' && !first {
                return Some((hit != not, i + 1));
            }
            first = false;
            if p.get(i + 1) == Some(&'-') && p.get(i + 2).is_some_and(|&b| b != ']') {
                let b = p[i + 2];
                let lc = c.to_ascii_lowercase();
                hit |= (a.to_ascii_lowercase()..=b.to_ascii_lowercase()).contains(&lc)
                    || (a.to_ascii_uppercase()..=b.to_ascii_uppercase())
                        .contains(&c.to_ascii_uppercase());
                i += 3;
            } else {
                hit |= a.eq_ignore_ascii_case(&c);
                i += 1;
            }
        }
    }
    fn m(p: &[char], n: &[char]) -> bool {
        match (p.first(), n.first()) {
            (None, None) => true,
            (Some('*'), _) => m(&p[1..], n) || (!n.is_empty() && m(p, &n[1..])),
            (Some('?'), Some(_)) => m(&p[1..], &n[1..]),
            (Some('['), Some(&b)) => match class(&p[1..], b) {
                Some((hit, len)) => hit && m(&p[1 + len..], &n[1..]),
                None => b == '[' && m(&p[1..], &n[1..]),
            },
            (Some(a), Some(b)) => a.eq_ignore_ascii_case(b) && m(&p[1..], &n[1..]),
            _ => false,
        }
    }
    let p: Vec<char> = pattern.chars().collect();
    let n: Vec<char> = name.chars().collect();
    m(&p, &n)
}

/// Whether the app's current filter lets this item through (folders always).
pub(super) fn passes(st: &State, it: &Item) -> bool {
    if it.dir {
        return true;
    }
    // Choosing a folder: its files show (greyed, not choosable), so you see what it holds.
    if st.req.as_ref().is_some_and(|r| r.directory) {
        return true;
    }
    // Past the app's own filters: "All files".
    let Some(f) = st.req.as_ref().and_then(|r| r.filters.get(st.filter)) else {
        return true;
    };
    // An app's own "All files" lets everything through, files without an extension too
    // (Chromium's is "*.*", which "Makefile" never matched).
    if catch_all(f) {
        return true;
    }
    // As GTK's chooser: a name pattern (any case: "*.PNG" is a .png), or the file's type is
    // one of the filter's (its parents and families count: a .rs file is text/plain).
    f.globs.iter().any(|g| glob(g, &it.low))
        || it
            .mime
            .as_deref()
            .is_some_and(|t| f.mimes.iter().any(|m| crate::services::open::is_a(t, m)))
}

/// Whether a filter lets everything through: "*", "*.*", any type, or named so ("All Files",
/// as Chromium sends it beside its own: kestrel added a second "All files", 2026-12-03).
fn catch_all(f: &crate::services::filechooser::Filter) -> bool {
    f.globs.iter().any(|g| g == "*" || g == "*.*")
        || f.mimes
            .iter()
            .any(|m| m == "*/*" || m == "application/octet-stream")
        || f.name.trim().eq_ignore_ascii_case("all files")
}

/// Whether one of the app's filters already lets everything through (no "All files" added).
pub(super) fn has_catch_all(r: &Request) -> bool {
    r.filters.iter().any(catch_all)
}

/// A filter's name as shown: the app's, unless it says nothing about the files (Chromium's
/// "Custom Files" for a page's accepted types): then what it lets through, "PNG, JPG and WEBP"
/// or "Images", as macOS lists an upload's types.
fn filter_name(f: &crate::services::filechooser::Filter) -> String {
    let name = f.name.trim();
    let vague = name.is_empty() || name.eq_ignore_ascii_case("custom files");
    if !vague {
        return name.to_string();
    }
    let mut exts: Vec<String> = f
        .globs
        .iter()
        .filter_map(|g| g.strip_prefix("*."))
        .filter(|e| !e.is_empty() && !e.contains(['*', '?', '[']))
        .map(str::to_uppercase)
        .collect();
    exts.dedup();
    let families: Vec<&str> = f
        .mimes
        .iter()
        .filter_map(|m| m.strip_suffix("/*"))
        .map(|fam| match fam {
            "image" => "Images",
            "video" => "Videos",
            "audio" => "Sound",
            "text" => "Text",
            _ => "Documents",
        })
        .collect();
    match (exts.len(), families.first()) {
        (0, Some(fam)) => (*fam).to_string(),
        (0, None) => "Files of this type".into(),
        (1, _) => format!("{} files", exts[0]),
        (n, _) if n <= 4 => format!("{} and {}", exts[..n - 1].join(", "), exts[n - 1]),
        _ => format!("{}, {} and others", exts[0], exts[1]),
    }
}

/// The file type choices: the app's, then "All files" unless one of them already is.
pub(super) fn filter_names(r: &Request) -> Vec<String> {
    let mut v: Vec<String> = r.filters.iter().map(filter_name).collect();
    if !v.is_empty() && !has_catch_all(r) {
        v.push("All files".into());
    }
    v
}

/// The rows shown that the app's file type lets through (`State::visible`).
pub(super) fn shown(st: &State) -> Vec<usize> {
    st.visible.clone()
}

/// Where saving puts the file: the name typed, in the folder shown; a path typed in the name
/// (`~/Notes/a.txt`, `/tmp/a`, `Drafts/a.txt`) is followed, as GTK's and macOS's name fields
/// do.
pub(super) fn target(st: &State) -> Option<PathBuf> {
    let n = st.name.trim();
    if n.is_empty() || n.ends_with('/') {
        return None;
    }
    let p = if n.starts_with('/') || n.starts_with('~') {
        expand(n)
    } else {
        st.dir.join(n)
    };
    p.file_name()?;
    Some(p)
}

/// Where a name's extension starts (in characters), as GTK and macOS select it: before the
/// last dot, and before `.tar` of a `.tar.gz`; a name that is all extension (`.bashrc`) or has
/// none is selected whole.
pub(super) fn stem_len(name: &str) -> usize {
    let Some(dot) = name.rfind('.').filter(|&d| d > 0) else {
        return name.chars().count();
    };
    let stem = &name[..dot];
    let cut = match stem.strip_suffix(".tar") {
        Some(s) if !s.is_empty() => s.len(),
        _ => dot,
    };
    name[..cut].chars().count()
}

/// The extension a filter's first plain pattern names (`*.pdf`, Chromium's `*.[hH][tT][mM]`),
/// lower case.
pub(super) fn filter_ext(f: &filechooser::Filter) -> Option<String> {
    f.globs.iter().find_map(|g| {
        let rest = g.strip_prefix("*.")?;
        let mut out = String::new();
        let mut c = rest.chars();
        while let Some(ch) = c.next() {
            match ch {
                // A class of one letter in its cases: that letter.
                '[' => {
                    let class: String = c.by_ref().take_while(|&x| x != ']').collect();
                    let mut letters = class.chars().map(|x| x.to_ascii_lowercase());
                    let first = letters.next()?;
                    if !letters.all(|x| x == first) || !first.is_ascii_alphanumeric() {
                        return None;
                    }
                    out.push(first);
                }
                '*' | '?' | ']' => return None,
                ch => out.push(ch.to_ascii_lowercase()),
            }
        }
        (!out.is_empty()).then_some(out)
    })
}

/// Saving, another file type chosen: the name's extension becomes the type's, as macOS's
/// format menu does (`page.html` under "Webpage, Single File" is `page.mhtml`). A name the new
/// type already takes, a name without an extension, or a type without one stays as it is.
pub(super) fn retype(name: &str, to: &filechooser::Filter) -> Option<String> {
    let ext = filter_ext(to)?;
    let dot = name.rfind('.').filter(|&d| d > 0)?;
    let lower = name.to_lowercase();
    if to.globs.iter().any(|g| glob(&g.to_lowercase(), &lower)) {
        return None;
    }
    Some(format!("{}.{ext}", &name[..dot]))
}
