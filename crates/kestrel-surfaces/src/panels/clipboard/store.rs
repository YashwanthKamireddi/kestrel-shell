//! The clipboard history: reading entries, their text and thumbnails, putting one back,
//! pasting into the window that had focus, removing one.

use super::*;

/// The history's id of an entry named by its key.
pub(super) fn entry_id(key: &str) -> Option<u64> {
    key.trim().parse().ok()
}

/// A text entry's whole text (up to 16 KiB).
pub async fn clip_text(key: String) -> String {
    tokio::task::spawn_blocking(move || {
        let data = crate::services::clips::head(entry_id(&key)?, 16 * 1024)?;
        Some(String::from_utf8_lossy(&data).into_owned())
    })
    .await
    .ok()
    .flatten()
    .unwrap_or_default()
}

/// `$XDG_RUNTIME_DIR/kestrel/clips-<the history's identity>`: one folder per history
/// (`clips::identity`), so its orphans are only its own. Without the variable there is no such
/// folder, and that is said: the thumbnails (pictures copied, a password manager's QR code maybe) went to the
/// shared /tmp instead (QA 2026-12-05). Kept unsealed: /run/user is a tmpfs, memory that is
/// gone at logout, never the disk the sealed history is kept on (sealed thumbnails would cost
/// a decrypt per row drawn for nothing).
pub(super) fn thumbs_dir() -> Result<PathBuf, String> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|d| !d.is_empty())
        .map(|d| {
            let name = format!("clips-{:016x}", crate::services::clips::identity());
            PathBuf::from(d).join("kestrel").join(name)
        })
        .ok_or_else(|| {
            "XDG_RUNTIME_DIR is not set: no folder for the clipboard's thumbnails".into()
        })
}

/// Where an image entry's thumbnail is kept: named by what was copied (its content hash), not
/// by its place in the history. Numbered by id, a thumbnail outlived its entry: after the
/// history was cleared (or another kestrel with the same /run used the numbers), a new entry
/// showed an old picture, even beside text.
fn thumb_path(entry: &crate::services::clips::Entry) -> Result<PathBuf, String> {
    Ok(thumbs_dir()?.join(format!("{:016x}.png", entry.hash)))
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
pub fn thumbnail(key: &str) -> Result<PathBuf, String> {
    let made = (|| {
        let id = entry_id(key).ok_or("not an entry of the history")?;
        let entry = crate::services::clips::list()
            .into_iter()
            .find(|e| e.id == id && e.is_image())
            .ok_or("no picture by that number in the history")?;
        let path = thumb_path(&entry)?;
        if path.is_file() {
            return Ok(path);
        }
        // Decoded as the kit decodes pictures: shrunk before anything else (a full decode of
        // an 8K screenshot held ~200 MB), turned upright. Big enough for the preview pane
        // (720 × 440); the rows scale it down. Decoded from memory (the stored file is sealed);
        // the format is read from its first bytes.
        let data = crate::services::clips::data(id).ok_or("its saved content can't be read")?;
        let img = crate::ui::decode_shrunk_bytes(
            &data,
            &format!("clipboard entry {id}"),
            360.0,
            220.0,
            crate::ui::Fit::Inside,
        )?;
        let img = ::image::DynamicImage::ImageRgba8(img).thumbnail(720, 440);
        // Encoded, then written whole (a thumbnail being written is already a file the check
        // above would hand out).
        let mut png = std::io::Cursor::new(Vec::new());
        img.write_to(&mut png, ::image::ImageFormat::Png)
            .map_err(|e| format!("its thumbnail can't be encoded: {e}"))?;
        crate::services::files::write_atomic(&path, png.get_ref())
            .map_err(|e| format!("{} can't be written: {e}", path.display()))?;
        Ok(path)
    })();
    made.inspect_err(|why| log::error!("clipboard entry {key}: no thumbnail: {why}"))
}

/// Every entry, newest first; or why the history can't be read (a panic in the read showed an
/// empty history, as if nothing had been copied: QA 2026-12-05).
pub async fn clip_list() -> Result<Vec<Clip>, String> {
    super::super::blocking("Reading the clipboard history", || {
        // A history that does not open is left as it is, and says so in the list's place.
        if let Some(why) = crate::services::clips::unreadable() {
            return Err(format!(
                "The clipboard history can't be read: {why}. It is left as it is."
            ));
        }
        let pins = crate::services::clips::pinned();
        // The thumbnails there before the history is read: one made after it is of an entry
        // in it, and is never taken for a deleted one's. None made yet is no folder yet.
        let dir = thumbs_dir();
        let made: Vec<String> = match dir.as_ref().map(std::fs::read_dir) {
            Ok(Ok(d)) => d
                .flatten()
                .map(|f| f.file_name().to_string_lossy().into_owned())
                .collect(),
            Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Ok(Err(e)) => {
                log::error!("clipboard thumbnails' folder can't be read: {e}");
                Vec::new()
            }
            Err(why) => {
                log::error!("clipboard: {why}");
                Vec::new()
            }
        };
        // Before the history on disk is read in (no key yet), its pictures' thumbnails are not
        // orphans. Asked before the list is taken: a list taken after is the whole history.
        let read_in = crate::services::clips::read_in();
        let entries = crate::services::clips::list();
        if let Ok(dir) = &dir
            && read_in
        {
            for name in orphans(&made, &entries) {
                if let Err(e) = std::fs::remove_file(dir.join(name)) {
                    log::warn!("clipboard thumbnail {name} of a deleted entry stays: {e}");
                }
            }
        }
        Ok(entries
            .into_iter()
            .map(|entry| {
                // Only a picture has a thumbnail.
                let cached = entry.is_image().then(|| thumb_path(&entry).ok()).flatten();
                let pin = pins.iter().position(|p| *p == entry.id);
                Clip::new(entry, cached.filter(|p| p.is_file()), pin)
            })
            .collect::<Vec<_>>())
    })
    .await?
}

/// Puts an entry back on the clipboard (as text, or as the picture it was), and returns once
/// the compositor has it; or why it could not (nothing is pasted then: a paste after a failed
/// copy pasted whatever was there before, a password maybe: QA 2026-12-05).
pub async fn clip_copy(key: String) -> Result<(), String> {
    let put = tokio::task::spawn_blocking(move || {
        let id = entry_id(&key).ok_or("not an entry of the history")?;
        let entry = crate::services::clips::list()
            .into_iter()
            .find(|e| e.id == id)
            .ok_or("the entry is no longer in the history")?;
        let data = crate::services::clips::data(id).ok_or("its saved content can't be read")?;
        Ok::<_, &str>(if entry.is_image() {
            crate::services::clipboard::copy(&[entry.mime.as_str()], data)
        } else {
            crate::services::clipboard::copy(crate::services::clipboard::TEXT_TYPES, data)
        })
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(str::to_string)?;
    put.await
        .map_err(|_| "the clipboard did not take it".to_string())
}

/// Presses paste in the window that had focus before the panel (`address`, `class`):
/// Ctrl+Shift+V in a terminal (where Ctrl+V means something else), Ctrl+V anywhere else. Sent
/// to that window by Hyprland, which hands it the keyboard for the shortcut, so the panel
/// needs not be gone first (no waiting). Ok, or why it was not pasted.
pub async fn paste_into(address: &str, class: &str) -> Result<(), String> {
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
    .await
}

/// Puts text on the clipboard; returns once the compositor has it.
pub async fn copy_text(text: String) -> Result<(), String> {
    crate::services::clipboard::copy(crate::services::clipboard::TEXT_TYPES, text.into())
        .await
        .map_err(|_| "the clipboard did not take it".to_string())
}

/// `copy_text` for a copy whose caller says nothing itself: a failure is logged as the error
/// it is.
pub async fn copy_text_logged(text: String) {
    if let Err(e) = copy_text(text).await {
        log::error!("not copied: {e}");
    }
}

/// Puts text on the clipboard and pastes it into the window that had focus (an emoji or a
/// snippet picked); pastes nothing when the copy failed.
pub async fn type_into(text: String, address: String, class: String) -> Result<(), String> {
    copy_text(text).await?;
    if class.is_empty() {
        return Ok(());
    }
    paste_into(&address, &class).await
}

/// Made-up entries for screen checks: text of several kinds and pictures.
#[cfg(any(test, feature = "testing"))]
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
