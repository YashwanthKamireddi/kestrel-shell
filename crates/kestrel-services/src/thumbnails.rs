//! The freedesktop thumbnail cache (Thumbnail Managing Standard 0.9.0): the pictures file
//! managers and thumbnailers already made of a file (`$XDG_CACHE_HOME/thumbnails/<size>/`,
//! named by the MD5 of the file's URI), read, never written. A thumbnail counts only while it
//! is still of the file as it is: its `Thumb::URI` is the file's and its `Thumb::MTime` the
//! file's modification time (the standard's own check). Nothing is asked of a thumbnailer
//! (tumbler is not relied on: it can be failed or absent).

use std::path::{Path, PathBuf};

/// The standard's folders and the size each holds pictures at (at most, either way).
const SIZES: [(&str, u32); 4] = [
    ("normal", 128),
    ("large", 256),
    ("x-large", 512),
    ("xx-large", 1024),
];

/// A valid thumbnail of `path` (absolute) and the size its folder holds: the smallest at least
/// `px` across, else the largest there is. Blocking (a stat and a few small reads): for a
/// background thread.
pub fn find(path: &Path, px: u32) -> Option<(PathBuf, u32)> {
    let mtime = std::fs::metadata(path)
        .ok()?
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_secs();
    let uri = uri(path);
    let name = format!("{}.png", hex_md5(uri.as_bytes()));
    let root = crate::xdg::cache_home().join("thumbnails");
    let valid: Vec<(PathBuf, u32)> = SIZES
        .iter()
        .map(|(dir, size)| (root.join(dir).join(&name), *size))
        .filter(|(p, _)| is_of(p, &uri, mtime))
        .collect();
    valid
        .iter()
        .find(|(_, size)| *size >= px)
        .or_else(|| valid.last())
        .cloned()
}

/// Whether the thumbnail at `thumb` is of `uri` as it was modified at `mtime` (seconds).
fn is_of(thumb: &Path, uri: &str, mtime: u64) -> bool {
    let Ok(png) = std::fs::read(thumb) else {
        return false;
    };
    let keys = texts(&png);
    let get = |k: &str| {
        keys.iter()
            .find(|(key, _)| key == k)
            .map(|(_, v)| v.as_str())
    };
    get("Thumb::URI") == Some(uri)
        && get("Thumb::MTime").and_then(|t| t.trim().parse::<u64>().ok()) == Some(mtime)
}

/// A PNG's `tEXt` chunks (keyword, text), read up to its picture data (the standard puts its
/// keys before it).
fn texts(png: &[u8]) -> Vec<(String, String)> {
    const SIGNATURE: &[u8] = b"\x89PNG\r\n\x1a\n";
    let mut out = Vec::new();
    if !png.starts_with(SIGNATURE) {
        return out;
    }
    let mut at = SIGNATURE.len();
    while let Some(head) = png.get(at..at + 8) {
        let len = u32::from_be_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let kind = &head[4..8];
        let Some(data) = png.get(at + 8..at + 8 + len) else {
            break;
        };
        match kind {
            b"tEXt" => {
                if let Some(nul) = data.iter().position(|&b| b == 0) {
                    // Latin-1: each byte is its own character.
                    let latin = |b: &[u8]| b.iter().map(|&c| char::from(c)).collect::<String>();
                    out.push((latin(&data[..nul]), latin(&data[nul + 1..])));
                }
            }
            b"IDAT" | b"IEND" => break,
            _ => {}
        }
        // Length, type, data, CRC.
        at += 12 + len;
    }
    out
}

/// `path` as a `file://` URI, escaped as GLib's `g_filename_to_uri` escapes it (what every
/// thumbnailer hashes): letters, digits and `!$&'()*+,-./:=@_~` stay, all else is `%XX`.
pub fn uri(path: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut out = String::from("file://");
    for &b in path.as_os_str().as_bytes() {
        if b.is_ascii_alphanumeric() || b"!$&'()*+,-./:=@_~".contains(&b) {
            out.push(char::from(b));
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn hex_md5(data: &[u8]) -> String {
    use md5::{Digest, Md5};
    Md5::digest(data)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The standard's own example: the URI and the name its thumbnail is kept under.
    #[test]
    fn names_follow_the_standard() {
        let u = uri(Path::new("/home/jens/photos/me.png"));
        assert_eq!(u, "file:///home/jens/photos/me.png");
        assert_eq!(hex_md5(u.as_bytes()), "c6ee772d9e49320e97ec29a7eb5b1697");
        assert_eq!(
            uri(Path::new("/tmp/a b#1%.txt")),
            "file:///tmp/a%20b%231%25.txt"
        );
    }

    #[test]
    fn a_thumbnail_counts_only_for_the_file_as_it_is() {
        let dir = std::env::temp_dir().join(format!("kestrel-thumbs-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // A PNG with the standard's keys before its (empty) picture data.
        let chunk = |kind: &[u8], data: &[u8]| {
            let mut c = (data.len() as u32).to_be_bytes().to_vec();
            c.extend_from_slice(kind);
            c.extend_from_slice(data);
            c.extend_from_slice(&[0; 4]);
            c
        };
        let mut png = b"\x89PNG\r\n\x1a\n".to_vec();
        png.extend(chunk(b"IHDR", &[0; 13]));
        png.extend(chunk(b"tEXt", b"Thumb::URI\0file:///x/a.jpg"));
        png.extend(chunk(b"tEXt", b"Thumb::MTime\x00170"));
        png.extend(chunk(b"IDAT", &[]));
        let t = dir.join("t.png");
        std::fs::write(&t, png).unwrap();
        assert!(is_of(&t, "file:///x/a.jpg", 170));
        assert!(!is_of(&t, "file:///x/a.jpg", 171), "the file changed since");
        assert!(!is_of(&t, "file:///x/b.jpg", 170), "another file's");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
