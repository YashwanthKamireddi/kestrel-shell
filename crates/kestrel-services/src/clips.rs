//! Clipboard history, kept by kestrel itself: every copy the clipboard watcher sees
//! (crate::clipboard) is recorded here as it happens (no `wl-paste --watch`, `cliphist` or
//! `wl-copy` processes). Kept until deleted by hand (the clipboard panel, Settings), as this
//! history was set up under cliphist (`max-items 1000000`); a copy of something already kept
//! moves it to the top; nothing a password manager marks secret is kept; text and images.
//!
//! Each entry's content is a file in `$XDG_DATA_HOME/kestrel/clipboard`, with `index.json`
//! listing them newest first; both are written whole and renamed in, and both are sealed with
//! the history key (`vault`: one-time codes pass through here, and the disk is readable from
//! the other system on this machine). Until the keyring gives the key, the history is kept in
//! memory only and nothing is written; once it does, what is on disk is read and what was
//! copied meanwhile is added to it and written ([`unlocked`]). Files from before the history
//! was sealed are sealed then, the plaintext replaced.

use crate::vault::{self, Key, Opened};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A ceiling, not a policy: entries are kept until deleted by hand (the same ceiling the
/// history had under cliphist).
pub const MAX: usize = 1_000_000;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub id: u64,
    /// The type it was copied as (`text/plain;charset=utf-8`, `image/png`…).
    pub mime: String,
    /// When it was (last) copied, seconds since 1970.
    pub time: u64,
    /// Text: its start, whitespace collapsed. Images: empty.
    pub preview: String,
    /// Images: width and height.
    #[serde(default)]
    pub size: Option<(u32, u32)>,
    pub bytes: u64,
    /// The content's digest (how a copy of something already kept is found).
    pub hash: u64,
    /// The window it was (last) copied in, as the compositor named the one in front then
    /// (macOS's Paste and Universal Clipboard keep the source app). None from before it was
    /// kept, or when no window was in front.
    #[serde(default)]
    pub source: Option<Origin>,
}

/// Where a copy was made: the window in front's app (its class) and the window itself.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Origin {
    pub class: String,
    pub address: String,
}

impl Origin {
    /// The window in front now, asked of Hyprland. Blocking (one request on its socket): the
    /// clipboard watcher's thread asks as it reads a copy.
    pub fn front() -> Option<Origin> {
        let answer = crate::hyprland::request_blocking("j/activewindow").ok()?;
        let v: serde_json::Value = serde_json::from_str(&answer).ok()?;
        let class = v.get("class")?.as_str()?.to_string();
        let address = v.get("address")?.as_str()?.to_string();
        (!class.is_empty()).then_some(Origin { class, address })
    }
}

impl Entry {
    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }
}

#[derive(Default, Serialize, Deserialize)]
struct Index {
    next: u64,
    /// Newest first.
    entries: Vec<Entry>,
    /// Kept on top and never dropped or cleared, in the order they were pinned.
    #[serde(default)]
    pinned: Vec<u64>,
    /// Entries deleted by hand and not yet let go (`set_aside`): out of the list, their content
    /// kept until the delete is undone (`put_back`) or can no longer be (`let_go`). Written
    /// with the index, so what a crash or restart left set aside is let go as it is read
    /// (`load`): the undo that could have put it back went with the shell.
    #[serde(default)]
    aside: Vec<Aside>,
    /// index.json was there and could not be read: nothing is saved over it, nor over the
    /// content files beside it (an empty history saved over a file that did not parse lost
    /// every entry and pin: QA 2026-12-05). What is copied meanwhile is kept in memory.
    #[serde(skip)]
    unreadable: Option<String>,
    /// The folder it is kept in.
    #[serde(skip)]
    dir: PathBuf,
    /// The history key; None until the keyring gives it (kept in memory only meanwhile).
    #[serde(skip)]
    key: Option<Key>,
    /// The contents of entries not written (no key yet, or the index unreadable), by id.
    #[serde(skip)]
    held: HashMap<u64, Vec<u8>>,
    /// Cleared while there was no key: what is on disk is cleared too once it is read.
    #[serde(skip)]
    cleared: bool,
    /// The set-aside batch that cleared while there was no key (`cleared`): put back, the
    /// history on disk is not cleared after all.
    #[serde(skip)]
    cleared_by: Option<u64>,
}

/// An entry set aside by a delete (`Index::aside`): which delete (its batch, the caller's
/// number for it), the entry, and where it was in the list and among the pins.
#[derive(Clone, Serialize, Deserialize)]
struct Aside {
    batch: u64,
    entry: Entry,
    at: usize,
    #[serde(default)]
    pin: Option<usize>,
}

/// What a delete sets aside (`set_aside`).
#[derive(Clone, Debug, PartialEq)]
pub enum Delete {
    /// These entries (one, or the rows marked in Command), pinned or not.
    These(Vec<u64>),
    /// Everything but the pinned entries.
    Unpinned,
}

static STORE: Mutex<Option<Index>> = Mutex::new(None);

fn dir() -> PathBuf {
    crate::xdg::data_home().join("kestrel").join("clipboard")
}

/// This history's own name, from where it is kept: what is made of it elsewhere (its
/// pictures' thumbnails in /run) is kept apart from another history's. Two kestrels with
/// their own homes (the desktop's and the test rig's) share one `$XDG_RUNTIME_DIR`, and each
/// took the other's thumbnails for those of entries deleted and removed them.
pub fn identity() -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    dir().hash(&mut h);
    h.finish()
}

fn now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// A content file read and opened: its content, sealed or from before; None when it can't be
/// read or does not open (said).
fn read_file(key: &Key, file: &Path) -> Option<Opened> {
    let b = std::fs::read(file)
        .inspect_err(|e| log::error!("clipboard history: {}: {e}", file.display()))
        .ok()?;
    vault::open(key, b)
        .inspect_err(|why| log::error!("clipboard history: {}: {why}", file.display()))
        .ok()
}

impl Index {
    /// The history in memory only, until the keyring gives the key.
    fn waiting(dir: PathBuf) -> Self {
        Index {
            dir,
            ..Index::default()
        }
    }

    /// The history kept in `dir`, opened with `key`. Plaintext from before is sealed now
    /// (each content file, then the index), the plaintext replaced.
    fn load(dir: PathBuf, key: Key) -> Self {
        let file = dir.join("index.json");
        let broken = |why: String| {
            log::error!(
                "clipboard history: {}: {why}; left as it is",
                file.display()
            );
            Index {
                unreadable: Some(why),
                dir: dir.clone(),
                key: Some(key.clone()),
                ..Index::default()
            }
        };
        let (json, plain) = match std::fs::read(&file).map(|b| vault::open(&key, b)) {
            Ok(Ok(Opened::Sealed(j))) => (j, false),
            Ok(Ok(Opened::Plain(j))) => (j, true),
            Ok(Err(why)) => return broken(why),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                return Index {
                    dir,
                    key: Some(key),
                    ..Index::default()
                };
            }
            Err(e) => return broken(e.to_string()),
        };
        let mut ix: Index = match serde_json::from_slice(&json) {
            Ok(ix) => ix,
            Err(e) => return broken(e.to_string()),
        };
        ix.dir = dir;
        ix.key = Some(key);
        if plain {
            ix.seal_plaintext();
        }
        // Set aside by a shell that is gone: no undo can put it back any more.
        if !ix.aside.is_empty() {
            for a in std::mem::take(&mut ix.aside) {
                ix.drop_content(a.entry.id);
            }
            ix.save();
        }
        ix
    }

    /// Seals the content files and the index written before the history was sealed. The
    /// index last: a crash in between finds it still plain and seals what is left.
    fn seal_plaintext(&self) {
        let Some(key) = self.writable() else { return };
        let mut sealed = 0;
        for e in &self.entries {
            let file = self.dir.join(e.id.to_string());
            if let Some(Opened::Plain(d)) = read_file(key, &file) {
                match vault::seal(key, &d)
                    .and_then(|s| crate::files::write_atomic(&file, &s).map_err(|e| e.to_string()))
                {
                    Ok(()) => sealed += 1,
                    Err(e) => {
                        log::error!("clipboard history: {} not sealed: {e}", file.display());
                    }
                }
            }
        }
        self.save();
        log::info!("clipboard history: sealed with the history key ({sealed} entries from before)");
    }

    /// The key to write with, when anything may be written: the key is here and the index on
    /// disk is not one that could not be read.
    fn writable(&self) -> Option<&Key> {
        self.key.as_ref().filter(|_| self.unreadable.is_none())
    }

    fn save(&self) {
        if let Some(why) = &self.unreadable {
            log::error!("clipboard history: not saved, index.json is unreadable ({why})");
            return;
        }
        // No key yet: kept in memory only (said where the key was not given).
        let Some(key) = &self.key else { return };
        let r = serde_json::to_vec(self)
            .map_err(|e| e.to_string())
            .and_then(|json| vault::seal(key, &json))
            .and_then(|sealed| {
                crate::files::write_atomic(&self.dir.join("index.json"), &sealed)
                    .map_err(|e| e.to_string())
            });
        if let Err(e) = r {
            log::warn!("clipboard history: {e}");
        }
    }

    /// Keeps an entry's content: sealed in its file, or in memory while nothing may be written.
    fn put(&mut self, id: u64, data: &[u8]) -> Result<(), String> {
        let Some(key) = self.writable() else {
            self.held.insert(id, data.to_vec());
            return Ok(());
        };
        let sealed = vault::seal(key, data)?;
        crate::files::write_atomic(&self.dir.join(id.to_string()), &sealed)
            .map_err(|e| e.to_string())
    }

    /// Forgets an entry's content. While nothing may be written the ids are memory's own, and
    /// a file of the same number is another history's: it is not touched.
    fn drop_content(&mut self, id: u64) {
        if self.held.remove(&id).is_none() && self.writable().is_some() {
            let _ = std::fs::remove_file(self.dir.join(id.to_string()));
        }
    }

    /// Where an entry's content is: in memory, or its file (with the key to open it).
    fn source(&self, id: u64) -> Option<Source> {
        if let Some(d) = self.held.get(&id) {
            return Some(Source::Held(d.clone()));
        }
        let key = self.writable()?;
        Some(Source::File(key.clone(), self.dir.join(id.to_string())))
    }

    /// Records a copy made at `time` in `source` (not saved). Returns the entry.
    fn insert(
        &mut self,
        mime: &str,
        data: &[u8],
        size: Option<(u32, u32)>,
        time: u64,
        source: Option<Origin>,
    ) -> Option<Entry> {
        let is_image = mime.starts_with("image/");
        let preview = if is_image {
            String::new()
        } else {
            preview_of(data)
        };
        if data.is_empty() || (!is_image && preview.is_empty()) {
            return None;
        }
        let hash = digest(mime, data);
        // Copied again: to the top, as it is, from where it was copied this time.
        if let Some(i) = self.entries.iter().position(|e| e.hash == hash) {
            let mut e = self.entries.remove(i);
            if time >= e.time && source.is_some() {
                e.source = source;
            }
            e.time = e.time.max(time);
            self.entries.insert(0, e.clone());
            return Some(e);
        }
        let id = self.next.max(1);
        self.next = id + 1;
        if let Err(e) = self.put(id, data) {
            log::warn!("clipboard history: {e}");
            return None;
        }
        let e = Entry {
            id,
            mime: mime.to_string(),
            time,
            preview,
            size,
            bytes: data.len() as u64,
            hash,
            source,
        };
        self.entries.insert(0, e.clone());
        // Room made from the oldest that are not pinned.
        while self.entries.len() > MAX {
            let pinned = &self.pinned;
            let Some(i) = self.entries.iter().rposition(|e| !pinned.contains(&e.id)) else {
                break;
            };
            let gone = self.entries.remove(i);
            self.drop_content(gone.id);
        }
        Some(e)
    }

    fn set_pinned(&mut self, id: u64, on: bool) {
        self.pinned.retain(|p| *p != id);
        if on && self.entries.iter().any(|e| e.id == id) {
            self.pinned.push(id);
        }
    }

    /// Takes what `d` deletes out of the list, its content kept (`aside`) under `batch`.
    fn set_aside(&mut self, batch: u64, d: &Delete) {
        let gone: Vec<(usize, u64)> = self
            .entries
            .iter()
            .enumerate()
            .filter(|(_, e)| match d {
                Delete::These(ids) => ids.contains(&e.id),
                Delete::Unpinned => !self.pinned.contains(&e.id),
            })
            .map(|(at, e)| (at, e.id))
            .collect();
        // From the end, so each place is the one it had in the list as it was.
        for &(at, id) in gone.iter().rev() {
            let entry = self.entries.remove(at);
            let pin = self.pinned.iter().position(|p| *p == id);
            if let Some(p) = pin {
                self.pinned.remove(p);
            }
            self.aside.push(Aside {
                batch,
                entry,
                at,
                pin,
            });
        }
        if *d == Delete::Unpinned && self.key.is_none() && !self.cleared {
            self.cleared = true;
            self.cleared_by = Some(batch);
        }
    }

    /// The entries `batch` set aside back where they were (the delete undone); one copied
    /// again since is kept as it is now, and its set-aside content let go. How many came back.
    fn put_back(&mut self, batch: u64) -> usize {
        let (mut back, keep): (Vec<Aside>, Vec<Aside>) = std::mem::take(&mut self.aside)
            .into_iter()
            .partition(|a| a.batch == batch);
        self.aside = keep;
        if self.cleared_by == Some(batch) {
            self.cleared = false;
            self.cleared_by = None;
        }
        // In their old order, so each goes back to the place it had.
        back.sort_by_key(|a| a.at);
        let mut n = 0;
        for a in back {
            if self.entries.iter().any(|e| e.hash == a.entry.hash) {
                self.drop_content(a.entry.id);
                continue;
            }
            let id = a.entry.id;
            self.entries.insert(a.at.min(self.entries.len()), a.entry);
            if let Some(p) = a.pin {
                self.pinned.insert(p.min(self.pinned.len()), id);
            }
            n += 1;
        }
        n
    }

    /// What `batch` set aside is gone for good: its content deleted.
    fn let_go(&mut self, batch: u64) {
        let (gone, keep): (Vec<Aside>, Vec<Aside>) = std::mem::take(&mut self.aside)
            .into_iter()
            .partition(|a| a.batch == batch);
        self.aside = keep;
        if self.cleared_by == Some(batch) {
            self.cleared_by = None;
        }
        for a in gone {
            self.drop_content(a.entry.id);
        }
    }

    /// Forgets everything but the pinned entries.
    fn clear(&mut self) {
        let keep = self.pinned.clone();
        let gone: Vec<u64> = self
            .entries
            .iter()
            .filter(|e| !keep.contains(&e.id))
            .map(|e| e.id)
            .collect();
        for id in gone {
            self.drop_content(id);
        }
        self.entries.retain(|e| keep.contains(&e.id));
        if self.key.is_none() {
            self.cleared = true;
        }
    }

    /// The history on disk (`self`, just read) with what was kept in memory meanwhile
    /// (`waited`) added: cleared if it was cleared, each copy recorded at the time it was made
    /// (oldest first, so the newest ends on top), pins kept. Then written.
    fn merge(mut self, waited: Index) -> Index {
        if waited.cleared {
            self.clear();
        }
        let mut pins = Vec::new();
        for e in waited.entries.iter().rev() {
            let Some(data) = waited.held.get(&e.id) else {
                continue;
            };
            if let Some(new) = self.insert(&e.mime, data, e.size, e.time, e.source.clone())
                && let Some(at) = waited.pinned.iter().position(|p| *p == e.id)
            {
                pins.push((at, new.id));
            }
        }
        pins.sort_unstable();
        for (_, id) in pins {
            self.set_pinned(id, true);
        }
        self.save();
        self
    }
}

/// Where an entry's content is, taken out of the store so its file is read and opened without
/// holding the store.
enum Source {
    Held(Vec<u8>),
    File(Key, PathBuf),
}

impl Source {
    fn read(self) -> Option<Vec<u8>> {
        match self {
            Source::Held(d) => Some(d),
            Source::File(key, file) => read_file(&key, &file).map(Opened::into_inner),
        }
    }
}

/// Runs `f` on the history, loaded on first use (in memory only while there is no key).
fn with<T>(f: impl FnOnce(&mut Index) -> T) -> T {
    let mut g = STORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    let ix = g.get_or_insert_with(|| match vault::key() {
        Some(key) => Index::load(dir(), key),
        None => Index::waiting(dir()),
    });
    f(ix)
}

/// The keyring gave the history key (`vault::set` first): what is on disk is read (sealed now
/// if it was from before), what was copied meanwhile added to it, and all of it written.
/// Blocking: for a background thread.
pub fn unlocked() {
    let Some(key) = vault::key() else { return };
    let mut g = STORE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    *g = Some(match g.take() {
        Some(ix) if ix.key.is_some() => ix,
        Some(waited) => Index::load(dir(), key).merge(waited),
        None => Index::load(dir(), key),
    });
}

/// Why the history on disk can't be shown (its index does not open or parse; left as it is).
pub fn unreadable() -> Option<String> {
    with(|ix| ix.unreadable.clone())
}

/// The history kept on disk has been read in (the key came): until then the list holds only
/// what was copied since the start.
pub fn read_in() -> bool {
    with(|ix| ix.key.is_some())
}

/// The longest start of `data`, at most `max` bytes, that does not end inside a UTF-8
/// character: one cut in half decoded as a replacement box. A character is at most four bytes,
/// so at most three continuation bytes are stepped back over (anything longer is not UTF-8).
fn utf8_cut(data: &[u8], max: usize) -> usize {
    if data.len() <= max {
        return data.len();
    }
    let mut end = max;
    while end > max.saturating_sub(3) && end > 0 && data[end] & 0xC0 == 0x80 {
        end -= 1;
    }
    end
}

fn digest(mime: &str, data: &[u8]) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    // Text copied as one text type or another is the same text.
    mime.starts_with("image/").hash(&mut h);
    data.hash(&mut h);
    h.finish()
}

fn preview_of(data: &[u8]) -> String {
    String::from_utf8_lossy(&data[..utf8_cut(data, 4096)])
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(200)
        .collect()
}

/// Records a copy made in `source` (the watcher calls this as it reads one). Returns the entry.
pub fn add(
    mime: &str,
    data: &[u8],
    size: Option<(u32, u32)>,
    source: Option<Origin>,
) -> Option<Entry> {
    with(|ix| {
        let e = ix.insert(mime, data, size, now(), source)?;
        ix.save();
        Some(e)
    })
}

/// Every entry, newest first.
pub fn list() -> Vec<Entry> {
    with(|ix| ix.entries.clone())
}

/// The newest text entry (pinned or not), without copying the whole history.
pub fn latest_text() -> Option<Entry> {
    with(|ix| ix.entries.iter().find(|e| !e.is_image()).cloned())
}

/// An entry's content.
pub fn data(id: u64) -> Option<Vec<u8>> {
    with(|ix| ix.source(id))?.read()
}

/// At most the first `max` bytes of an entry's content (a preview). The whole file is read:
/// a sealed file is checked whole before any of it is trusted.
pub fn head(id: u64, max: usize) -> Option<Vec<u8>> {
    let mut d = data(id)?;
    d.truncate(max);
    Some(d)
}

/// The pinned entries, in the order they were pinned.
pub fn pinned() -> Vec<u64> {
    with(|ix| ix.pinned.clone())
}

pub fn set_pinned(id: u64, on: bool) {
    with(|ix| {
        ix.set_pinned(id, on);
        ix.save();
    });
}

/// Deletes what `d` names, undoably: out of the list now, its content kept under `batch` (the
/// caller's number for this delete) until `put_back` or `let_go`. Blocking: for the disk
/// writer, so it lands in order with the pins and with its undo.
pub fn set_aside(batch: u64, d: &Delete) {
    with(|ix| {
        ix.set_aside(batch, d);
        ix.save();
    });
}

/// The delete `batch` undone: what it set aside back in the list where it was. How many
/// entries came back.
pub fn put_back(batch: u64) -> usize {
    with(|ix| {
        let n = ix.put_back(batch);
        ix.save();
        n
    })
}

/// The delete `batch` can no longer be undone: what it set aside is deleted.
pub fn let_go(batch: u64) {
    with(|ix| {
        ix.let_go(batch);
        ix.save();
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn previews_collapse_whitespace() {
        assert_eq!(preview_of(b"  a\n\tb  c "), "a b c");
        assert_eq!(preview_of(b" \n "), "");
    }

    #[test]
    fn a_character_across_the_cut_is_left_out_whole() {
        // "é" is two bytes, "🦅" four: each placed to straddle byte 4096.
        for (pad, ch) in [(4094, "é"), (4092, "🦅"), (4093, "🦅"), (4094, "🦅")] {
            let text = format!("{}a{ch}{ch}", " ".repeat(pad));
            let p = preview_of(text.as_bytes());
            assert!(!p.contains('\u{FFFD}'), "{pad} {ch}: {p:?}");
            assert!(p.starts_with('a'), "{pad} {ch}: {p:?}");
        }
        assert_eq!(utf8_cut("aé".as_bytes(), 2), 1);
        assert_eq!(utf8_cut("aé".as_bytes(), 3), 3);
        assert_eq!(utf8_cut(b"abc", 2), 2);
        // Not UTF-8 at all: still cut near the limit.
        assert_eq!(utf8_cut(&[0x80; 10], 8), 5);
    }

    #[test]
    fn same_text_in_another_type_is_the_same_copy() {
        assert_eq!(
            digest("text/plain", b"x"),
            digest("text/plain;charset=utf-8", b"x")
        );
        assert_ne!(digest("text/plain", b"x"), digest("image/png", b"x"));
    }

    fn folder(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-clips-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        d
    }

    fn files(d: &Path) -> Vec<(String, Vec<u8>)> {
        let mut v: Vec<_> = std::fs::read_dir(d)
            .map(|r| {
                r.flatten()
                    .map(|f| {
                        (
                            f.file_name().to_string_lossy().into_owned(),
                            std::fs::read(f.path()).unwrap(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        v.sort();
        v
    }

    /// Without the key nothing at all is written; once it comes, what was copied meanwhile is
    /// written sealed, pins and order kept, and reads back.
    #[test]
    fn nothing_is_written_without_the_key() {
        let d = folder("nokey");
        let mut w = Index::waiting(d.clone());
        w.insert("text/plain", b"code 481516", None, 10, None)
            .unwrap();
        let pin = w
            .insert("text/plain", b"pinned text", None, 20, None)
            .unwrap();
        w.set_pinned(pin.id, true);
        w.save();
        assert!(!d.exists(), "written without a key: {:?}", files(&d));
        let key = Key::from_bytes([3; 32]);
        let ix = Index::load(d.clone(), key.clone()).merge(w);
        assert_eq!(
            ix.entries
                .iter()
                .map(|e| &e.preview[..])
                .collect::<Vec<_>>(),
            ["pinned text", "code 481516"]
        );
        assert_eq!(ix.pinned, [ix.entries[0].id]);
        for (name, bytes) in files(&d) {
            assert!(bytes.starts_with(b"KEH1"), "{name} not sealed");
            assert!(!bytes.windows(6).any(|w| w == b"481516"), "{name} in clear");
        }
        let id = ix.entries[1].id;
        assert_eq!(ix.source(id).unwrap().read().unwrap(), b"code 481516");
        // Read again from disk alone.
        let again = Index::load(d.clone(), key);
        assert_eq!(again.entries, ix.entries);
        assert_eq!(again.source(id).unwrap().read().unwrap(), b"code 481516");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// A history from before sealing: read once, every file sealed, the plaintext gone.
    #[test]
    fn a_plaintext_history_is_sealed_when_read() {
        let d = folder("plain");
        std::fs::create_dir_all(&d).unwrap();
        let entry = Entry {
            id: 4,
            mime: "text/plain".into(),
            time: 1,
            preview: "otp 999111".into(),
            size: None,
            bytes: 10,
            hash: digest("text/plain", b"otp 999111"),
            source: None,
        };
        let json = serde_json::json!({"next": 5, "entries": [entry], "pinned": [4]});
        std::fs::write(d.join("index.json"), json.to_string()).unwrap();
        std::fs::write(d.join("4"), b"otp 999111").unwrap();
        let key = Key::from_bytes([9; 32]);
        let ix = Index::load(d.clone(), key.clone());
        assert!(ix.unreadable.is_none());
        assert_eq!(ix.entries, [entry]);
        assert_eq!(ix.pinned, [4]);
        let on_disk = files(&d);
        assert_eq!(on_disk.len(), 2);
        for (name, bytes) in on_disk {
            assert!(bytes.starts_with(b"KEH1"), "{name} not sealed");
            assert!(!bytes.windows(6).any(|w| w == b"999111"), "{name} in clear");
        }
        assert_eq!(ix.source(4).unwrap().read().unwrap(), b"otp 999111");
        let _ = std::fs::remove_dir_all(&d);
    }

    /// An index that does not open (changed, or another key): left as it is, and nothing is
    /// written over it or the content files beside it.
    #[test]
    fn a_history_that_does_not_open_is_left_as_it_is() {
        let d = folder("tampered");
        let a = Key::from_bytes([1; 32]);
        let mut ix = Index::load(d.clone(), a.clone());
        ix.insert("text/plain", b"first", None, 1, None).unwrap();
        ix.save();
        let before = files(&d);
        let mut other = Index::load(d.clone(), Key::from_bytes([2; 32]));
        assert!(other.unreadable.is_some());
        let e = other
            .insert("text/plain", b"second", None, 2, None)
            .unwrap();
        other.save();
        other.set_aside(1, &Delete::These(vec![e.id]));
        other.let_go(1);
        other.clear();
        other.save();
        assert_eq!(files(&d), before);
        // Its own key still opens it.
        assert_eq!(Index::load(d.clone(), a).entries.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }
}
