//! What a query finds: apps, open windows, files, paths, links, emoji, clipboard entries,
//! processes and the web, in the order they are shown.

use super::*;

/// A pasted path that exists: "/home/…/a.pdf", "~/Videos", "file:///…" (a file manager's copy,
/// %20 for spaces), in quotes or not. Enter opens it in its default app, a folder in the file
/// manager (xdg-open). One stat, nothing searched.
pub(super) fn pasted_path(q: &str) -> Option<PathBuf> {
    let q = q.trim().trim_matches(|c| c == '\'' || c == '"');
    let q = q.strip_prefix("file://").unwrap_or(q);
    if !(q.starts_with('/') || q.starts_with("~/") || q == "~") {
        return None;
    }
    let q = if q.contains('%') {
        crate::services::open::percent_decode(q)
    } else {
        q.to_string()
    };
    let p = match q.strip_prefix('~') {
        Some(rest) => PathBuf::from(std::env::var("HOME").ok()?).join(rest.trim_start_matches('/')),
        None => PathBuf::from(q),
    };
    p.exists().then_some(p)
}

pub fn entries<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    let q = st.query.trim();
    // A script's lines only: every word typed in the line, in the script's order.
    if let Some((_, lines, _)) = &st.dmenu {
        let words: Vec<String> = q.split_whitespace().map(str::to_lowercase).collect();
        return lines
            .iter()
            .filter(|l| {
                let l = l.to_lowercase();
                words.iter().all(|w| l.contains(w.as_str()))
            })
            .take(MAX_RESULTS)
            .map(|l| Entry::Line(l.as_str()))
            .collect();
    }
    // A window's actions, narrowed by what is typed (gone with the window).
    if let Some((address, _, _)) = &st.actions {
        let Some(w) = live.windows.iter().find(|w| w.address == *address) else {
            return Vec::new();
        };
        return crate::panels::window_menu::list(w, &live.workspaces)
            .into_iter()
            .filter(|d| q.is_empty() || apps::score_contains(q, &d.title(w)).is_some())
            .map(|d| Entry::WindowDo(w, d))
            .collect();
    }
    // A pasted path: just that, to open (before "/" means a search by name).
    if let Some(p) = pasted_path(q) {
        return vec![Entry::File(p)];
    }
    let know = convert::Know {
        zones: &st.zones,
        rates: st.rates.as_ref(),
        rates_error: st.rates_error.as_deref(),
        h12: live.h12,
        now: jiff::Timestamp::now(),
    };
    if let Some(expr) = q.strip_prefix('=') {
        return answer(expr, &know)
            .map(|a| vec![Entry::Calc(a)])
            .unwrap_or_default();
    }
    if let Some(filter) = q.strip_prefix(':') {
        let filter = filter.trim().to_lowercase();
        return st
            .clips
            .iter()
            .flatten()
            .filter(|c| filter.is_empty() || c.preview.to_lowercase().contains(&filter))
            .take(MAX_RESULTS)
            .map(Entry::Clip)
            .collect();
    }
    // Saved texts: by name or by what they say.
    if let Some(f) = q.strip_prefix(';') {
        let f = f.trim().to_lowercase();
        return live
            .snippets
            .iter()
            .filter(|sn| {
                f.is_empty()
                    || sn.name.to_lowercase().contains(&f)
                    || sn.text.to_lowercase().contains(&f)
            })
            .take(MAX_RESULTS)
            .map(Entry::Snippet)
            .collect();
    }
    if let Some(f) = q.strip_prefix('.') {
        let f = f.trim().to_lowercase();
        return EMOJI
            .lines()
            .filter_map(|l| l.split_once(' '))
            .filter(|(_, name)| {
                // "smile" finds "smiling" too: a word also matches without its last letter.
                f.is_empty()
                    || f.split_whitespace().all(|w| {
                        name.contains(w) || (w.len() > 3 && name.contains(&w[..w.len() - 1]))
                    })
            })
            .take(MAX_RESULTS)
            .map(|(e, n)| Entry::Emoji(e, n))
            .collect();
    }
    if let Some(term) = q.strip_prefix('?') {
        let term = term.trim();
        return if term.is_empty() {
            vec![]
        } else {
            vec![Entry::Web(term.to_string())]
        };
    }
    if q.starts_with('/') {
        return if st.files.0 == q {
            st.files.1.iter().cloned().map(Entry::File).collect()
        } else {
            vec![]
        };
    }
    if let Some(name) = q.strip_prefix('!') {
        // The last list read; while a newer read is on its way, narrowed to what is typed now.
        let name = name.trim().to_lowercase();
        return st
            .procs
            .1
            .iter()
            .filter(|(_, n, _)| n.to_lowercase().contains(&name))
            .map(|(pid, n, mem)| Entry::Process(*pid, n.clone(), *mem))
            .collect();
    }
    if let Some(cmd) = q.strip_prefix('>') {
        let cmd = cmd.trim();
        return if cmd.is_empty() {
            vec![]
        } else {
            vec![Entry::Run(cmd.to_string())]
        };
    }
    let scored: Vec<(i32, &apps::App)> = st
        .apps
        .iter()
        .filter_map(|a| {
            let count = *st.counts.get(&a.id).unwrap_or(&0) as i32;
            // Nothing typed: the apps you use most first, then the rest by name, so the list
            // is never bare (a new install showed only the search field).
            if q.is_empty() {
                return Some((count, a));
            }
            let best = [
                // Letters picked out in order only in the name ("vsc" finds Visual Studio
                // Code); the rest must contain the text as typed.
                apps::score(q, &a.name).map(|v| v * 3),
                apps::score_contains(q, &a.generic),
                apps::score_contains(q, &a.keywords),
                apps::score_contains(q, &a.id).map(|v| v / 2),
            ]
            .into_iter()
            .flatten()
            .max()?;
            Some((best + count.min(50) * 4, a))
        })
        .collect();
    // Settings pages, scored like apps: the page's name like an app's, its everyday words like
    // an app's keywords ("blu" finds Bluetooth, "wifi" Network). Two letters at least: one
    // matched too much.
    let mut found: Vec<(i32, Entry<'_>)> = scored
        .into_iter()
        .map(|(v, a)| (v, Entry::App(a)))
        .collect();
    if q.chars().count() >= 2 {
        let mut pages: Vec<(i32, Entry<'_>)> = crate::panels::settings::Page::all()
            .filter_map(|p| {
                let best = [
                    apps::score_contains(q, p.name()).map(|v| v * 3),
                    apps::score_contains(q, p.words()),
                ]
                .into_iter()
                .flatten()
                .max()?;
                Some((best, Entry::Setting(p)))
            })
            .collect();
        pages.sort_by_key(|p| std::cmp::Reverse(p.0));
        found.extend(pages.into_iter().take(3));
        // The system's switches, the same way: "dnd", "night", "wifi" flip them from here.
        let mut switches: Vec<(i32, Entry<'_>)> = Switch::ALL
            .into_iter()
            .filter_map(|w| {
                let best = [
                    apps::score_contains(q, w.name()).map(|v| v * 3),
                    apps::score_contains(q, w.words()),
                ]
                .into_iter()
                .flatten()
                .max()?;
                Some((best, Entry::Switch(w)))
            })
            .collect();
        switches.sort_by_key(|p| std::cmp::Reverse(p.0));
        found.extend(switches.into_iter().take(2));
        // Things to do, the same way: "airpods", "speakers", "lock", "power saver".
        let mut commands: Vec<(i32, Entry<'_>)> = Command::all(live)
            .into_iter()
            .filter_map(|c| Some((c.score(q)?, Entry::Command(c))))
            .collect();
        commands.sort_by_key(|p| std::cmp::Reverse(p.0));
        found.extend(commands.into_iter().take(3));
    }
    found.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| title(&a.1).cmp(title(&b.1))));
    // After the apps (and what is found like them), in this order: open windows, the apps'
    // own actions, files used lately. Each kind gets a few rows of its own, so a long list of
    // weak app matches never hides the window that was meant.
    let later: Vec<Vec<Entry<'_>>> = if q.chars().count() >= 2 {
        vec![windows(q, live), app_actions(q, st), recent_files(q, st)]
    } else {
        Vec::new()
    };
    let first: Vec<Entry<'_>> = found.into_iter().map(|(_, e)| e).collect();
    // Never a dead end: what was typed can always be run (when it names a program) or looked
    // up on the web, at the bottom, so Enter on a query nothing matched still does something.
    let footer = q.chars().count() >= 2;
    // Not when a result is that program already (btop++ starts btop).
    let word = q.split_whitespace().next().unwrap_or("");
    let exe = footer
        && st.exe
        && !first.iter().take(MAX_RESULTS).any(|e| {
            matches!(e, Entry::App(a)
                if a.exec.split_whitespace().next().and_then(|c| c.rsplit('/').next()) == Some(word))
        });
    // A sum ("2+2") or a conversion ("5 km in mi", "time in tokyo") is answered on top.
    let answered = answer(q, &know);
    let room = MAX_RESULTS
        - usize::from(answered.is_some())
        - if footer { usize::from(exe) + 1 } else { 0 };
    let mut out = fill(first, later, room);
    if exe {
        out.push(Entry::Run(q.to_string()));
    }
    if footer {
        out.push(Entry::Web(q.to_string()));
    }
    // "timer 25m", "stopwatch", "alarm 7:30": started from here, on top.
    if let Some(a) = crate::clocks::parse(q).filter(|a| {
        use crate::clocks::Ask;
        matches!(a, Ask::Timer(_) | Ask::Stopwatch | Ask::Alarm(..))
    }) {
        out.insert(0, Entry::Clock(a));
    }
    if let Some(a) = answered {
        out.insert(0, Entry::Calc(a));
    }
    out
}

/// The answer to `q`: its sum when it is one (it starts with a number or a bracket), else the
/// conversion it asks for.
fn answer(q: &str, know: &convert::Know<'_>) -> Option<convert::Answer> {
    let q = q.trim();
    q.chars()
        .next()
        .filter(|c| c.is_ascii_digit() || matches!(c, '(' | '.' | '-'))
        .and_then(|_| calc(q))
        .map(|v| convert::Answer::new(v, String::new()))
        .or_else(|| convert::convert(q, know))
}

/// The open windows whose title or app matches `q`, best first (the most recently used of
/// equal ones), a few at most: KRunner's Windows runner and GNOME's window search find them the
/// same way. Only the text as typed counts (scattered letters found nearly every title).
fn windows<'a>(q: &str, live: &'a Live) -> Vec<Entry<'a>> {
    const MAX: usize = 3;
    let mut found: Vec<(i32, &crate::services::hyprland::Window)> = live
        .windows
        .iter()
        .filter_map(|w| {
            let best = [
                apps::score_contains(q, &w.title).map(|v| v * 2),
                apps::score_contains(q, &apps::name_for_class(&w.class)).map(|v| v * 2),
                apps::score_contains(q, &w.class),
            ]
            .into_iter()
            .flatten()
            .max()?;
            Some((best, w))
        })
        .collect();
    found.sort_by_key(|(v, w)| (std::cmp::Reverse(*v), w.focus));
    found
        .into_iter()
        .take(MAX)
        .map(|(_, w)| Entry::Window(w))
        .collect()
}

/// Apps' own actions ("New Private Window") that match `q`, a few at most, as KRunner's and
/// Windows' jump lists find them: by the action's own name ("private", three letters at
/// least), by the app's name and then the action's ("firefox priv"), or every action of an
/// app whose name starts with what is typed ("firefox"), below the app itself. The apps used
/// most come first among equals.
fn app_actions<'a>(q: &str, st: &'a State) -> Vec<Entry<'a>> {
    const MAX: usize = 2;
    let long = q.chars().count() >= 3;
    let ql = q.to_lowercase();
    let mut found: Vec<(i32, Entry<'a>)> = Vec::new();
    for a in st.apps.iter().filter(|a| !a.actions.is_empty()) {
        let used = (*st.counts.get(&a.id).unwrap_or(&0) as i32).min(50) * 4;
        let under = (long && a.name.to_lowercase().starts_with(&ql)).then_some(400);
        for act in &a.actions {
            let own = long.then(|| apps::score_contains(q, &act.name)).flatten();
            let pair = q.split_once(' ').and_then(|(app, rest)| {
                let app = apps::score_contains(app, &a.name)?;
                let act = apps::score_contains(rest.trim(), &act.name)?;
                Some((app + act) / 2)
            });
            if let Some(best) = [own, pair, under].into_iter().flatten().max() {
                found.push((best + used, Entry::AppAction(a, act)));
            }
        }
    }
    // Stable: an app's actions keep their own order among equals.
    found.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    found.into_iter().take(MAX).map(|(_, e)| e).collect()
}

/// Files used lately whose name contains `q`, the most recently used first among equals: found
/// by name in the desktop's recently-used list, never by searching the disk (`/` does that).
fn recent_files<'a>(q: &str, st: &State) -> Vec<Entry<'a>> {
    const MAX: usize = 2;
    let mut found: Vec<(i32, &PathBuf)> = st
        .recent
        .iter()
        .filter_map(|p| {
            let name = p.file_name()?.to_string_lossy();
            Some((apps::score_contains(q, &name)?, p))
        })
        .collect();
    found.sort_by_key(|(v, _)| std::cmp::Reverse(*v));
    found
        .into_iter()
        .take(MAX)
        .map(|(_, p)| Entry::File(p.clone()))
        .collect()
}

/// The rows shown, `room` at most: the apps (and what is found like them) first, then each
/// later kind in order. Every kind with matches keeps its rows; the apps give up the room the others need,
/// down to a few of their own.
pub(super) fn fill<'a>(
    first: Vec<Entry<'a>>,
    later: Vec<Vec<Entry<'a>>>,
    room: usize,
) -> Vec<Entry<'a>> {
    /// The apps keep at least this many rows when they have them.
    const KEEP: usize = 3;
    let others: usize = later.iter().map(Vec::len).sum();
    let take = room.saturating_sub(others).max(KEEP.min(room));
    let mut out: Vec<Entry<'a>> = first.into_iter().take(take).collect();
    for kind in later {
        out.extend(kind);
    }
    out.truncate(room);
    out
}

/// An entry's name, for ordering equal scores.
pub(super) fn title<'a>(e: &'a Entry<'_>) -> &'a str {
    match e {
        Entry::App(a) => &a.name,
        Entry::Setting(p) => p.name(),
        Entry::Switch(w) => w.name(),
        Entry::Command(c) => c.panel().unwrap_or(""),
        _ => "",
    }
}

/// Whether `word` is a program on PATH (in the list `programs` read).
pub(super) fn on_path(st: &State, word: &str) -> bool {
    !word.is_empty() && !word.contains('/') && st.programs.contains(word)
}

/// The executable files in the PATH folders, by name (what a shell would run), as dmenu and
/// rofi list them. Blocking: for a background thread.
pub(super) fn programs() -> std::collections::HashSet<String> {
    let Some(path) = std::env::var_os("PATH") else {
        return Default::default();
    };
    std::env::split_paths(&path)
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| {
            // Followed through links (/usr/bin holds many), as a shell's lookup does.
            std::fs::metadata(e.path()).is_ok_and(|m| {
                m.is_file()
                    && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0
            })
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

pub(super) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            b' ' => "+".to_string(),
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// The home folder's files, listed off the UI thread (`services::search::list`).
pub(super) async fn list_files() -> std::sync::Arc<Vec<crate::services::search::Listed>> {
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    std::sync::Arc::new(
        tokio::task::spawn_blocking(move || crate::services::search::list(&home))
            .await
            .unwrap_or_default(),
    )
}

/// The `/` query's files, ranked from the listing (`rank_files`), kept for the query they
/// answer; before the listing is in, the last results narrowed to what still matches, so the
/// list never empties between keystrokes.
pub(super) fn rank_query(st: &mut State) {
    let q = st.query.trim().to_string();
    let Some(term) = q.strip_prefix('/') else {
        return;
    };
    let found = match &st.listed {
        Some(l) => rank_files(l, term, std::time::SystemTime::now()),
        None => {
            let words = words(term);
            st.files
                .1
                .iter()
                .filter(|p| {
                    let name = p
                        .file_name()
                        .map(|n| n.to_string_lossy().to_lowercase())
                        .unwrap_or_default();
                    !words.is_empty() && words.iter().all(|w| name.contains(w.as_str()))
                })
                .cloned()
                .collect()
        }
    };
    st.files = (q, found);
}

fn words(term: &str) -> Vec<String> {
    term.split_whitespace().map(str::to_lowercase).collect()
}

/// The best files for `term` (every word in the name), as Spotlight and Alfred rank them:
/// the whole name or its start first, then words that begin a word of the name, then the
/// user's own folders (Desktop, Documents, Downloads, Pictures, Music, Videos), then what
/// changed lately, then shallower and shorter; ties by path, so the order never changes
/// under the typing.
pub(crate) fn rank_files(
    list: &[crate::services::search::Listed],
    term: &str,
    now: std::time::SystemTime,
) -> Vec<PathBuf> {
    let words = words(term);
    if words.is_empty() {
        return Vec::new();
    }
    let home = PathBuf::from(std::env::var_os("HOME").unwrap_or_default());
    let mine: Vec<PathBuf> = [
        "DESKTOP",
        "DOCUMENTS",
        "DOWNLOAD",
        "PICTURES",
        "MUSIC",
        "VIDEOS",
    ]
    .iter()
    .map(|d| crate::services::xdg::user_dir(d))
    .filter(|d| *d != home)
    .collect();
    let whole = words.join(" ");
    let starts_word = |name: &str, w: &str| {
        name.match_indices(w).any(|(i, _)| {
            i == 0
                || !name[..i]
                    .chars()
                    .next_back()
                    .is_some_and(char::is_alphanumeric)
        })
    };
    let mut scored: Vec<(i64, &crate::services::search::Listed)> = list
        .iter()
        .filter(|l| words.iter().all(|w| l.name.contains(w.as_str())))
        .map(|l| {
            let stem = l.name.rsplit_once('.').map_or(l.name.as_str(), |(s, _)| s);
            let mut score: i64 = 0;
            if stem == whole {
                score += 1000;
            } else if l.name.starts_with(&words[0]) {
                score += 300;
            }
            score += 100 * words.iter().filter(|w| starts_word(&l.name, w)).count() as i64;
            if mine.iter().any(|d| l.path.starts_with(d)) {
                score += 150;
            }
            let age = l
                .modified
                .and_then(|m| now.duration_since(m).ok())
                .map_or(u64::MAX, |d| d.as_secs());
            score += match age {
                a if a < 86_400 => 120,
                a if a < 7 * 86_400 => 80,
                a if a < 30 * 86_400 => 40,
                _ => 0,
            };
            let depth = l
                .path
                .strip_prefix(&home)
                .map_or(20, |p| p.components().count());
            score -= 10 * depth as i64;
            score -= l.name.len() as i64 / 2;
            (score, l)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.path.cmp(&b.1.path)));
    scored
        .into_iter()
        .take(MAX_RESULTS)
        .map(|(_, l)| l.path.clone())
        .collect()
}

/// This user's processes whose name contains `name`, biggest memory first: (pid, name, KiB),
/// read off the UI thread (every process's status file).
pub(super) async fn find_processes(name: String) -> Vec<(u32, String, u64)> {
    tokio::task::spawn_blocking(move || processes(&name))
        .await
        .unwrap_or_default()
}

/// This user's processes whose name contains `name`, biggest memory first: (pid, name, KiB).
fn processes(name: &str) -> Vec<(u32, String, u64)> {
    let uid = unsafe { libc::getuid() };
    let me = std::process::id();
    let name = name.to_lowercase();
    let mut out = Vec::new();
    let Ok(rd) = std::fs::read_dir("/proc") else {
        return out;
    };
    for e in rd.flatten() {
        let Some(pid) = e.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        if pid == me {
            continue;
        }
        let Ok(status) = std::fs::read_to_string(e.path().join("status")) else {
            continue;
        };
        let field = |k: &str| {
            status
                .lines()
                .find(|l| l.starts_with(k))
                .map(|l| l[k.len()..].trim().to_string())
        };
        let owner = field("Uid:")
            .and_then(|u| u.split_whitespace().next().map(str::to_string))
            .and_then(|u| u.parse::<u32>().ok());
        if owner != Some(uid) {
            continue;
        }
        let comm = field("Name:").unwrap_or_default();
        if !name.is_empty() && !comm.to_lowercase().contains(&name) {
            continue;
        }
        let rss = field("VmRSS:")
            .and_then(|v| v.split_whitespace().next().and_then(|n| n.parse().ok()))
            .unwrap_or(0);
        if rss == 0 {
            continue;
        }
        out.push((pid, comm, rss));
    }
    out.sort_by_key(|p| std::cmp::Reverse(p.2));
    out.truncate(MAX_RESULTS);
    out
}

/// A switch's state in words: what it is on with only while it is on.
pub fn status_text(on: bool, with: Option<&str>) -> String {
    match (on, with.filter(|w| !w.is_empty())) {
        (false, _) => "Off".into(),
        (true, None) => "On".into(),
        (true, Some(w)) => format!("On \u{b7} {w}"),
    }
}

/// A system switch the launcher flips: one of the shell's changes (app::Change), so it acts
/// exactly as the control centre's tile does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    Wifi,
    Bluetooth,
    Airplane,
    Dnd,
    NightLight,
    Caffeine,
    GameMode,
}

impl Switch {
    pub const ALL: [Switch; 7] = [
        Switch::Wifi,
        Switch::Bluetooth,
        Switch::Airplane,
        Switch::Dnd,
        Switch::NightLight,
        Switch::Caffeine,
        Switch::GameMode,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Switch::Wifi => "Wi-Fi",
            Switch::Bluetooth => "Bluetooth",
            Switch::Airplane => "Airplane mode",
            Switch::Dnd => "Do not disturb",
            Switch::NightLight => "Night light",
            Switch::Caffeine => "Caffeine",
            Switch::GameMode => "Game mode",
        }
    }

    /// Everyday words it is found by.
    pub fn words(self) -> &'static str {
        match self {
            Switch::Wifi => "wifi wireless internet network",
            Switch::Bluetooth => "bt headphones airpods",
            Switch::Airplane => "flight plane offline radios",
            Switch::Dnd => "dnd quiet silence focus notifications",
            Switch::NightLight => "warm blue light eyes evening",
            Switch::Caffeine => "awake sleep coffee stay on",
            Switch::GameMode => "games gaming performance",
        }
    }

    pub fn icon(self) -> crate::ui::Icon {
        use crate::ui::Icon;
        match self {
            Switch::Wifi => Icon::Wifi,
            Switch::Bluetooth => Icon::Bluetooth,
            Switch::Airplane => Icon::Plane,
            Switch::Dnd => Icon::BellOff,
            Switch::NightLight => Icon::Sunset,
            Switch::Caffeine => Icon::Coffee,
            Switch::GameMode => Icon::Gamepad2,
        }
    }

    /// Whether it is on now, and what it is on with (the network, the device, until when),
    /// read from the shell's live state as the control centre's tile reads it.
    pub fn state(self, cx: &Cx<'_>) -> (bool, Option<String>) {
        match self {
            Switch::Wifi => (cx.net.wifi_enabled, cx.net.ssid.clone()),
            Switch::Bluetooth => {
                let names: Vec<&str> = cx.bt.connected().map(|d| d.name.as_str()).collect();
                let with = match names.len() {
                    0 => None,
                    1 => Some(names[0].to_string()),
                    k => Some(format!("{k} devices")),
                };
                (cx.bt.powered, with)
            }
            Switch::Airplane => (crate::state::get(|s| s.toggles.airplane.is_some()), None),
            Switch::Dnd => (
                cx.dnd,
                crate::state::get(|s| s.toggles.dnd_until)
                    .map(|t| format!("until {}", crate::panels::control::until_text(t))),
            ),
            Switch::NightLight => (
                cx.night_light,
                Some(format!("{} K", cx.config.night_light_temperature)),
            ),
            Switch::Caffeine => (cx.caffeine, None),
            Switch::GameMode => (cx.game_mode, None),
        }
    }

    /// Its row's second line: "On", "Off", or "On · Home" (what it is on with).
    pub fn status(self, cx: &Cx<'_>) -> String {
        let (on, with) = self.state(cx);
        status_text(on, with.as_deref())
    }

    pub fn change(self) -> crate::app::Change {
        use crate::app::Change;
        match self {
            Switch::Wifi => Change::FlipWifi,
            Switch::Bluetooth => Change::FlipBluetooth,
            Switch::Airplane => Change::Airplane,
            Switch::Dnd => Change::Dnd,
            Switch::NightLight => Change::NightLight,
            Switch::Caffeine => Change::Caffeine,
            Switch::GameMode => Change::GameMode,
        }
    }
}

/// The shell's live state the launcher's commands are made from, read from the shell at the
/// moment the list is made (by the view and by the update alike, so row `i` is the same in
/// both): paired devices, sound outputs, networks it can join at once, the power mode.
#[derive(Clone, Debug, Default)]
pub struct Live {
    /// Paired Bluetooth devices: (path, name, connected).
    pub devices: Vec<(String, String, bool)>,
    /// Sound outputs: (node name, what it is, in use).
    pub outputs: Vec<(String, String, bool)>,
    /// Wi-Fi networks in range it can join without a password (saved or open).
    pub networks: Vec<crate::services::network::Network>,
    /// The power mode now (none: no power-profiles service).
    pub profile: Option<crate::services::power::Profile>,
    /// The open windows (special workspaces' too), as the compositor last reported them.
    pub windows: Vec<crate::services::hyprland::Window>,
    /// Times read as 1:05 pm (`[clock] format = "12h"`).
    pub h12: bool,
    /// The workspaces there are, by id (where a window can be moved).
    pub workspaces: Vec<i32>,
    /// Saved texts (`[[snippets]]`).
    pub snippets: Vec<crate::config::Snippet>,
}

impl Live {
    pub fn of(cx: &Cx<'_>) -> Live {
        Live {
            devices: cx
                .bt
                .devices
                .iter()
                .filter(|d| d.paired)
                .map(|d| (d.path.clone(), d.name.clone(), d.connected))
                .collect(),
            outputs: cx
                .audio
                .sinks
                .iter()
                .map(|d| {
                    (
                        d.name.clone(),
                        d.description.clone(),
                        d.name == cx.audio.default_sink,
                    )
                })
                .collect(),
            networks: cx
                .net
                .networks
                .iter()
                .filter(|n| crate::app::Change::join(n).is_some())
                .cloned()
                .collect(),
            profile: cx.power.profile,
            windows: cx.hypr.windows.clone(),
            h12: cx.config.clock.format == crate::config::ClockFormat::H12,
            workspaces: cx.hypr.workspaces.iter().map(|w| w.id).collect(),
            snippets: cx.config.snippets.clone(),
        }
    }
}

/// The panels a command opens: (`kestrel toggle` name, what it is, everyday words, icon).
const PANELS: [(&str, &str, &str, Icon); 13] = [
    (
        "control",
        "Control centre",
        "quick settings toggles volume brightness",
        Icon::LayoutGrid,
    ),
    (
        "notifications",
        "Notifications",
        "messages alerts history",
        Icon::Bell,
    ),
    (
        "clipboard",
        "Clipboard",
        "copied paste history",
        Icon::Clipboard,
    ),
    ("emoji", "Emoji", "smiley emoticon symbols", Icon::Smile),
    (
        "wallpaper",
        "Wallpaper",
        "background picture desktop",
        Icon::Image,
    ),
    (
        "calendar",
        "Calendar",
        "date month events",
        Icon::CalendarClock,
    ),
    (
        "weather",
        "Weather",
        "forecast temperature rain",
        Icon::CloudSun,
    ),
    (
        "media",
        "Media",
        "music player song now playing",
        Icon::Music,
    ),
    (
        "overview",
        "Overview",
        "windows workspaces",
        Icon::AppWindow,
    ),
    (
        "monitor",
        "System monitor",
        "cpu memory processes usage",
        Icon::Activity,
    ),
    (
        "capture",
        "Screenshot",
        "screen capture record snip",
        Icon::Crop,
    ),
    (
        "keys",
        "Keyboard shortcuts",
        "keybinds cheatsheet keys",
        Icon::Keyboard,
    ),
    ("power", "Power menu", "session", Icon::Power),
];

use crate::ui::Icon;

/// Something the launcher does in the system, found by typing: open a panel, a session action,
/// connect a device, change the sound output, join a network, set the power mode. Each is the
/// change the control centre or the power menu makes, so it acts exactly as they do.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// A panel (`PANELS[i]`).
    Open(usize),
    Session(crate::panels::power::Action),
    Device {
        path: String,
        name: String,
        connected: bool,
    },
    Output {
        name: String,
        description: String,
        current: bool,
    },
    Network(String),
    Profile(crate::services::power::Profile, bool),
}

impl Command {
    /// Every command there is now.
    pub fn all(live: &Live) -> Vec<Command> {
        use crate::panels::power::Action;
        use crate::services::power::Profile;
        let mut v: Vec<Command> = (0..PANELS.len()).map(Command::Open).collect();
        v.extend(
            [
                Action::Lock,
                Action::Suspend,
                Action::LogOut,
                Action::Restart,
                Action::ShutDown,
            ]
            .map(Command::Session),
        );
        v.extend(
            live.devices
                .iter()
                .map(|(path, name, connected)| Command::Device {
                    path: path.clone(),
                    name: name.clone(),
                    connected: *connected,
                }),
        );
        v.extend(
            live.outputs
                .iter()
                .map(|(name, description, current)| Command::Output {
                    name: name.clone(),
                    description: description.clone(),
                    current: *current,
                }),
        );
        v.extend(
            live.networks
                .iter()
                .map(|n| Command::Network(n.ssid.clone())),
        );
        if let Some(now) = live.profile {
            v.extend(
                [Profile::PowerSaver, Profile::Balanced, Profile::Performance]
                    .map(|p| Command::Profile(p, p == now)),
            );
        }
        v
    }

    pub fn title(&self) -> String {
        match self {
            Command::Open(i) => PANELS[*i].1.to_string(),
            Command::Session(a) => a.label().to_string(),
            Command::Device {
                name, connected, ..
            } => format!(
                "{} {name}",
                if *connected { "Disconnect" } else { "Connect" }
            ),
            Command::Output { description, .. } => description.clone(),
            Command::Network(ssid) => format!("Join {ssid}"),
            Command::Profile(p, _) => p.label().to_string(),
        }
    }

    /// Its row's second line: what kind of thing it is (and whether it is the one in use).
    pub fn kind(&self) -> &'static str {
        match self {
            Command::Open(_) => "Open",
            Command::Session(_) => "Session",
            Command::Device { .. } => "Bluetooth",
            Command::Output { current: true, .. } => "Sound output \u{b7} In use",
            Command::Output { .. } => "Sound output",
            Command::Network(_) => "Wi-Fi",
            Command::Profile(_, true) => "Power mode \u{b7} In use",
            Command::Profile(..) => "Power mode",
        }
    }

    /// Everyday words it is found by, beside its title.
    fn words(&self) -> &'static str {
        match self {
            Command::Open(i) => PANELS[*i].2,
            Command::Session(_) => "session power computer",
            Command::Device { .. } => "bluetooth device headphones",
            Command::Output { .. } => "sound output audio speakers headphones",
            Command::Network(_) => "wifi network wireless join",
            Command::Profile(..) => "power mode profile battery performance saver",
        }
    }

    pub fn icon(&self) -> Icon {
        match self {
            Command::Open(i) => PANELS[*i].3,
            Command::Session(a) => a.icon(),
            Command::Device { .. } => Icon::Bluetooth,
            Command::Output { .. } => Icon::Speaker,
            Command::Network(_) => Icon::Wifi,
            Command::Profile(..) => Icon::Gauge,
        }
    }

    /// What it asks before it acts ("Restart?"): the first press arms it, the second does it,
    /// as the power menu asks.
    pub fn confirm(&self) -> Option<&'static str> {
        match self {
            Command::Session(a) => a.confirm(),
            _ => None,
        }
    }

    /// The `kestrel toggle` name of the panel it opens.
    pub fn panel(&self) -> Option<&'static str> {
        match self {
            Command::Open(i) => Some(PANELS[*i].0),
            _ => None,
        }
    }

    /// How well it matches `q`, scored as switches are (its title counts most).
    pub fn score(&self, q: &str) -> Option<i32> {
        [
            apps::score_contains(q, &self.title()).map(|v| v * 3),
            apps::score_contains(q, self.words()),
        ]
        .into_iter()
        .flatten()
        .max()
    }
}
