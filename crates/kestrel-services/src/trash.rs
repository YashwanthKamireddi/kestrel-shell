//! The desktop's trash, as the freedesktop.org Trash specification has it (what Files, Thunar,
//! Dolphin and `gio trash` use, so what kestrel throws away shows in their trash and can be put
//! back from there):
//! - a file on the home drive goes to `$XDG_DATA_HOME/Trash` (`~/.local/share/Trash`);
//! - a file on another drive (a USB stick) goes to that drive's own `$topdir/.Trash-$uid`, so
//!   nothing is copied across drives;
//! - each goes into `files/` under a name kept free by first making its `info/NAME.trashinfo`
//!   (`O_EXCL`, the spec's way of claiming a name), which says where it came from and when.
//!
//! Blocking (a rename and a small write): for a background thread.

use std::io::Write;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// A file thrown away, with what it takes to put it back.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Trashed {
    /// Where it was.
    pub from: PathBuf,
    /// Where it is now (`…/Trash/files/NAME`).
    pub at: PathBuf,
    /// Its `.trashinfo`.
    pub info: PathBuf,
}

fn data_home() -> PathBuf {
    std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| {
            PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".local/share")
        })
}

/// The top of the filesystem `p` is on: the last folder up from it on the same device.
fn top_of(p: &Path, dev: u64) -> PathBuf {
    let mut top = p.to_path_buf();
    while let Some(up) = top.parent() {
        match std::fs::metadata(up) {
            Ok(m) if m.dev() == dev => top = up.to_path_buf(),
            _ => break,
        }
    }
    top
}

/// The trash a file on device `dev` goes to: the home trash when it is on the same device,
/// else `$topdir/.Trash-$uid` on its own drive (made if it is not there).
fn trash_for(path: &Path, dev: u64, data: &Path) -> std::io::Result<PathBuf> {
    let home = data.join("Trash");
    std::fs::create_dir_all(&home)?;
    if std::fs::metadata(&home)?.dev() == dev {
        return Ok(home);
    }
    // Safety: getuid has no preconditions.
    let uid = unsafe { libc::getuid() };
    let own = top_of(path, dev).join(format!(".Trash-{uid}"));
    std::fs::create_dir_all(&own)?;
    Ok(own)
}

/// `%XX` for everything but unreserved characters and `/` (the spec's `Path=`).
fn escape(p: &Path) -> String {
    use std::os::unix::ffi::OsStrExt;
    let mut s = String::new();
    for &b in p.as_os_str().as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                s.push(b as char);
            }
            _ => s.push_str(&format!("%{b:02X}")),
        }
    }
    s
}

/// Throws `path` (a file or a folder with all it holds) away into the trash.
pub fn put(path: &Path) -> std::io::Result<Trashed> {
    put_with(path, &data_home())
}

/// `put`, the home trash under `data` (`$XDG_DATA_HOME`).
fn put_with(path: &Path, data: &Path) -> std::io::Result<Trashed> {
    let path = std::path::absolute(path)?;
    let meta = std::fs::symlink_metadata(&path)?;
    let trash = trash_for(&path, meta.dev(), data)?;
    let (files, info) = (trash.join("files"), trash.join("info"));
    std::fs::create_dir_all(&files)?;
    std::fs::create_dir_all(&info)?;
    let name = path
        .file_name()
        .ok_or_else(|| std::io::Error::other("nothing to throw away"))?
        .to_string_lossy()
        .into_owned();
    let when = chrono::Local::now().format("%Y-%m-%dT%H:%M:%S");
    // The name: its own, else "name.2", "name.3"… whose info file could be made first.
    for n in 1u32.. {
        let pick = if n == 1 {
            name.clone()
        } else {
            format!("{name}.{n}")
        };
        let info_path = info.join(format!("{pick}.trashinfo"));
        let at = files.join(&pick);
        if at.exists() {
            continue;
        }
        let mut f = match std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&info_path)
        {
            Ok(f) => f,
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        };
        // In the home trash the path is absolute; in a drive's own, relative to its top.
        let shown = if trash.starts_with(data) {
            path.clone()
        } else {
            let top = trash.parent().unwrap_or(Path::new("/"));
            path.strip_prefix(top)
                .map_or_else(|_| path.clone(), Path::to_path_buf)
        };
        let written = f.write_all(
            format!(
                "[Trash Info]\nPath={}\nDeletionDate={when}\n",
                escape(&shown)
            )
            .as_bytes(),
        );
        if let Err(e) = written.and_then(|()| std::fs::rename(&path, &at)) {
            let _ = std::fs::remove_file(&info_path);
            return Err(e);
        }
        return Ok(Trashed {
            from: path,
            at,
            info: info_path,
        });
    }
    unreachable!("a free name is always found")
}

/// Puts a thrown-away file back where it was (Undo); not over something made there since.
pub fn restore(t: &Trashed) -> std::io::Result<()> {
    if t.from.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            "something else is there now",
        ));
    }
    std::fs::rename(&t.at, &t.from)?;
    let _ = std::fs::remove_file(&t.info);
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn thrown_away_and_put_back() {
        let d = std::env::temp_dir().join(format!("kestrel-trash-{}", std::process::id()));
        let data = d.join("data");
        std::fs::create_dir_all(&data).unwrap();
        // The test's own home trash, on the same drive as the file.
        let f = d.join("a b.txt");
        std::fs::write(&f, "x").unwrap();
        let t = super::put_with(&f, &data).unwrap();
        assert!(!f.exists() && t.at.exists());
        let info = std::fs::read_to_string(&t.info).unwrap();
        assert!(info.starts_with("[Trash Info]\nPath=/"), "{info}");
        assert!(info.contains("a%20b.txt"), "{info}");
        // A second one of the same name gets a name of its own.
        std::fs::write(&f, "y").unwrap();
        let t2 = super::put_with(&f, &data).unwrap();
        assert_ne!(t.at, t2.at);
        super::restore(&t2).unwrap();
        assert_eq!(std::fs::read_to_string(&f).unwrap(), "y");
        assert!(super::restore(&t).is_err(), "not over what is there now");
        let _ = std::fs::remove_dir_all(&d);
    }
}
