//! What a package upgrade means for the running session, read from the files pacman changes
//! and watched with inotify (nothing polls): a transaction in progress (pacman's lock file;
//! the power menu warns before cutting one short, as ii's SessionWarnings does), and a restart
//! needed because the running kernel's modules were replaced.
//!
//! Arch and CachyOS keep only the installed kernels' modules, in `/usr/lib/modules/<release>`
//! (`uname -r`: `6.17.9-arch1-1`, `7.3.6-3-cachyos`), each with the package that put it there
//! in `pkgbase` (`linux`, `linux-cachyos`, `linux-lts`). An upgrade deletes the running
//! kernel's folder, so until a restart the kernel cannot load a module it has not loaded yet: a
//! USB device, a filesystem, a network driver after suspend. Omarchy (`omarchy-update-restart`)
//! and ii (`services/SessionWarnings.qml`) read the same files.

use futures::{SinkExt, Stream, StreamExt};
use inotify::{Inotify, WatchMask};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

/// Where the kernels' modules are.
const MODULES: &str = "/usr/lib/modules";

/// How long the watched folders must be quiet before they are read again (a kernel upgrade
/// deletes and writes thousands of files; nothing is read in the middle of it).
const QUIET: Duration = Duration::from_millis(500);

/// pacman's lock file, held for the whole of a transaction (pacman, yay, paru, pamac all go
/// through libalpm, which makes it): in the database folder pacman.conf names, read once.
static LOCK: LazyLock<PathBuf> = LazyLock::new(|| crate::pacman::conf().dbpath.join("db.lck"));

/// Whether a package transaction is running now: pacman's lock file is there and a pacman is
/// running (paru and yay run pacman for the transaction itself). A lock left by a pacman that
/// was killed (a suspend in the middle of a check, 2026-12-14) is not a transaction: it read as
/// "packages are being installed" for good.
pub fn transaction_running() -> bool {
    LOCK.exists() && pacman_running()
}

/// A process named pacman is running (its /proc comm).
fn pacman_running() -> bool {
    let Ok(rd) = std::fs::read_dir("/proc") else {
        log::error!("upgrade: /proc can't be read; no transaction seen");
        return false;
    };
    rd.flatten()
        .filter(|e| {
            e.file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .any(|e| std::fs::read_to_string(e.path().join("comm")).is_ok_and(|c| c.trim() == "pacman"))
}

/// Whether a package transaction is running: on start and each time pacman's lock file comes
/// or goes (inotify on the database folder; nothing polls). Ended by inotify failing: the
/// caller's supervisor starts it again.
pub fn transaction() -> impl Stream<Item = bool> {
    crate::stream::channel(1, async |mut out| {
        let Some(db) = LOCK.parent() else {
            return std::future::pending().await;
        };
        let Ok(ino) = Inotify::init() else {
            log::warn!("upgrade: no inotify; a running transaction is not seen");
            return std::future::pending().await;
        };
        let mask = WatchMask::CREATE | WatchMask::DELETE | WatchMask::MOVED_TO;
        if ino.watches().add(db, mask).is_err() {
            return std::future::pending().await;
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 1024]) else {
            return std::future::pending().await;
        };
        let mut last = None;
        loop {
            let now = transaction_running();
            if last != Some(now) {
                last = Some(now);
                if out.send(now).await.is_err() {
                    return;
                }
            }
            // While one runs, looked at again now and then too: a pacman killed mid-way leaves
            // its lock behind with no event to say it ended.
            if now {
                let waited =
                    tokio::time::timeout(std::time::Duration::from_secs(10), events.next()).await;
                if let Ok(None) = waited {
                    return;
                }
            } else if events.next().await.is_none() {
                return;
            }
        }
    })
}

/// The running kernel replaced: its release, the package it came from (read while its folder
/// was still there) and the release that package installed in its place, when one did.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Kernel {
    pub running: String,
    pub package: Option<String>,
    pub installed: Option<String>,
}

/// The running kernel's release (`uname -r`).
pub fn release() -> String {
    // Safety: uname fills a zeroed struct.
    let mut u: libc::utsname = unsafe { std::mem::zeroed() };
    if unsafe { libc::uname(&mut u) } != 0 {
        return String::new();
    }
    // Safety: release is NUL-terminated by uname.
    unsafe { std::ffi::CStr::from_ptr(u.release.as_ptr()) }
        .to_string_lossy()
        .into_owned()
}

/// The package a kernel's modules folder came from (its `pkgbase`).
fn pkgbase(dir: &Path) -> Option<String> {
    let s = std::fs::read_to_string(dir.join("pkgbase")).ok()?;
    Some(s.trim().to_string()).filter(|s| !s.is_empty())
}

/// Whether a modules folder holds a kernel's modules (its `kernel/` tree; a folder left with
/// only DKMS leftovers or headers' `build` link does not).
fn has_modules(dir: &Path) -> bool {
    dir.join("kernel").is_dir()
}

/// Whether the kernel `release` (from `package`) has lost its modules in `modules`: its own
/// folder has none while another kernel's has (a machine whose kernel has no modules folder
/// at all is not told anything). The other kernel named is the one the same package installed.
pub fn replaced(modules: &Path, release: &str, package: Option<&str>) -> Option<Kernel> {
    if release.is_empty() || has_modules(&modules.join(release)) {
        return None;
    }
    let mut others: Vec<(String, Option<String>)> = std::fs::read_dir(modules)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .filter(|p| has_modules(p))
        .filter_map(|p| Some((p.file_name()?.to_str()?.to_string(), pkgbase(&p))))
        .collect();
    if others.is_empty() {
        return None;
    }
    others.sort();
    let installed = package.and_then(|want| {
        others
            .iter()
            .rev()
            .find(|(_, base)| base.as_deref() == Some(want))
            .map(|(name, _)| name.clone())
    });
    Some(Kernel {
        running: release.to_string(),
        package: package.map(str::to_string),
        installed,
    })
}

/// Whether the running kernel was replaced: on start and after every change, deduplicated,
/// told only between transactions (an upgrade half done is not read, and a hook that puts the
/// old modules back, as kernel-modules-hook does, has had its turn). Watches the modules
/// folder, the running kernel's own folder (its `kernel/` going) and pacman's database folder
/// (the lock going).
pub fn restart_needed() -> impl Stream<Item = Option<Kernel>> {
    crate::stream::channel(1, async |mut out| {
        let release = release();
        let modules = Path::new(MODULES);
        let own = modules.join(&release);
        // Read now, while the folder is surely there.
        let package = pkgbase(&own);
        let Ok(ino) = Inotify::init() else {
            log::warn!("upgrade: no inotify; a replaced kernel is not told");
            return std::future::pending().await;
        };
        let Ok(mut events) = ino.into_event_stream([0u8; 4096]) else {
            return std::future::pending().await;
        };
        let changes = WatchMask::CREATE
            | WatchMask::DELETE
            | WatchMask::MOVED_FROM
            | WatchMask::MOVED_TO
            | WatchMask::DELETE_SELF
            | WatchMask::MOVE_SELF;
        let mut last: Option<Option<Kernel>> = None;
        loop {
            // Watched again each time: the kernel's own folder may have gone and come back
            // (the same kernel reinstalled), and a watch on a deleted folder ends.
            let mut w = events.watches();
            let _ = w.add(modules, changes);
            let _ = w.add(&own, changes);
            if let Some(db) = LOCK.parent() {
                let _ = w.add(db, WatchMask::CREATE | WatchMask::DELETE);
            }
            if !transaction_running() {
                let now = replaced(modules, &release, package.as_deref());
                if last.as_ref() != Some(&now) {
                    last = Some(now.clone());
                    if out.send(now).await.is_err() {
                        return;
                    }
                }
            }
            if events.next().await.is_none() {
                return;
            }
            // The rest of the burst, until the folders are quiet.
            loop {
                match tokio::time::timeout(QUIET, events.next()).await {
                    Err(_) => break,
                    Ok(None) => return,
                    Ok(Some(_)) => {}
                }
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kernel(root: &Path, release: &str, base: &str) {
        let d = root.join(release);
        std::fs::create_dir_all(d.join("kernel")).unwrap();
        std::fs::write(d.join("pkgbase"), format!("{base}\n")).unwrap();
    }

    /// The running kernel's modules there: nothing to tell. Upgraded (its folder gone, the
    /// package's new one there): told with the new release. Only a leftover folder (DKMS)
    /// counts as gone too. No modules anywhere: nothing told.
    #[test]
    fn a_replaced_kernel_is_found_with_its_successor() {
        let root = std::env::temp_dir().join(format!("kestrel-upgrade-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let running = "7.3.6-3-cachyos";
        let pkg = Some("linux-cachyos");
        assert_eq!(replaced(&root, running, pkg), None, "no modules at all");
        kernel(&root, running, "linux-cachyos");
        kernel(&root, "6.12.60-1-lts", "linux-lts");
        assert_eq!(replaced(&root, running, pkg), None, "still there");
        std::fs::remove_dir_all(root.join(running).join("kernel")).unwrap();
        kernel(&root, "7.3.7-1-cachyos", "linux-cachyos");
        let want = Kernel {
            running: running.into(),
            package: Some("linux-cachyos".into()),
            installed: Some("7.3.7-1-cachyos".into()),
        };
        assert_eq!(
            replaced(&root, running, pkg),
            Some(want.clone()),
            "leftover"
        );
        std::fs::remove_dir_all(root.join(running)).unwrap();
        assert_eq!(replaced(&root, running, pkg), Some(want), "gone");
        // The package not known: told, without a successor named.
        assert_eq!(
            replaced(&root, running, None).and_then(|k| k.installed),
            None
        );
        let _ = std::fs::remove_dir_all(&root);
    }
}
