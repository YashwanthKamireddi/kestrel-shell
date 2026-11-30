//! Whether something read from folders on disk is still current: the kernel says when the
//! folders change (inotify), as GIO's `GDesktopAppInfo` watches the applications folders with
//! file monitors and reloads on change (gdesktopappinfo.c, `desktop_file_dir_changed`). A
//! package installed or removed changes the folders it touched, so whatever was read from them
//! is read again; nothing is looked at while nothing changes.
//!
//! Before, the folders' modification times were looked at every five seconds while views ran
//! (GTK's icon theme rule), on a thread started for each look: ~120 `statx` every five seconds,
//! all day (the 2026-11-30 audit, finding 8).
//!
//! One thread waits for every set of folders (`kestrel-stale`, parked in `poll` while nothing
//! changes). A change is gathered until the folders have been quiet for [`QUIET`] (an install
//! writes hundreds of files; at most [`MAX_WAIT`] after the first), then read again on that
//! thread and its result swapped in whole when ready (the callers keep the previous answers
//! until then: they include views drawn on the shell's UI thread, an app's icon in the bar).
//! Once it is in, [`rebuilt`] says so, so what was drawn from the old answers is drawn again.

use std::collections::HashMap;
use std::ffi::OsString;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use inotify::{EventMask, Inotify, WatchDescriptor, WatchMask};

/// How long the folders must be quiet after a change before it is read again.
pub const QUIET: Duration = Duration::from_millis(400);
/// The longest a change waits for quiet (a long install still shows its first apps).
pub const MAX_WAIT: Duration = Duration::from_secs(3);

/// How many times something was read again after its folders changed (`rebuilt`).
static REBUILT: LazyLock<tokio::sync::watch::Sender<u64>> =
    LazyLock::new(|| tokio::sync::watch::Sender::new(0));

/// One item each time something read from folders was read again after they changed and the
/// new answers are in (desktop entries, icons): what was drawn from the old ones is to be drawn
/// again.
pub fn rebuilt() -> impl futures::Stream<Item = ()> + Send + 'static {
    futures::stream::unfold(REBUILT.subscribe(), |mut rx| async move {
        rx.changed().await.ok()?;
        rx.mark_unchanged();
        Some(((), rx))
    })
}

/// A set of folders something was read from: watched from its first `check` on.
pub struct Stamp {
    watched: AtomicBool,
}

impl Stamp {
    pub const fn new() -> Stamp {
        Stamp {
            watched: AtomicBool::new(false),
        }
    }

    /// Keeps what was read from `dirs` current: the first call has them watched (the caller
    /// reads them itself then, having nothing yet); after that, a change in them runs
    /// `rebuild` on the watching thread, which reads again and swaps its result in, and then
    /// [`rebuilt`] tells the shell. The caller never reads again itself, and a call costs one
    /// atomic load. `dirs` is asked again after each change (folders come and go).
    pub fn check(&self, dirs: fn() -> Vec<PathBuf>, rebuild: fn()) {
        if !self.watched.load(Ordering::Acquire) && !self.watched.swap(true, Ordering::AcqRel) {
            watch(dirs, rebuild);
        }
    }
}

impl Default for Stamp {
    fn default() -> Self {
        Stamp::new()
    }
}

/// What changes a folder: an entry made, removed, renamed or written (a desktop entry edited
/// in place), or the folder itself removed or moved.
fn mask() -> WatchMask {
    WatchMask::CREATE
        | WatchMask::DELETE
        | WatchMask::MOVED_FROM
        | WatchMask::MOVED_TO
        | WatchMask::CLOSE_WRITE
        | WatchMask::DELETE_SELF
        | WatchMask::MOVE_SELF
}

/// One set of folders being watched, with its own inotify instance.
struct Watched {
    ino: Inotify,
    dirs: fn() -> Vec<PathBuf>,
    rebuild: fn(),
    /// What each watch is for: any change in that folder (`None`), or only these entries
    /// appearing in it (`Some`: the folder's parent, for a folder in the set not made yet,
    /// such as `~/.icons`; anything else happening in `~` is not a change).
    watches: HashMap<WatchDescriptor, Option<Vec<OsString>>>,
    /// The first and the last change not yet read again.
    changed: Option<(Instant, Instant)>,
}

impl Watched {
    /// Watches the folders `dirs` names now (and stops watching those it no longer names).
    fn sync(&mut self) {
        let mut want: HashMap<PathBuf, Option<Vec<OsString>>> = HashMap::new();
        for d in (self.dirs)() {
            if d.is_dir() {
                want.insert(d, None);
            } else if let (Some(parent), Some(name)) = (d.parent(), d.file_name())
                && parent.is_dir()
            {
                // Already watched whole (it is in the set itself): that covers it.
                if let Some(names) = want
                    .entry(parent.to_path_buf())
                    .or_insert_with(|| Some(Vec::new()))
                {
                    names.push(name.to_os_string());
                }
            }
        }
        let mut watches = self.ino.watches();
        let mut now: HashMap<WatchDescriptor, Option<Vec<OsString>>> = HashMap::new();
        let mut failed = None;
        for (path, filter) in want {
            match watches.add(&path, mask()) {
                // Two paths to one folder (a link) share a watch: any change wins.
                Ok(wd) => match (now.remove(&wd), filter) {
                    (Some(Some(mut a)), Some(b)) => {
                        a.extend(b);
                        now.insert(wd, Some(a));
                    }
                    (Some(_), _) | (None, None) => {
                        now.insert(wd, None);
                    }
                    (None, Some(b)) => {
                        now.insert(wd, Some(b));
                    }
                },
                Err(e) => failed = Some((path, e)),
            }
        }
        if let Some((path, e)) = failed {
            // ENOSPC: the user's inotify watches are used up (fs.inotify.max_user_watches).
            log::warn!("stale: {} not watched: {e}", path.display());
        }
        for wd in self.watches.keys() {
            if !now.contains_key(wd) {
                let _ = watches.remove(wd.clone());
            }
        }
        self.watches = now;
    }

    /// Takes the events waiting; true if any is a change of the set.
    fn read(&mut self, buf: &mut [u8]) -> bool {
        let mut changed = false;
        loop {
            let events = match self.ino.read_events(buf) {
                Ok(events) => events,
                Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => return changed,
                Err(e) => {
                    log::warn!("stale: reading inotify: {e}");
                    return changed;
                }
            };
            let mut any = false;
            for e in events {
                any = true;
                changed |= e.mask.contains(EventMask::Q_OVERFLOW)
                    || e.mask.contains(EventMask::IGNORED)
                    || match self.watches.get(&e.wd) {
                        Some(None) => true,
                        Some(Some(names)) => e.name.is_some_and(|n| names.iter().any(|x| x == n)),
                        None => false,
                    };
            }
            if !any {
                return changed;
            }
        }
    }

    /// When the change being gathered is read again (none: nothing changed).
    fn due(&self) -> Option<Instant> {
        self.changed
            .map(|(first, last)| (last + QUIET).min(first + MAX_WAIT))
    }
}

/// A set of folders and what reads them again (`Stamp::check`'s arguments).
type Set = (fn() -> Vec<PathBuf>, fn());

/// The watching thread's sets, added by `watch` and taken in by the thread.
struct Watcher {
    new: Mutex<Vec<Set>>,
    /// An eventfd that wakes the thread to take in a new set.
    wake: OwnedFd,
}

/// Has `dirs` watched (starting the watching thread with the first set).
fn watch(dirs: fn() -> Vec<PathBuf>, rebuild: fn()) {
    static WATCHER: LazyLock<Option<&'static Watcher>> = LazyLock::new(start);
    let Some(w) = *WATCHER else {
        return;
    };
    if let Ok(mut new) = w.new.lock() {
        new.push((dirs, rebuild));
    }
    let one: u64 = 1;
    // SAFETY: writes 8 bytes from `one` to the eventfd.
    unsafe {
        libc::write(w.wake.as_raw_fd(), (&raw const one).cast(), 8);
    }
}

fn start() -> Option<&'static Watcher> {
    // SAFETY: a new eventfd, owned at once.
    let fd = unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) };
    if fd < 0 {
        log::warn!(
            "stale: no eventfd ({}); folders not watched",
            std::io::Error::last_os_error()
        );
        return None;
    }
    let w: &'static Watcher = Box::leak(Box::new(Watcher {
        new: Mutex::new(Vec::new()),
        // SAFETY: the eventfd just made, owned by nothing else.
        wake: unsafe { OwnedFd::from_raw_fd(fd) },
    }));
    std::thread::Builder::new()
        .name("kestrel-stale".into())
        .spawn(move || run(w))
        .inspect_err(|e| log::warn!("stale: no thread ({e}); folders not watched"))
        .ok()?;
    Some(w)
}

/// The watching thread: parked in `poll` until a folder changes, a change's quiet time ends
/// or a new set comes.
fn run(w: &'static Watcher) {
    let mut sets: Vec<Watched> = Vec::new();
    let mut buf = [0u8; 4096];
    loop {
        let new = w.new.lock().map(|mut n| std::mem::take(&mut *n));
        for (dirs, rebuild) in new.unwrap_or_default() {
            match Inotify::init() {
                Ok(ino) => {
                    let mut s = Watched {
                        ino,
                        dirs,
                        rebuild,
                        watches: HashMap::new(),
                        changed: None,
                    };
                    s.sync();
                    sets.push(s);
                }
                Err(e) => log::warn!("stale: no inotify ({e}); folders not watched"),
            }
        }
        let mut fds: Vec<libc::pollfd> = std::iter::once(w.wake.as_raw_fd())
            .chain(sets.iter().map(|s| s.ino.as_raw_fd()))
            .map(|fd| libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            })
            .collect();
        let now = Instant::now();
        let timeout = sets
            .iter()
            .filter_map(Watched::due)
            .min()
            .map_or(-1, |due| {
                due.saturating_duration_since(now)
                    .as_millis()
                    .try_into()
                    .unwrap_or(i32::MAX)
            });
        // SAFETY: `fds` holds `fds.len()` valid pollfds.
        let n = unsafe { libc::poll(fds.as_mut_ptr(), fds.len() as libc::nfds_t, timeout) };
        if n < 0 && std::io::Error::last_os_error().kind() != std::io::ErrorKind::Interrupted {
            log::warn!(
                "stale: poll: {}; folders no longer watched",
                std::io::Error::last_os_error()
            );
            return;
        }
        if fds[0].revents != 0 {
            let mut count = [0u8; 8];
            // SAFETY: reads the eventfd's 8-byte counter into `count`.
            unsafe {
                libc::read(w.wake.as_raw_fd(), count.as_mut_ptr().cast(), 8);
            }
        }
        let now = Instant::now();
        for (s, fd) in sets.iter_mut().zip(&fds[1..]) {
            if fd.revents != 0 && s.read(&mut buf) {
                s.changed = Some(s.changed.map_or((now, now), |(first, _)| (first, now)));
            }
            if s.due().is_some_and(|due| due <= now) {
                s.changed = None;
                // Folders made by the change are watched before they are read, so a change
                // in them meanwhile is not missed.
                s.sync();
                (s.rebuild)();
                REBUILT.send_modify(|n| *n += 1);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    static REBUILDS: AtomicUsize = AtomicUsize::new(0);
    static DIR: LazyLock<PathBuf> = LazyLock::new(|| {
        std::env::temp_dir().join(format!("kestrel-stale-{}", std::process::id()))
    });

    fn rebuild() {
        REBUILDS.fetch_add(1, Ordering::SeqCst);
    }

    /// The folder, and one under it not made yet (watched through its parent).
    fn dirs() -> Vec<PathBuf> {
        vec![DIR.clone(), DIR.join("later")]
    }

    fn wait_for(n: usize) {
        let end = Instant::now() + Duration::from_secs(10);
        while REBUILDS.load(Ordering::SeqCst) < n {
            assert!(Instant::now() < end, "never read again");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// The first check reads nothing again. A burst of changes in the folder is read again
    /// once, after it has been quiet, on the watching thread, and `rebuilt` says so. A folder
    /// of the set made later is watched from then on. Nothing changing: nothing read again.
    #[test]
    fn a_folder_that_changes_is_read_again_off_the_callers_thread() {
        std::fs::create_dir_all(&*DIR).unwrap();
        let stamp: &'static Stamp = Box::leak(Box::new(Stamp::new()));
        let mut told = REBUILT.subscribe();
        stamp.check(dirs, rebuild);
        stamp.check(dirs, rebuild);
        // Watches in place (made on the watching thread).
        std::thread::sleep(Duration::from_millis(200));
        assert_eq!(REBUILDS.load(Ordering::SeqCst), 0);
        // A burst: read again once, after it.
        let started = Instant::now();
        for i in 0..20 {
            std::fs::write(DIR.join(format!("app{i}.desktop")), b"").unwrap();
        }
        wait_for(1);
        assert!(started.elapsed() >= QUIET, "read before the burst was over");
        assert!(told.has_changed().unwrap(), "and told");
        told.mark_unchanged();
        std::thread::sleep(QUIET * 2);
        assert_eq!(REBUILDS.load(Ordering::SeqCst), 1, "once for the burst");
        // The folder not there before: its appearing is a change, and it is watched after.
        std::fs::create_dir(DIR.join("later")).unwrap();
        wait_for(2);
        std::fs::write(DIR.join("later").join("icon.png"), b"").unwrap();
        wait_for(3);
        // Quiet: nothing more.
        std::thread::sleep(QUIET * 2);
        assert_eq!(REBUILDS.load(Ordering::SeqCst), 3);
        let _ = std::fs::remove_dir_all(&*DIR);
    }
}
