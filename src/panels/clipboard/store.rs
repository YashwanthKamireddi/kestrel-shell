//! The clipboard history: reading entries, their text and thumbnails, putting one back,
//! pasting into the window that had focus, removing one.

use super::*;

/// The history's id of an entry named by its key.
pub(super) fn entry_id(key: &str) -> Option<u64> {
    key.trim().parse().ok()
}

/// A text entry's whole text (up to 16 KiB).
pub(super) async fn clip_text(key: String) -> String {
    tokio::task::spawn_blocking(move || {
        let data = crate::services::clips::head(entry_id(&key)?, 16 * 1024)?;
        Some(String::from_utf8_lossy(&data).into_owned())
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default()
}

pub(super) fn thumbs_dir() -> PathBuf {
    std::env::var_os("XDG_RUNTIME_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("kestrel")
        .join("clips3")
}

/// Where an image entry's thumbnail is kept: named by what was copied (its content hash), not
/// by its place in the history. Numbered by id, a thumbnail outlived its entry: after the
/// history was cleared (or another kestrel with the same /run used the numbers), a new entry
/// showed an old picture, even beside text.
fn thumb_path(entry: &crate::services::clips::Entry) -> PathBuf {
    thumbs_dir().join(format!("{:016x}.png", entry.hash))
}

/// Of the files in the thumbnails' folder (`files`, by name), the thumbnails of pictures no
/// longer in the history (`entries`): deleted or cleared there, they stayed in /run, which is
/// memory, until logout.
fn orphans<'a>(files: &'a [String], entries: &[crate::services::clips::Entry]) -> Vec<&'a str> {
    let kept: std::collections::HashSet<String> = entries
        .iter()
        .filter(|e| e.is_image())
        .map(|e| format!("{:016x}.png", e.hash))
        .collect();
    files
        .iter()
        .map(String::as_str)
        .filter(|f| {
            f.strip_suffix(".png")
                .is_some_and(|h| h.len() == 16 && h.bytes().all(|b| b.is_ascii_hexdigit()))
                && !kept.contains(*f)
        })
        .collect()
}

/// A small thumbnail of an image entry (kept in memory-backed /run). Blocking: for a
/// background thread.
pub(super) fn thumbnail(key: &str) -> Option<PathBuf> {
    let id = entry_id(key)?;
    let entry = crate::services::clips::list()
        .into_iter()
        .find(|e| e.id == id && e.is_image())?;
    let path = thumb_path(&entry);
    if path.is_file() {
        return Some(path);
    }
    // The stored file has no extension: the format is read from its first bytes.
    let img = ::image::ImageReader::open(crate::services::clips::file(id))
        .ok()?
        .with_guessed_format()
        .ok()?
        .decode()
        .ok()?;
    // Big enough for the preview pane; the rows scale it down. Encoded, then written whole (a
    // thumbnail being written is already a file the check above would hand out).
    let mut png = std::io::Cursor::new(Vec::new());
    img.thumbnail(720, 440)
        .write_to(&mut png, ::image::ImageFormat::Png)
        .ok()?;
    crate::services::files::write_atomic(&path, png.get_ref()).ok()?;
    Some(path)
}

/// Every entry, newest first. The first time, a history kept by cliphist is brought over (with
/// the entries pinned by their cliphist ids, which the shell's state held until then).
pub async fn clip_list() -> Vec<Clip> {
    tokio::task::spawn_blocking(|| {
        let old_pins = crate::state::get(|s| s.clipboard.pinned.clone());
        crate::services::clips::import_cliphist(&old_pins);
        if !old_pins.is_empty() {
            crate::state::update(|s| s.clipboard.pinned.clear());
        }
        let pins = crate::services::clips::pinned();
        // The thumbnails there before the history is read: one made after it is of an entry
        // in it, and is never taken for a deleted one's.
        let made: Vec<String> = std::fs::read_dir(thumbs_dir())
            .map(|d| {
                d.flatten()
                    .map(|f| f.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        let entries = crate::services::clips::list();
        for name in orphans(&made, &entries) {
            let _ = std::fs::remove_file(thumbs_dir().join(name));
        }
        entries
            .into_iter()
            .map(|entry| {
                // Only a picture has a thumbnail.
                let cached = entry.is_image().then(|| thumb_path(&entry));
                let pin = pins.iter().position(|p| *p == entry.id);
                Clip::new(entry, cached.filter(|p| p.is_file()), pin)
            })
            .collect()
    })
    .await
    .unwrap_or_default()
}

/// Puts an entry back on the clipboard (as text, or as the picture it was), and returns once
/// the compositor has it.
pub async fn clip_copy(key: String) {
    let put = tokio::task::spawn_blocking(move || {
        let id = entry_id(&key)?;
        let entry = crate::services::clips::list()
            .into_iter()
            .find(|e| e.id == id)?;
        let data = crate::services::clips::data(id)?;
        Some(if entry.is_image() {
            crate::services::clipboard::copy(&[entry.mime.as_str()], data)
        } else {
            crate::services::clipboard::copy(crate::services::clipboard::TEXT_TYPES, data)
        })
    })
    .await
    .ok()
    .flatten();
    if let Some(done) = put {
        let _ = done.await;
    }
}

/// Presses paste in the window that had focus before the panel (`address`, `class`):
/// Ctrl+Shift+V in a terminal (where Ctrl+V means something else), Ctrl+V anywhere else. Sent
/// to that window by Hyprland, which hands it the keyboard for the shortcut, so the panel
/// needs not be gone first (no waiting).
pub async fn paste_into(address: &str, class: &str) {
    let c = class.to_lowercase();
    let terminal = [
        "kitty",
        "alacritty",
        "foot",
        "wezterm",
        "ghostty",
        "konsole",
        "terminal",
    ]
    .iter()
    .any(|t| c.contains(t));
    let mods = if terminal { "CTRL SHIFT" } else { "CTRL" };
    let window = (!address.is_empty()).then(|| address.to_string());
    crate::services::compositor::run(crate::services::compositor::Action::Shortcut(
        mods.into(),
        "V".into(),
        window,
    ))
    .await;
}

/// Puts text on the clipboard; returns once the compositor has it.
pub async fn copy_text(text: String) {
    let done =
        crate::services::clipboard::copy(crate::services::clipboard::TEXT_TYPES, text.into());
    let _ = done.await;
}

/// Puts text on the clipboard and pastes it into the window that had focus (an emoji picked).
pub async fn type_into(text: String, address: String, class: String) {
    copy_text(text).await;
    if !class.is_empty() {
        paste_into(&address, &class).await;
    }
}

pub(super) async fn clip_delete(key: String) {
    if let Some(id) = entry_id(&key) {
        let _ = tokio::task::spawn_blocking(move || crate::services::clips::remove(id)).await;
    }
}

/// Made-up entries for screen checks: text of several kinds and pictures.
#[cfg(test)]
pub fn sample_clips(n: u64) -> Vec<Clip> {
    use crate::services::clips::Entry;
    (1..=n)
        .map(|id| {
            let image = id % 5 == 0;
            let preview = match id % 3 {
                0 => format!("https://example.com/page/{id}"),
                1 => format!("Copied text number {id}, long enough to be cut at the row's end."),
                _ => "fn main() {\n    println!(\"hi\");\n}".to_string(),
            };
            Clip::new(
                Entry {
                    id,
                    mime: if image {
                        "image/png"
                    } else {
                        "text/plain;charset=utf-8"
                    }
                    .into(),
                    size: image.then_some((640, 480)),
                    bytes: 4096,
                    preview: if image {
                        String::new()
                    } else {
                        preview.clone()
                    },
                    ..Entry::default()
                },
                None,
                None,
            )
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use crate::services::clips::Entry;

    #[test]
    fn only_thumbnails_of_pictures_gone_from_the_history_are_deleted() {
        let entry = |hash: u64, mime: &str| Entry {
            hash,
            mime: mime.into(),
            ..Default::default()
        };
        let entries = [entry(0xab, "image/png"), entry(0xcd, "text/plain")];
        let files: Vec<String> = [
            "00000000000000ab.png",
            // A text entry has no thumbnail: one under its hash is a deleted picture's.
            "00000000000000cd.png",
            "00000000000000ef.png",
            "notes.txt",
            "00000000000000ef.png.tmp",
        ]
        .map(String::from)
        .into();
        assert_eq!(
            super::orphans(&files, &entries),
            ["00000000000000cd.png", "00000000000000ef.png"]
        );
    }
}
