//! What the shell remembers between runs, in one file: `$XDG_STATE_HOME/kestrel/state.toml`,
//! one table per owner (`[tray]`, `[emoji]`, `[files]`, `[launcher]`, `[toggles]`, `[clocks]`, `[agents]`, `[ci]`). Never the user's
//! settings: those are config.toml. Written whole and atomically (a temporary file renamed
//! over it), so a crash mid-write never leaves it half written. The loose files kestrel used
//! before are read once and removed.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
#[cfg(not(any(test, feature = "test-paths")))]
use std::sync::{LazyLock, Mutex};

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct State {
    /// The form this file is in (`FORM`): a later kestrel that changes a part's shape reads
    /// the old one by it, and a file from a newer kestrel than this one is said, not silently
    /// read as if it were this one's (STRUCTURE-AUDIT 2026-12-17 #8).
    pub form: u32,
    pub tray: Tray,
    pub emoji: Emoji,
    pub files: Files,
    pub command: Launcher,
    pub toggles: Toggles,
    /// Apps that have sent notifications (for Settings > Notifications).
    pub notifiers: BTreeSet<String>,
    /// Apps muted for a while from a notification's options (app → when it lapses, seconds
    /// since 1970): dropped as `[notifications] muted` ones are until then.
    pub muted_until: BTreeMap<String, u64>,
    /// The colours in use, as the seed they were made from: the prompt process (prompt.rs)
    /// draws with the same colours as the shell.
    pub look: Look,
    /// The timer, stopwatch and alarms (`crate::clocks`), so a restarted shell keeps them.
    pub clocks: crate::clocks::Clocks,
    pub power: Power,
    pub health: Health,
    pub agents: Agents,
    pub ci: Ci,
    /// config.toml's one-time migrations that have run their course (`config::migrate`: done
    /// once Settings wrote the file in today's terms), so a choice the user makes again sticks.
    pub migrated: BTreeSet<String>,
}

/// The coding agents' notices (`app::agent_sessions`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Agents {
    /// Per account, the 5-hour plan-limit notice last told (80 or 95) and when the window it
    /// was about resets (seconds since 1970), so a restart does not tell it again.
    pub limits_told: BTreeMap<String, (u8, u64)>,
    /// Every Claude Code folder a running Claude Code session was seen using
    /// (`agents::Snapshot::config_dirs`): the ones `kestrel agent setup` connects.
    pub config_dirs: Vec<String>,
    /// Each session's finished turn the user has seen (`app::attention`: "Seen" in a triage run, or
    /// its window in front), by session id: when that turn ended (ms since 1970), so a restart
    /// does not put it in the queue again. A session that ended is let go.
    pub seen: BTreeMap<String, u64>,
}

/// The repositories' checks (`app::attention`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Ci {
    /// Per repository ("owner/name"), the failed run the user opened from the island: it leaves the
    /// island, and a restart does not bring it back. One per repository, overwritten.
    pub seen: BTreeMap<String, u64>,
}

/// System health notices (`app::alerts::low_space`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Health {
    /// Each path whose low disk space was told: the share free then (0 to 1) and when (seconds
    /// since 1970), so a restart or a reboot does not tell it again unless it got worse.
    pub disk: BTreeMap<String, (f64, u64)>,
    /// The boot (the kernel's boot id) whose replaced kernel was told, so a restart of the
    /// shell does not tell it again.
    pub restart_told: String,
}

/// Power by source (`app::power`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Power {
    /// Power saver is on because the battery reached `[power] saver_at`, not by choice: it is
    /// not kept as the battery's own mode when the charger comes.
    pub saver_by_itself: bool,
}

/// A colour seed (theme::Seed) as it is kept.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Look {
    pub hue: f32,
    pub chroma: f32,
    pub coverage: f32,
    pub source: Option<u32>,
    /// The shell's frost tint over the wallpaper (`theme::material::frost_tint`), for the
    /// prompt process's card to be the shell's.
    pub tint: Option<f32>,
}

/// Control-centre switches kestrel itself holds, so a restarted shell puts them back as they
/// were (Wi-Fi, Bluetooth, power mode and VPNs live in the system and keep themselves).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Toggles {
    pub dnd: bool,
    pub caffeine: bool,
    pub night_light: bool,
    /// Airplane mode: what was on before it (Wi-Fi, Bluetooth), put back when it ends.
    pub airplane: Option<(bool, bool)>,
    /// Present, while it holds: what was before it, put back when it ends.
    pub present: Option<Presenting>,
    /// Do not disturb ends by itself at this time (seconds since 1970); None: until turned off.
    pub dnd_until: Option<u64>,
    /// Caffeine ends by itself at this time (seconds since 1970); None: until turned off.
    pub caffeine_until: Option<u64>,
    /// Desk › Now's lyrics turned off (its "Lyrics" switch): none shown, none asked for.
    pub lyrics_off: bool,
}

/// What was before Present (P17): Do not disturb, night light, and the screens' layout (by
/// their EDIDs), so ending it after a restart still puts the user's own layout back.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Presenting {
    pub dnd: bool,
    pub night_light: bool,
    pub before: crate::services::displays::Layout,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Tray {
    /// Apps kept in the bar (their ids).
    pub pinned: BTreeSet<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Emoji {
    /// Most recent first.
    pub recent: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Files {
    /// Where the file picker was last used (by an app with no id).
    pub last_folder: Option<String>,
    /// Where each app last used the file picker (app id → folder), as macOS remembers per app:
    /// one folder for all sent every app and site to wherever any was last (2026-12-03).
    pub last_by_app: BTreeMap<String, String>,
    /// How each folder was last sorted (folder → "name", "modified-desc", …).
    pub sort: BTreeMap<String, String>,
    /// Hidden files shown (GTK's chooser keeps its "show-hidden" the same way).
    pub hidden: bool,
    /// Shown as a grid of thumbnails, not a list.
    pub grid: bool,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Launcher {
    /// How often each app was launched (desktop id → count): the old record, read once into
    /// `used` and then left empty.
    pub launches: BTreeMap<String, u32>,
    /// Each app's use as it fades (desktop id → (score, when it was last counted, seconds since
    /// 1970)): a launch adds one, and a score halves every week unused (Firefox's frecency
    /// in short), so what is used now ranks over what was used much, long ago.
    #[serde(default)]
    pub used: BTreeMap<String, (f32, u64)>,
    /// What was typed (lowercased) → the app launched for it, the last time: the same words
    /// put it first again (macOS 26 Spotlight's learned abbreviations).
    #[serde(default)]
    pub learned: BTreeMap<String, String>,
    /// The last things acted on from the Command surface, newest first (U8): shown with
    /// nothing typed, so returning or repeating is Super then Enter.
    #[serde(default)]
    pub recent: Vec<Recent>,
    /// The apps hidden from Command's All (desktop ids): an app's menu, "Hide from Command";
    /// the Apps chip still finds them, and their menu shows them again.
    #[serde(default)]
    pub hidden: BTreeSet<String>,
}

/// One thing acted on from the Command surface, kept by what finds it again (never a clip's
/// text: a clip by its number in the history, which is sealed).
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Recent {
    /// A window, by its address (this session's) and its app's class.
    Window { address: String, class: String },
    /// A git project, by its folder and name.
    Project { dir: PathBuf, name: String },
    /// One of the registry's commands, by its title.
    Verb { title: String },
    /// A Settings page, by its slug.
    Setting { page: String },
    /// A panel's row, by its `toggle` name.
    Panel { name: String },
    /// A switch, by its name.
    Switch { name: String },
    /// A timer, focus or alarm, as typed ("timer 25m").
    Clock { line: String },
    /// A command line run.
    Run { line: String },
    /// A link, by its key or name, with the words typed for it.
    Link { name: String, args: String },
    /// A clipboard history entry, by its number.
    Clip { id: u64 },
}

/// The form this kestrel writes (`State::form`).
pub const FORM: u32 = 1;

fn path() -> PathBuf {
    crate::config::state_dir().join("state.toml")
}

#[cfg(not(any(test, feature = "test-paths")))]
static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| Mutex::new(load()));

// Tests: each its own state. libtest runs every test on a thread of its own, so a state shared
// by the process let one test's Do not disturb or focus session start in another's `App`
// (its banners held: `a_fullscreen_app_is_not_interrupted` failed now and then).
#[cfg(any(test, feature = "test-paths"))]
thread_local! {
    static STATE: std::cell::RefCell<State> = std::cell::RefCell::new(load());
}

/// `f` with the state, to read or change.
#[cfg(not(any(test, feature = "test-paths")))]
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    let mut s = STATE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    f(&mut s)
}

#[cfg(any(test, feature = "test-paths"))]
fn with<T>(f: impl FnOnce(&mut State) -> T) -> T {
    STATE.with(|s| f(&mut s.borrow_mut()))
}

fn load() -> State {
    // Tests keep it in memory only: never the user's file, never a file at all.
    if cfg!(any(test, feature = "test-paths")) {
        return State::default();
    }
    match std::fs::read_to_string(path()) {
        Ok(s) => read(&s),
        Err(_) => {
            let s = migrate();
            save(&s);
            s
        }
    }
}

/// The state in `text`, table by table: a part that no longer reads (a field whose type
/// changed, a hand edit gone wrong) is that part's default and the rest is kept. One bad value
/// used to make the whole file the default, and the next save wrote that over it: the pins,
/// the counts, the record of which migrations had run (so they ran again: STRUCTURE-AUDIT
/// 2026-12-17 #8). Text that is not TOML at all is kept beside it as `state.toml.unreadable`
/// (the shell starts fresh rather than not at all), and said.
fn read(text: &str) -> State {
    let table: toml::Table = match text.parse() {
        Ok(t) => t,
        Err(e) => {
            let kept = path().with_extension("toml.unreadable");
            let _ = std::fs::write(&kept, text);
            log::error!("state.toml is not TOML ({e}); kept as {}", kept.display());
            return State::default();
        }
    };
    if let Some(f) = table.get("form").and_then(toml::Value::as_integer)
        && f > i64::from(FORM)
    {
        log::warn!(
            "state.toml is in form {f}, newer than this kestrel's ({FORM}): what it reads may be \
             incomplete"
        );
    }
    if let Ok(s) = State::deserialize(table.clone()) {
        return s;
    }
    let mut good = toml::Table::new();
    for (k, v) in table {
        let one = toml::Table::from_iter([(k.clone(), v)]);
        match State::deserialize(one.clone()) {
            Ok(_) => good.extend(one),
            Err(e) => log::warn!("state.toml: [{k}] no longer reads ({e}); it starts fresh"),
        }
    }
    State::deserialize(good).unwrap_or_default()
}

/// The loose files of earlier versions, folded in once and removed.
fn migrate() -> State {
    let dir = crate::config::state_dir();
    let read = |name: &str| std::fs::read_to_string(dir.join(name)).ok();
    let mut s = State::default();
    if let Some(t) = read("tray-pins") {
        s.tray.pinned = t
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
    }
    if let Some(t) = read("emoji-recent") {
        s.emoji.recent = t
            .lines()
            .filter(|l| !l.is_empty())
            .map(String::from)
            .collect();
    }
    if let Some(t) = read("files-last-folder") {
        let t = t.trim();
        if !t.is_empty() {
            s.files.last_folder = Some(t.to_string());
        }
    }
    if let Some(t) = read("launches") {
        s.command.launches = t
            .lines()
            .filter_map(|l| {
                let (n, id) = l.split_once(' ')?;
                Some((id.to_string(), n.parse().ok()?))
            })
            .collect();
    }
    for name in ["tray-pins", "emoji-recent", "files-last-folder", "launches"] {
        let _ = std::fs::remove_file(dir.join(name));
    }
    s
}

fn save(s: &State) {
    if cfg!(any(test, feature = "test-paths")) {
        return;
    }
    let s = State {
        form: FORM,
        ..s.clone()
    };
    let Ok(body) = toml::to_string_pretty(&s) else {
        return;
    };
    if let Err(e) = crate::services::files::write_atomic(&path(), body.as_bytes()) {
        log::warn!("state.toml: {e}");
    }
}

/// The state as it is on disk now, for another kestrel process (the prompts) that only reads
/// it: it never writes, so it can never overwrite what the shell keeps.
pub fn read_fresh() -> State {
    std::fs::read_to_string(path())
        .ok()
        .and_then(|s| toml::from_str(&s).ok())
        .unwrap_or_default()
}

/// Reads the remembered state.
pub fn get<T>(f: impl FnOnce(&State) -> T) -> T {
    with(|s| f(s))
}

/// Changes it and writes it out (only when something really changed). The change is seen at
/// once; the file is written by the disk writer (`crate::disk`), in order, off the UI thread.
pub fn update(f: impl FnOnce(&mut State)) {
    // Queued while the state is held, so the writes reach the disk in the order made.
    with(|s| {
        let before = s.clone();
        f(s);
        if *s != before {
            let now = s.clone();
            crate::disk::write(move || save(&now));
        }
    });
}

#[cfg(test)]
mod tests {
    #[test]
    fn round_trips_through_toml() {
        let mut s = super::State::default();
        s.tray.pinned.insert("vesktop".into());
        s.emoji.recent = vec!["😀".into()];
        s.files.last_folder = Some("/home/a/Pictures".into());
        s.command.launches.insert("kitty.desktop".into(), 3);
        let text = toml::to_string_pretty(&s).unwrap();
        assert_eq!(toml::from_str::<super::State>(&text).unwrap(), s);
    }

    /// A file from before still reads: its `[clipboard]` table (pins by cliphist id, from
    /// before the history was kestrel's own) is left out, and the rest is kept.
    #[test]
    fn an_old_clipboard_table_is_ignored() {
        let s: super::State =
            toml::from_str("[clipboard]\npinned = [\"12\"]\n\n[emoji]\nrecent = [\"x\"]\n")
                .unwrap();
        assert_eq!(s.emoji.recent, ["x"]);
    }

    /// One part that no longer reads costs that part only: the pins, the migrations' record
    /// and the rest are kept (it used to cost the whole file).
    #[test]
    fn a_bad_part_costs_only_itself() {
        let s = super::read(
            "migrated = [\"bar-clock\"]\n\n[emoji]\nrecent = 7\n\n[tray]\npinned = [\"nm\"]\n",
        );
        assert!(s.emoji.recent.is_empty());
        assert!(s.tray.pinned.contains("nm"));
        assert!(s.migrated.contains("bar-clock"));
    }
}
