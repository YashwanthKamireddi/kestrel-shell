//! The notification history, kept across restarts (ii saves it to a file, Noctalia has its
//! `notification_history_store`): what came in, in `~/.local/state/kestrel/notifications.json`.
//! Kept: the app, its icon, the title and message, a picture that is a file, the time, its
//! actions, and the id counter.
//!
//! The file is sealed with the history key (`services::vault`): messages and one-time codes
//! sit in it, on a disk the other system on this machine can read. Until the keyring gives the
//! key the history is kept in memory only and nothing is written; once it does, the file is
//! read, what came in meanwhile added after it, and the whole written sealed ([`unlocked`]).
//! A file from before sealing is read once and written sealed over; a file that does not open
//! is left as it is and nothing is saved over it.
//!
//! A restart of the shell alone (the same boot): the apps are still running and still know
//! their notifications by id (to close one, update it, hear its buttons), so each keeps its id
//! and its buttons, and new ids go on from the last one given (an app's id given again would
//! update the wrong one). After a reboot nothing answers them: only kestrel's own actions (open
//! a recording, a screenshot) are kept, and ids start afresh.
//!
//! Notifications are temporary by default (docs/research/WORLD-UX-2026-12-15.md §1 #12: Arc's
//! archive of what was not looked at, GNOME's "remove notifications that are no longer
//! valid"): an ordinary one stays in the Desk's list while unread, and once read for `HOLD`
//! more; then it is history, still here and on disk, found by the Notifications page's search
//! (`needs_him`). What needs the user stays: a failure (critical) and one with a button of its own
//! not yet pressed (a pressed one goes, `App::note`). Each is read when the Notifications page
//! first shows it (`read_now`), and when is kept with it in the file, so a restart keeps it.

use crate::services::notifications::{Image, Notification, Own};
use crate::services::vault::{self, Key};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Mutex;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Restored entries take ids from here up, apart from the apps' (from 1) and kestrel's own
/// (down from the top), so nothing collides after a restart.
const RESTORED: u32 = 0x4000_0000;

/// The list the shell keeps, history included (past it the oldest history goes first, then
/// the oldest of the rest: `trim`).
const MOST: usize = 50;

/// How long a notification stays in the list once read (Arc archives a tab not looked at for
/// 12 h).
pub const HOLD: Duration = Duration::from_secs(12 * 3600);

/// When each notification was first read (seconds since 1970), by its id; one not here is
/// unread.
static READ: Mutex<Option<HashMap<u32, u64>>> = Mutex::new(None);

fn with_read<T>(f: impl FnOnce(&mut HashMap<u32, u64>) -> T) -> T {
    let mut r = READ
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(r.get_or_insert_with(HashMap::new))
}

fn secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

/// The Notifications page shows `list` now: each not read before is read from now; what is
/// kept for notifications gone is let go.
pub fn read_now(list: &[Notification]) {
    let now = secs(SystemTime::now());
    with_read(|r| {
        r.retain(|id, _| list.iter().any(|n| n.id == *id));
        for n in list {
            r.entry(n.id).or_insert(now);
        }
    });
}

/// Notification `id` came again (a new one, or an app's update saying something new): unread.
pub fn came(id: u32) {
    with_read(|r| r.remove(&id));
}

/// kestrel's own buttons that ask something of the user (a page to open about a failure, a log, a
/// restart, a sign-in); the others (open, copy, save, edit a file it made) are a record's.
const ASKING: [&str; 6] = [
    "kestrel-settings:",
    "kestrel-log:",
    "kestrel-crash:",
    "kestrel-mic-on",
    "kestrel-restart",
    "kestrel-portal:",
];

/// Whether `n` still needs the user at `now`, and so stays in the Desk's list; else it is history.
/// A failure (critical urgency), one with a button of its own the user has not pressed (an app's, or
/// one of kestrel's that asks: `ASKING`), one not yet read, and one read less than `HOLD` ago
/// stay.
pub fn needs_him(n: &Notification, now: SystemTime) -> bool {
    let asks = n.actions.iter().any(|(key, _)| {
        key != "default"
            && (!key.starts_with("kestrel-") || ASKING.iter().any(|a| key.starts_with(a)))
    });
    let read = with_read(|r| r.get(&n.id).copied());
    let current = read.is_none_or(|at| secs(now).saturating_sub(at) < HOLD.as_secs());
    n.urgency >= 2 || asks || current
}

/// Keeps `list` to `MOST`: past it, the oldest history goes first (an agent's own notice is
/// live, never history), then the oldest of the rest.
pub fn trim(list: &mut Vec<Notification>) {
    let now = SystemTime::now();
    while list.len() > MOST {
        let at = list
            .iter()
            .position(|n| !n.own.agent() && !needs_him(n, now))
            .unwrap_or(0);
        list.remove(at);
    }
}

/// The file: the boot it was written in, the last id given, the list.
#[derive(Serialize, Deserialize)]
struct Store {
    boot: String,
    last: u32,
    list: Vec<Saved>,
}

/// What is on disk: the store, or the plain list kept before ids and boots were (read once).
#[derive(Deserialize)]
#[serde(untagged)]
enum OnDisk {
    Store(Store),
    List(Vec<Saved>),
}

#[derive(Clone, Serialize, Deserialize)]
struct Saved {
    /// The id its app gave it (0 in files from before ids were kept).
    #[serde(default)]
    id: u32,
    #[serde(default)]
    desktop: String,
    #[serde(default)]
    resident: bool,
    app: String,
    app_icon: String,
    summary: String,
    body: String,
    picture: Option<String>,
    actions: Vec<(String, String)>,
    urgency: u8,
    /// Seconds since 1970.
    time: u64,
    /// The spec's `category` hint (none in files from before it was kept).
    #[serde(default)]
    category: String,
    /// kestrel's own agent notice, what it was about ("waiting", "done", "failed";
    /// `notifications::Own`), none for anything else.
    #[serde(default)]
    agent: Option<String>,
    /// When it was first read (seconds since 1970, `READ`); none while unread, and in files
    /// from before it was kept.
    #[serde(default)]
    read: Option<u64>,
}

/// `own` as kept in the file.
fn own_word(own: Own) -> Option<String> {
    match own {
        Own::None => None,
        Own::AgentWaiting => Some("waiting".into()),
        Own::AgentDone => Some("done".into()),
        Own::AgentFailed => Some("failed".into()),
        Own::Capture => Some("capture".into()),
    }
}

/// A kept entry's tag. Files from before the tag kept kestrel's agent notices with only their
/// `kestrel-agent:` button: read once as a finished turn's (none of them comes through Do not
/// disturb again; each stays off the Notifications rows as before).
fn own_of(s: &Saved) -> Own {
    match s.agent.as_deref() {
        Some("waiting") => Own::AgentWaiting,
        Some("failed") => Own::AgentFailed,
        Some("capture") => Own::Capture,
        Some(_) => Own::AgentDone,
        None if s.app == "kestrel"
            && s.actions
                .iter()
                .any(|(k, _)| k.starts_with("kestrel-agent:")) =>
        {
            Own::AgentDone
        }
        None => Own::None,
    }
}

/// Whether the file may be written.
enum Disk {
    /// The keyring has not given the key: kept in memory only.
    Waiting,
    /// Read with the key (or there was none): saved sealed on every change.
    Ready,
    /// It does not open or parse (why): left as it is, nothing saved over it.
    Unreadable(String),
}

static DISK: Mutex<Disk> = Mutex::new(Disk::Waiting);

/// The file the history is kept in (the lock screen watches it: `lock::notes`).
pub fn file() -> Option<std::path::PathBuf> {
    if cfg!(any(test, feature = "testing")) {
        return Some(crate::config::state_dir().join("notifications.json"));
    }
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            std::env::var_os("HOME").map(|h| std::path::PathBuf::from(h).join(".local/state"))
        })?;
    Some(base.join("kestrel").join("notifications.json"))
}

/// This boot's identity (the kernel's random boot id): a store written in it was written while
/// the apps that sent its notifications may still be running.
fn boot() -> String {
    std::fs::read_to_string("/proc/sys/kernel/random/boot_id")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// The history as last saved, read with the key (`vault::key`): None when there is none yet;
/// Err (why) when there is no key, or the file does not open or parse. Blocking.
pub fn read_saved() -> Result<Option<Kept>, String> {
    let key = vault::key().ok_or("the keyring has not given the history key")?;
    let Some(f) = file() else { return Ok(None) };
    read_from(&f, &key)
}

/// The history as last saved: the boot it was written in, the last id given, the list
/// (opaque: it is restored by [`unlocked`]).
#[derive(Clone)]
pub struct Kept {
    boot: String,
    last: u32,
    list: Vec<Saved>,
}

/// Its size only: the messages stay out of any log.
impl std::fmt::Debug for Kept {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Kept({} notifications)", self.list.len())
    }
}

fn read_from(f: &std::path::Path, key: &Key) -> Result<Option<Kept>, String> {
    let bytes = match std::fs::read(f) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e.to_string()),
    };
    // A file from before sealing reads as it is (and is written sealed next).
    let json = vault::open(key, bytes)?.into_inner();
    Ok(Some(
        match serde_json::from_slice::<OnDisk>(&json).map_err(|e| e.to_string())? {
            OnDisk::Store(s) => Kept {
                boot: s.boot,
                last: s.last,
                list: s.list,
            },
            OnDisk::List(l) => Kept {
                boot: String::new(),
                last: 0,
                list: l,
            },
        },
    ))
}

/// The history as last saved, oldest first, to show only (the lock screen): the id counter is
/// the shell's alone. Empty when it can't be read (said).
pub fn list() -> Vec<Notification> {
    match read_saved() {
        Ok(Some(s)) => {
            let same = same_boot(&s.boot);
            restore(s.list, same, &HashSet::new())
        }
        Ok(None) => Vec::new(),
        Err(why) => {
            log::error!("notification history: not shown: {why}");
            Vec::new()
        }
    }
}

fn same_boot(b: &str) -> bool {
    let now = boot();
    !now.is_empty() && b == now
}

/// The keyring gave the key and the file was read (`read_saved`, off the UI thread): what came
/// in since the start (`current`) goes after it, and from now on the history is saved. A file
/// that did not open is left as it is and never saved over. In the same boot the id counter
/// goes on from where it was and the restored ids are never given again.
pub fn unlocked(current: &mut Vec<Notification>, read: Result<Option<Kept>, String>) {
    let disk = match read {
        Ok(saved) => {
            if let Some(s) = saved {
                merge(current, s);
            }
            Disk::Ready
        }
        Err(why) => {
            log::error!(
                "notification history: {}: {why}; left as it is, nothing is saved over it",
                file().map(|f| f.display().to_string()).unwrap_or_default()
            );
            Disk::Unreadable(why)
        }
    };
    *DISK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = disk;
}

fn merge(current: &mut Vec<Notification>, s: Kept) {
    let same = same_boot(&s.boot);
    let taken: HashSet<u32> = current.iter().map(|n| n.id).collect();
    // When each was read, by the id it has now (`restore` keeps the order).
    let read: Vec<Option<u64>> = s.list.iter().map(|x| x.read).collect();
    let mut list = restore(s.list, same, &taken);
    with_read(|r| {
        for (n, at) in list.iter().zip(read) {
            if let Some(at) = at {
                r.insert(n.id, at);
            }
        }
    });
    if same {
        crate::services::notifications::resume(
            s.last,
            list.iter().map(|n| n.id).filter(|id| *id < RESTORED),
        );
    }
    list.append(current);
    trim(&mut list);
    *current = list;
}

/// Saved entries as notifications. An app's keeps its id in the same boot (its app may still
/// close or update it by id), unless a notification shown now has that id (`taken`), but not
/// its buttons (see `actions` below); kestrel's own, and
/// everything after a reboot, take ids from `RESTORED` up (kestrel's own ids start again from
/// the top each run) and only kestrel's own buttons.
fn restore(saved: Vec<Saved>, same_boot: bool, taken: &HashSet<u32>) -> Vec<Notification> {
    saved
        .into_iter()
        .enumerate()
        .map(|(k, s)| {
            let theirs = same_boot
                && s.id != 0
                && s.id < RESTORED
                && s.app != "kestrel"
                && !taken.contains(&s.id);
            let own = own_of(&s);
            Notification {
                own,
                desktop: s.desktop,
                id: if theirs { s.id } else { RESTORED + k as u32 },
                app: s.app,
                app_icon: s.app_icon,
                summary: s.summary,
                body: s.body,
                // Only kestrel's own buttons: an app's answer a press through the notification
                // server that showed it, and a restarted server is another one (a new bus
                // name). Apps that check who speaks (Skykeep: kestrel's ids restarted once and
                // a press on another app's notification completed a reminder) drop the old
                // ones' answers, so their buttons did nothing (the user's report 2026-12-24, "Mark as
                // completed" on a reminder from before an update).
                actions: s
                    .actions
                    .into_iter()
                    .filter(|(key, _)| key.starts_with("kestrel-"))
                    .collect(),
                // As it was given (a file, a URI or a theme icon's name), read where it is
                // drawn (`notifications::file_of`).
                image: s.picture.map(Image::Path),
                urgency: s.urgency,
                timeout: 0,
                time: UNIX_EPOCH + Duration::from_secs(s.time),
                sound: Default::default(),
                replaced: false,
                resident: s.resident,
                progress: false,
                transient: false,
                category: s.category,
                // Its sender's connection is gone after a restart: no reply to it.
                sender: String::new(),
                reply: None,
            }
        })
        .collect()
}

/// The file's content for `list`, sealed with `key`.
fn sealed(list: &[Notification], key: &Key) -> Result<Vec<u8>, String> {
    let saved: Vec<Saved> = list
        .iter()
        .map(|n| Saved {
            id: n.id,
            desktop: n.desktop.clone(),
            resident: n.resident,
            app: n.app.clone(),
            app_icon: n.app_icon.clone(),
            summary: n.summary.clone(),
            body: n.body.clone(),
            picture: match &n.image {
                Some(Image::Path(p)) => Some(p.clone()),
                _ => None,
            },
            actions: n.actions.clone(),
            urgency: n.urgency,
            time: n.time.duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs()),
            category: n.category.clone(),
            agent: own_word(n.own),
            read: with_read(|r| r.get(&n.id).copied()),
        })
        .collect();
    let store = Store {
        boot: boot(),
        last: crate::services::notifications::last_id(),
        list: saved,
    };
    let json = serde_json::to_vec(&store).map_err(|e| e.to_string())?;
    vault::seal(key, &json)
}

/// Saves `list`, sealed (written off the caller's thread, replaced whole so a crash never
/// leaves half a file). Nothing is written before the key came, nor over a file that did not
/// open.
pub fn save(list: &[Notification]) {
    match &*DISK
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
    {
        Disk::Waiting => return,
        Disk::Unreadable(why) => {
            log::error!("notification history: not saved, the file does not open ({why})");
            return;
        }
        Disk::Ready => {}
    }
    let (Some(f), Some(key)) = (file(), vault::key()) else {
        return;
    };
    let bytes = match sealed(list, &key) {
        Ok(b) => b,
        Err(e) => {
            log::error!("notification history: not saved: {e}");
            return;
        }
    };
    // In order with the other writes: a thread per save could finish an older save last.
    crate::disk::write(move || {
        if let Err(e) = crate::services::files::write_atomic(&f, &bytes) {
            log::warn!("notification history: {e}");
        }
    });
}

/// A cheap fingerprint of the list and when it was read, to save only when either changed.
pub fn fingerprint(list: &[Notification]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    with_read(|r| {
        for n in list {
            n.id.hash(&mut h);
            n.summary.hash(&mut h);
            n.body.hash(&mut h);
            r.get(&n.id).hash(&mut h);
        }
    });
    h.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn saved(id: u32, app: &str) -> Saved {
        Saved {
            id,
            desktop: String::new(),
            resident: false,
            app: app.into(),
            app_icon: String::new(),
            summary: "s".into(),
            body: String::new(),
            picture: None,
            category: String::new(),
            agent: None,
            actions: vec![
                ("snooze".into(), "Snooze".into()),
                ("kestrel-open".into(), "Open".into()),
            ],
            urgency: 1,
            time: 0,
            read: None,
        }
    }

    /// The same boot: an app's notification keeps its id; kestrel's own takes a restored id.
    /// After a reboot: restored ids. Either way only kestrel's own buttons: the app answered
    /// the server that showed it, which is gone.
    #[test]
    fn ids_are_kept_while_their_apps_can_close_them_and_only_kestrels_buttons() {
        let none = HashSet::new();
        let same = restore(
            vec![saved(7, "Skykeep"), saved(u32::MAX, "kestrel")],
            true,
            &none,
        );
        assert_eq!(same[0].id, 7);
        assert_eq!(
            same[0].actions,
            [("kestrel-open".to_string(), "Open".to_string())]
        );
        assert_eq!(same[1].id, RESTORED + 1);
        let rebooted = restore(vec![saved(7, "Skykeep")], false, &none);
        assert_eq!(rebooted[0].id, RESTORED);
        assert_eq!(
            rebooted[0].actions,
            [("kestrel-open".to_string(), "Open".to_string())]
        );
        // An id given again before the history was read (the key came late) is the new one's.
        let late = restore(vec![saved(7, "Skykeep")], true, &HashSet::from([7]));
        assert_eq!(late[0].id, RESTORED);
    }

    /// A file from before ids were kept (a plain list) still reads.
    #[test]
    fn the_old_plain_list_still_reads() {
        let old = r#"[{"app":"kitty","app_icon":"","summary":"s","body":"","picture":null,"actions":[],"urgency":1,"time":5}]"#;
        assert!(matches!(
            serde_json::from_str::<OnDisk>(old),
            Ok(OnDisk::List(l)) if l.len() == 1 && l[0].id == 0
        ));
    }

    fn temp(name: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-history-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d.join("notifications.json")
    }

    /// Written sealed, read back; a changed byte or another key does not open.
    #[test]
    fn the_history_is_sealed_and_a_changed_file_does_not_open() {
        let f = temp("sealed");
        let key = Key::from_bytes([5; 32]);
        let mut n = restore(vec![saved(3, "Signal")], false, &HashSet::new());
        n[0].body = "Your code is 424242".into();
        let bytes = sealed(&n, &key).unwrap();
        assert!(!bytes.windows(6).any(|w| w == b"424242"));
        std::fs::write(&f, &bytes).unwrap();
        let back = read_from(&f, &key).unwrap().unwrap();
        assert_eq!(back.list[0].body, "Your code is 424242");
        assert!(read_from(&f, &Key::from_bytes([6; 32])).is_err());
        let mut bad = bytes;
        let last = bad.len() - 1;
        bad[last] ^= 1;
        std::fs::write(&f, &bad).unwrap();
        assert!(read_from(&f, &key).is_err());
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    /// A file from before sealing reads, and what is written in its place is sealed.
    #[test]
    fn a_plaintext_history_reads_once_and_is_written_sealed() {
        let f = temp("plain");
        let key = Key::from_bytes([5; 32]);
        let old = r#"{"boot":"x","last":9,"list":[{"id":9,"app":"kitty","app_icon":"","summary":"s","body":"otp 13579","picture":null,"actions":[],"urgency":1,"time":5}]}"#;
        std::fs::write(&f, old).unwrap();
        let read = read_from(&f, &key).unwrap().unwrap();
        assert_eq!(read.last, 9);
        let mut current = Vec::new();
        merge(&mut current, read);
        assert_eq!(current[0].body, "otp 13579");
        std::fs::write(&f, sealed(&current, &key).unwrap()).unwrap();
        let on_disk = std::fs::read(&f).unwrap();
        assert!(on_disk.starts_with(b"KEH1"));
        assert!(!on_disk.windows(5).any(|w| w == b"13579"));
        assert_eq!(
            read_from(&f, &key).unwrap().unwrap().list[0].body,
            "otp 13579"
        );
        let _ = std::fs::remove_dir_all(f.parent().unwrap());
    }

    /// Before the key: nothing is written (the shell's tests never give one).
    #[test]
    fn nothing_is_saved_before_the_key() {
        let f = file().unwrap();
        let before = std::fs::read(&f).ok();
        let mut n = restore(vec![saved(3, "Signal")], false, &HashSet::new());
        n[0].body = "unsaved 8642".into();
        save(&n);
        assert_eq!(std::fs::read(&f).ok(), before);
    }

    /// What came in before the key goes after the saved history, the oldest dropped past 50.
    #[test]
    fn what_came_in_meanwhile_goes_after_the_saved_history() {
        let mut current = restore(vec![saved(1, "new")], false, &HashSet::new());
        current[0].id = 1;
        let s = Kept {
            boot: String::new(),
            last: 0,
            list: (0..MOST).map(|_| saved(0, "old")).collect(),
        };
        merge(&mut current, s);
        assert_eq!(current.len(), MOST);
        assert_eq!(current.last().unwrap().app, "new");
    }
}
