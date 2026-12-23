//! Writing a file whole: the new content goes into a temporary file beside it, is flushed to
//! the disk, and is renamed over the old one. A reader (an app watching its config, Hyprland,
//! kestrel's own config watcher, another kestrel process) sees the old file or the new one,
//! never a half-written or empty one, and a crash or power loss in the middle leaves the old
//! file as it was. (`std::fs::write` truncates first: a crash there left an empty config, and a
//! watcher could read the file between the truncate and the write.)
//!
//! A path that is a link is followed and its target replaced (dotfiles kept in a repository
//! and linked into ~/.config stay linked); the target's permissions are kept.
//!
//! This orders nothing: two writers of one file still need one ordered writer (the shell's
//! `disk` thread), or the last rename wins.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// A text file to change: its text, empty when it does not exist yet. Any other failure is an
/// error: read as empty, one key written would be the whole file (QA 2026-12-05).
pub fn text_to_change(path: &Path) -> std::io::Result<String> {
    match std::fs::read_to_string(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(String::new()),
        r => r,
    }
}

/// Writes `data` to `path` whole (made with its folders if missing).
pub fn write_atomic(path: &Path, data: &[u8]) -> std::io::Result<()> {
    replace_when(path, data, |_| true).map(|_| ())
}

/// `write_atomic`, only while `path` still holds `was` (None: it does not exist), looked at
/// once the new file is written and just before it takes the old one's place: a change
/// another program made since `was` was read is never written over (false: nothing written;
/// read again and retry, or refuse). For a file other programs edit too (Claude Code's
/// settings.json).
pub fn replace_if_unchanged(path: &Path, was: Option<&[u8]>, data: &[u8]) -> std::io::Result<bool> {
    replace_when(path, data, |target| match std::fs::read(target) {
        Ok(now) => was == Some(now.as_slice()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => was.is_none(),
        Err(_) => false,
    })
}

/// `data` written beside `path`'s real file, then put in its place if `ready` (asked of the
/// real file's path) says so; whether it was.
fn replace_when(
    path: &Path,
    data: &[u8],
    ready: impl FnOnce(&Path) -> bool,
) -> std::io::Result<bool> {
    let target = resolved(path);
    let dir = target
        .parent()
        .filter(|d| !d.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    std::fs::create_dir_all(dir)?;
    let tmp = temporary(&target);
    let written = (|| {
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&tmp)?;
        if let Ok(old) = std::fs::metadata(&target) {
            f.set_permissions(old.permissions())?;
        }
        f.write_all(data)?;
        f.sync_all()?;
        if !ready(&target) {
            return Ok(false);
        }
        std::fs::rename(&tmp, &target).map(|()| true)
    })();
    if !matches!(written, Ok(true)) {
        let _ = std::fs::remove_file(&tmp);
    }
    written
}

/// `write_atomic`, only when the file does not already hold `data` (apps watching it then do not
/// reload for nothing). True when it was written.
pub fn write_if_changed(path: &Path, data: &[u8]) -> std::io::Result<bool> {
    if std::fs::read(path).is_ok_and(|old| old == data) {
        return Ok(false);
    }
    write_atomic(path, data).map(|()| true)
}

/// The file a write to `path` really replaces: a link's target (made absolute against the
/// link's folder), followed as far as it goes.
fn resolved(path: &Path) -> PathBuf {
    let mut p = path.to_path_buf();
    // A bound on the hops, as the kernel's own (a loop of links ends the walk).
    for _ in 0..40 {
        let Ok(to) = std::fs::read_link(&p) else {
            break;
        };
        p = match p.parent() {
            Some(d) if to.is_relative() => d.join(to),
            _ => to,
        };
    }
    p
}

/// A hidden name beside `target`, unique to this write: two writes at once never share one,
/// and watchers that look for the file's own name (or its extension) pass over it.
fn temporary(target: &Path) -> PathBuf {
    static N: AtomicU64 = AtomicU64::new(0);
    let name = target
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    target.with_file_name(format!(
        ".{name}.{}-{}.kestrel-tmp",
        std::process::id(),
        N.fetch_add(1, Ordering::Relaxed)
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-files-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn replaces_whole_keeps_mode_and_leaves_nothing_behind() {
        let d = dir("whole");
        let f = d.join("sub/config.toml");
        write_atomic(&f, b"one").unwrap();
        std::fs::set_permissions(&f, std::fs::Permissions::from_mode(0o600)).unwrap();
        write_atomic(&f, b"two").unwrap();
        assert_eq!(std::fs::read(&f).unwrap(), b"two");
        let mode = std::fs::metadata(&f).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o600);
        assert!(!write_if_changed(&f, b"two").unwrap());
        assert!(write_if_changed(&f, b"three").unwrap());
        let names: Vec<_> = std::fs::read_dir(d.join("sub"))
            .unwrap()
            .flatten()
            .map(|e| e.file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("config.toml")]);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn a_link_stays_a_link_to_the_new_content() {
        let d = dir("link");
        std::fs::create_dir_all(d.join("dots")).unwrap();
        std::fs::write(d.join("dots/kitty.conf"), "old").unwrap();
        std::os::unix::fs::symlink("dots/kitty.conf", d.join("kitty.conf")).unwrap();
        write_atomic(&d.join("kitty.conf"), b"new").unwrap();
        assert!(
            std::fs::symlink_metadata(d.join("kitty.conf"))
                .unwrap()
                .file_type()
                .is_symlink()
        );
        assert_eq!(std::fs::read(d.join("dots/kitty.conf")).unwrap(), b"new");
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn writes_at_once_each_land_whole() {
        let d = dir("race");
        let f = d.join("state.toml");
        let bodies: Vec<Vec<u8>> = (0..8u8).map(|i| vec![b'a' + i; 64 * 1024]).collect();
        std::thread::scope(|s| {
            for b in &bodies {
                let f = &f;
                s.spawn(move || {
                    for _ in 0..20 {
                        write_atomic(f, b).unwrap();
                    }
                });
            }
            for _ in 0..200 {
                if let Ok(seen) = std::fs::read(&f) {
                    assert!(bodies.contains(&seen), "a torn read");
                }
            }
        });
        let _ = std::fs::remove_dir_all(&d);
    }
}
