//! Installed applications from `.desktop` files, and launching them through Hyprland.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub id: String,
    pub name: String,
    pub generic: String,
    pub comment: String,
    pub icon: String,
    pub exec: String,
    pub keywords: String,
    pub terminal: bool,
    /// The window class the app's windows carry, when the entry says so.
    pub wm_class: String,
    /// The file and link types it opens ("text/html;x-scheme-handler/https;…").
    pub mime: String,
    /// Its own actions ("New Private Window"), in the order its `Actions=` key lists them.
    pub actions: Vec<AppAction>,
    /// What kind of app it is (`Categories=`: "Network;InstantMessaging;"), as the entry says.
    pub categories: String,
}

/// One of an app's own actions: a `[Desktop Action <id>]` group its entry lists.
#[derive(Clone, Debug, PartialEq)]
pub struct AppAction {
    pub name: String,
    pub exec: String,
    /// Its own icon, if it names one (else the app's).
    pub icon: String,
}

fn dirs() -> Vec<PathBuf> {
    crate::xdg::data_all()
        .into_iter()
        .map(|d| d.join("applications"))
        .collect()
}

fn parse(path: &Path, id: String) -> Option<App> {
    let text = std::fs::read_to_string(path).ok()?;
    parse_text(&text, id)
}

fn parse_text(text: &str, id: String) -> Option<App> {
    // The group each line is in: None for [Desktop Entry], Some(id) for [Desktop Action id];
    // other groups are skipped.
    let mut group: Option<Option<&str>> = None;
    let mut f: HashMap<&str, &str> = HashMap::new();
    let mut groups: HashMap<&str, HashMap<&str, &str>> = HashMap::new();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('[') {
            group = if line == "[Desktop Entry]" {
                Some(None)
            } else {
                line.strip_prefix("[Desktop Action ")
                    .and_then(|r| r.strip_suffix(']'))
                    .map(Some)
            };
            continue;
        }
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        match group {
            Some(None) => {
                f.entry(k.trim()).or_insert(v.trim());
            }
            Some(Some(a)) => {
                groups
                    .entry(a)
                    .or_default()
                    .entry(k.trim())
                    .or_insert(v.trim());
            }
            None => {}
        }
    }
    // Only the actions the entry lists, in its order (the specification's rule: a group not
    // listed in `Actions=` is ignored).
    let actions = f
        .get("Actions")
        .unwrap_or(&"")
        .split(';')
        .filter(|a| !a.is_empty())
        .filter_map(|a| {
            let g = groups.get(a)?;
            Some(AppAction {
                name: g.get("Name")?.to_string(),
                exec: g.get("Exec")?.to_string(),
                icon: g.get("Icon").unwrap_or(&"").to_string(),
            })
        })
        .collect();
    if f.get("Type") != Some(&"Application")
        || f.get("NoDisplay") == Some(&"true")
        || f.get("Hidden") == Some(&"true")
    {
        return None;
    }
    if let Some(only) = f.get("OnlyShowIn")
        && !only.split(';').any(|d| d == "Hyprland")
    {
        return None;
    }
    if let Some(not) = f.get("NotShowIn")
        && not.split(';').any(|d| d == "Hyprland")
    {
        return None;
    }
    Some(App {
        id,
        name: f.get("Name")?.to_string(),
        generic: f.get("GenericName").unwrap_or(&"").to_string(),
        comment: f.get("Comment").unwrap_or(&"").to_string(),
        icon: f.get("Icon").unwrap_or(&"").to_string(),
        exec: f.get("Exec")?.to_string(),
        keywords: f.get("Keywords").unwrap_or(&"").to_string(),
        terminal: f.get("Terminal") == Some(&"true"),
        wm_class: f.get("StartupWMClass").unwrap_or(&"").to_string(),
        mime: f.get("MimeType").unwrap_or(&"").to_string(),
        actions,
        categories: f.get("Categories").unwrap_or(&"").to_string(),
    })
}

/// The desktop file of an app id (the user's copy first).
pub fn desktop_file(id: &str) -> Option<PathBuf> {
    dirs().into_iter().find_map(|d| {
        let direct = d.join(id);
        if direct.exists() {
            return Some(direct);
        }
        // Ids of files in subfolders join the path with '-'.
        let nested = d.join(id.replacen('-', "/", 1));
        nested.exists().then_some(nested)
    })
}

/// All visible applications; earlier directories (the user's) win over system ones.
pub fn load() -> Vec<App> {
    let mut seen = HashMap::new();
    for dir in dirs() {
        let mut stack = vec![dir.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    stack.push(p);
                    continue;
                }
                if p.extension().is_none_or(|x| x != "desktop") {
                    continue;
                }
                let id = p
                    .strip_prefix(&dir)
                    .map(|r| r.to_string_lossy().replace('/', "-"))
                    .unwrap_or_default();
                if seen.contains_key(&id) {
                    continue;
                }
                seen.insert(id.clone(), parse(&p, id));
            }
        }
    }
    let mut apps: Vec<App> = seen.into_values().flatten().collect();
    apps.sort_by_key(|a| a.name.to_lowercase());
    apps
}

/// (name, icon) of a desktop entry, by window class (lowercased).
/// An entry as a window class finds it: its name, its icon and its `Categories=`.
type Entries = HashMap<String, (String, String, String)>;

/// Every visible entry by the window classes it may be matched by: its StartupWMClass, its
/// desktop file name (also its last dotted part), and its shown name last.
fn by_class(apps: Vec<App>) -> Entries {
    let mut m = HashMap::new();
    for a in apps {
        let v = (a.name.clone(), a.icon.clone(), a.categories.clone());
        let id = a.id.trim_end_matches(".desktop").to_lowercase();
        // org.kde.dolphin -> dolphin, too.
        if let Some(last) = id.rsplit('.').next() {
            m.entry(last.to_string()).or_insert_with(|| v.clone());
        }
        m.insert(id, v.clone());
        if !a.wm_class.is_empty() {
            m.insert(a.wm_class.to_lowercase(), v.clone());
        }
        // By its shown name last (an app that reports "Camera": Snapshot), never over an id.
        m.entry(a.name.to_lowercase()).or_insert(v);
    }
    m
}

// Read again when an applications folder changes (an app installed, updated or removed:
// crate::stale), on the stale thread, and swapped in once read; held for the life of the
// process, an app reinstalled from another package kept its old entry, whose icon was gone.
static ENTRIES: std::sync::Mutex<Option<Entries>> = std::sync::Mutex::new(None);
static READ: crate::stale::Stamp = crate::stale::Stamp::new();

/// The entries read again, on the stale thread: the callers keep the old ones until the new
/// ones are in (they read all of them again in whichever caller noticed first, which could be
/// the bar's view).
fn reread() {
    let apps = load();
    let fresh = by_class(apps.clone());
    *INSTALLED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(apps);
    *ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fresh);
}

/// Every visible app (`load`), as last read: read once, then again on the watching thread
/// when an applications folder changes (`crate::stale`, which then says so through
/// `stale::rebuilt`). What the launcher lists: kept current before it opens, so opening it
/// reads nothing (it read every desktop file and stat'ed every program on PATH at each open,
/// on threads competing with its first frame).
static INSTALLED: std::sync::Mutex<Option<Vec<App>>> = std::sync::Mutex::new(None);

/// The installed apps (`INSTALLED`). Blocking the first time only: for a background thread.
pub fn installed() -> Vec<App> {
    READ.check(watched, reread);
    let mut apps = INSTALLED
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    apps.get_or_insert_with(load).clone()
}

/// The programs on PATH, by name, as last read: read once, then again on the watching thread
/// when a PATH folder changes (a package installed or removed), as `installed`.
static PROGRAMS: std::sync::Mutex<Option<std::sync::Arc<HashSet<String>>>> =
    std::sync::Mutex::new(None);
static PROGRAMS_READ: crate::stale::Stamp = crate::stale::Stamp::new();

/// The programs on PATH (`PROGRAMS`). Blocking the first time only: for a background thread.
pub fn programs() -> std::sync::Arc<HashSet<String>> {
    PROGRAMS_READ.check(path_dirs, || {
        let fresh = std::sync::Arc::new(read_programs());
        *PROGRAMS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fresh);
    });
    let mut p = PROGRAMS
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    p.get_or_insert_with(|| std::sync::Arc::new(read_programs()))
        .clone()
}

/// The folders on PATH.
fn path_dirs() -> Vec<PathBuf> {
    std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default()
}

/// Every executable file on PATH, by name: a stat per entry, followed through links (/usr/bin
/// holds many), as a shell's lookup does.
fn read_programs() -> HashSet<String> {
    let mut seen = HashSet::new();
    path_dirs()
        .into_iter()
        // A folder named twice in PATH is read once.
        .filter(|d| seen.insert(d.clone()))
        .filter_map(|d| std::fs::read_dir(d).ok())
        .flat_map(|rd| rd.flatten())
        .filter(|e| {
            std::fs::metadata(e.path()).is_ok_and(|m| {
                m.is_file()
                    && std::os::unix::fs::PermissionsExt::mode(&m.permissions()) & 0o111 != 0
            })
        })
        .filter_map(|e| e.file_name().into_string().ok())
        .collect()
}

/// (name, icon, categories) of the desktop entry a window class belongs to: matched against
/// each entry's StartupWMClass, then its desktop file name (also its last dotted part).
pub fn entry_for_class(class: &str) -> Option<(String, String, String)> {
    READ.check(watched, reread);
    let mut entries = ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    // Only the first time, with nothing read yet (the shell asks first off the UI thread, as
    // it prepares the bar's icons).
    if entries.is_none() {
        *entries = Some(by_class(load()));
    }
    entries.as_ref()?.get(&class.to_lowercase()).cloned()
}

/// The applications folders and every folder under them, as `load` walks them.
fn watched() -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = dirs();
    while let Some(d) = stack.pop() {
        if let Ok(rd) = std::fs::read_dir(&d) {
            stack.extend(rd.flatten().map(|e| e.path()).filter(|p| p.is_dir()));
            out.push(d);
        }
    }
    out
}

/// Every visible entry by the program its `Exec=` runs (its file's name, lowercased: "brave",
/// "kitty"), as GNOME System Monitor finds a process's app (prettytable.cpp,
/// `init_gio_app_cache`: by `g_app_info_get_executable`, a launcher like `env` or `sh` skipped,
/// a Flatpak by its id). (name, icon, categories), as `entry_for_class` gives them.
pub fn by_program() -> HashMap<String, (String, String, String)> {
    let mut m = HashMap::new();
    for a in installed() {
        let mut words = a.exec.split_whitespace();
        let mut program = words.next().unwrap_or_default();
        // `env VAR=1 prog`, `flatpak run org.app.Id`: the program is further on.
        while program == "env" || program.contains('=') {
            program = words.next().unwrap_or_default();
        }
        if program.ends_with("flatpak") {
            program = words
                .find(|w| !w.starts_with('-') && *w != "run")
                .unwrap_or_default();
        }
        let base = program
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .to_lowercase();
        if base.is_empty() || base == "sh" || base == "bash" {
            continue;
        }
        m.entry(base)
            .or_insert_with(|| (a.name.clone(), a.icon.clone(), a.categories.clone()));
    }
    m
}

/// The icon name of the app a window class belongs to: its desktop entry's `Icon`. `None`
/// when no entry matches (the class lowercased was used as an icon name, a guess that could
/// pick an unrelated theme icon): the caller draws the kit's no-icon state.
pub fn icon_for_class(class: &str) -> Option<String> {
    entry_for_class(class)
        .map(|(_, icon, _)| icon)
        .filter(|i| !i.is_empty())
}

/// What kind of app a window class (or a desktop entry's id) belongs to: its entry's
/// `Categories=` ("Network;InstantMessaging;"), empty when no entry matches or it says none.
pub fn categories_for_class(class: &str) -> String {
    entry_for_class(class)
        .map(|(_, _, c)| c)
        .unwrap_or_default()
}

/// The human name of the app a window belongs to. Without a desktop entry it is the class
/// itself, its last reverse-DNS word capitalised: a label, and the class is the window's real
/// name (as GNOME's and KDE's task lists show it), not a stand-in for a failed read.
pub fn name_for_class(class: &str) -> String {
    if class.is_empty() {
        return String::new();
    }
    if let Some((n, _, _)) = entry_for_class(class) {
        return n;
    }
    // Fallback: "org.gnome.Nautilus" -> "Nautilus", "kitty" -> "Kitty".
    // Only a reverse-DNS name's last word: "gst-launch-1.0" is not "0".
    let last = class
        .rsplit('.')
        .next()
        .filter(|w| w.chars().any(char::is_alphabetic))
        .unwrap_or(class);
    let mut c = last.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// The Exec line without field codes.
pub fn command_line(app: &App) -> Result<String, String> {
    exec_line(&app.exec, app.terminal)
}

/// One of the app's own actions' Exec line, the same way (in a terminal when the app is).
pub fn action_line(app: &App, action: &AppAction) -> Result<String, String> {
    exec_line(&action.exec, app.terminal)
}

fn exec_line(exec: &str, terminal: bool) -> Result<String, String> {
    let mut out = String::new();
    let mut chars = exec.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '%' {
            if let Some('%') = chars.next() {
                out.push('%')
            }
        } else {
            out.push(c);
        }
    }
    // Kept as written (the shell splits it; collapsing spaces changed quoted arguments), only
    // the ends trimmed where a field code went.
    let cmd = out.trim().to_string();
    if terminal {
        // The default terminal, as every other terminal command (it was always kitty).
        crate::defaults::in_terminal(&cmd, None)
    } else {
        Ok(cmd)
    }
}

/// `text`'s characters lowercased one for one (a letter whose lowercase is longer, 'İ', keeps
/// its first: an index into one is an index into the other), and where each word starts: the
/// first character, one after a character that is no letter or digit, a capital after a small
/// letter ("EasyEffects", "openJDK").
fn folded(text: &str) -> (Vec<char>, Vec<bool>) {
    let raw: Vec<char> = text.chars().collect();
    let low = raw
        .iter()
        .map(|c| c.to_lowercase().next().unwrap_or(*c))
        .collect();
    let starts = (0..raw.len())
        .map(|i| {
            i == 0
                || !raw[i - 1].is_alphanumeric()
                || (raw[i].is_uppercase() && raw[i - 1].is_lowercase())
        })
        .collect();
    (low, starts)
}

fn lower(query: &str) -> Vec<char> {
    query
        .chars()
        .map(|c| c.to_lowercase().next().unwrap_or(c))
        .collect()
}

/// Where `q` is found in `t`, each place.
fn places(t: &[char], q: &[char]) -> impl Iterator<Item = usize> {
    (0..=t.len().saturating_sub(q.len()))
        .filter(move |&i| q.len() <= t.len() && t[i..i + q.len()] == *q)
}

/// How well `query` finds a name (higher is better), word starts first, as Spotlight and Alfred
/// match the starts of words and fzf ranks a match on a word's edge over one inside it: the
/// name's start, then the query at a word's start, then its letters in runs that each start a
/// word ("vsc" and "vscode" for Visual Studio Code); far below every word start, the query
/// inside a word. Letters scattered inside words are no match ("ki" found Blender through
/// "tracking", 2026-12-15 audit gap 10).
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q = lower(query);
    if q.is_empty() {
        return Some(0);
    }
    let (t, starts) = folded(text);
    let mut inside = None;
    for i in places(&t, &q) {
        if i == 0 {
            return Some(1000 - t.len() as i32);
        }
        if starts[i] {
            return Some(800 - i as i32);
        }
        inside.get_or_insert(i);
    }
    if let Some(runs) = word_runs(&t, &starts, &q) {
        return Some(500 - 10 * runs as i32 - t.len() as i32 / 4);
    }
    inside.map(|i| 200 - i.min(150) as i32)
}

/// `q`'s letters in `t` as runs that each begin a word, how many runs (None: they are not).
/// Each letter goes on the run it is in when it can, else starts the next word that begins with
/// it.
fn word_runs(t: &[char], starts: &[bool], q: &[char]) -> Option<usize> {
    let mut at: Option<usize> = None;
    let mut runs = 0;
    for &c in q {
        let next = at.map_or(0, |a| a + 1);
        if at.is_some() && t.get(next) == Some(&c) {
            at = Some(next);
            continue;
        }
        let j = (next..t.len()).find(|&j| starts[j] && t[j] == c)?;
        at = Some(j);
        runs += 1;
    }
    Some(runs)
}

/// The query as typed at a word's start in `text` (never letters picked out, never inside a
/// word): for keywords, generic names and everyday words, where a match inside a word finds
/// nearly anything ("zzqx" matched Xarchiver through its list of archive formats).
pub fn score_word(query: &str, text: &str) -> Option<i32> {
    let q = lower(query);
    if q.is_empty() {
        return Some(0);
    }
    let (t, starts) = folded(text);
    places(&t, &q)
        .find(|&i| starts[i])
        .map(|i| 800 - i.min(400) as i32)
}

/// The query as typed anywhere in `text`, a word's start first and far over a place inside a
/// word: for titles and file names, where what is typed may sit inside a word ("git" in
/// "digit-ocr").
pub fn score_contains(query: &str, text: &str) -> Option<i32> {
    let q = lower(query);
    if q.is_empty() {
        return Some(0);
    }
    let (t, starts) = folded(text);
    let mut inside = None;
    for i in places(&t, &q) {
        if starts[i] {
            return Some(800 - i.min(400) as i32);
        }
        inside.get_or_insert(i);
    }
    inside.map(|i| 200 - i.min(150) as i32)
}

#[cfg(test)]
mod tests {
    #[test]
    fn letters_that_grow_when_lowercased_do_not_break_search() {
        // 'İ' lowercases to two characters: the match index is past the original's length.
        assert!(super::score("x", "İİİİ x").is_some());
        assert!(super::score("b", "İa b").is_some());
        assert!(super::score_contains("b", "İİ b").is_some());
    }

    use super::*;

    /// Word starts first: the name's start, a word's start, letters that start words; inside a
    /// word far below; scattered letters inside words never.
    #[test]
    fn matches_are_ranked_by_word_starts() {
        let s = |q, t| score(q, t);
        assert!(s("ki", "kitty") > s("ki", "Snapshot Kit"));
        assert!(s("ki", "Snapshot Kit") > s("ki", "Picking"));
        assert!(s("vsc", "Visual Studio Code").is_some());
        assert!(s("vscode", "Visual Studio Code").is_some());
        assert!(s("vsc", "Visual Studio Code") > s("vsc", "Ravscope"));
        assert!(s("ee", "EasyEffects").is_some(), "camelCase starts a word");
        assert_eq!(s("ki", "Blender"), None);
        assert_eq!(s("bnr", "Blender"), None, "letters scattered inside a word");
        // Keywords: at a word's start only ("ki" is no keyword match in "tracking").
        assert_eq!(score_word("ki", "3d;tracking;render"), None);
        assert!(score_word("track", "3d;tracking;render").is_some());
        assert!(score_contains("git", "gitops-infra") > score_contains("git", "digit-ocr"));
        assert!(score_contains("git", "digit-ocr").is_some());
    }

    #[test]
    fn an_apps_own_actions_are_read_in_the_order_it_lists_them() {
        let text = "[Desktop Entry]\nType=Application\nName=Firefox\nExec=firefox %u\n\
                    Actions=new-private-window;new-window;\n\
                    [Desktop Action new-window]\nName=New Window\nName[de]=Neues Fenster\n\
                    Exec=firefox --new-window %u\n\
                    [Desktop Action new-private-window]\nName=New Private Window\n\
                    Exec=firefox --private-window %u\nIcon=private\n\
                    [Desktop Action unlisted]\nName=Hidden\nExec=x\n";
        let app = parse_text(text, "firefox.desktop".into()).unwrap();
        assert_eq!(
            app.exec, "firefox %u",
            "an action's keys never reach the entry's"
        );
        let names: Vec<&str> = app.actions.iter().map(|a| a.name.as_str()).collect();
        assert_eq!(names, ["New Private Window", "New Window"]);
        assert_eq!(app.actions[0].icon, "private");
        assert_eq!(
            action_line(&app, &app.actions[0]).as_deref(),
            Ok("firefox --private-window")
        );
    }

    #[test]
    fn keyword_lists_need_the_text_as_typed() {
        let formats = "archive;zip;compression;bzip2;7z;tar;lzop;zpaq;rar;xz";
        // Letters scattered inside words were what went wrong: no match even for a name.
        assert!(score("zzqx", formats).is_none());
        assert!(score_word("zzqx", formats).is_none());
        assert!(score_contains("zzqx", formats).is_none());
        assert!(score_contains("zip", formats).is_some());
        assert!(score_contains("comp", formats) > score_contains("press", formats));
    }

    #[test]
    fn prefix_beats_fuzzy() {
        assert!(score("fir", "Firefox") > score("fir", "Disk Information Reader"));
        assert!(score("ch", "Chromium") > score("ch", "Rich Text"));
        assert!(score("xyz", "Firefox").is_none());
        assert!(score("vsc", "Visual Studio Code").is_some());
    }
}
