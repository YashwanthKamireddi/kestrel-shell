//! Installed applications from `.desktop` files, and launching them through Hyprland.

use std::collections::HashMap;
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
type Entries = HashMap<String, (String, String)>;

/// Every visible entry by the window classes it may be matched by: its StartupWMClass, its
/// desktop file name (also its last dotted part), and its shown name last.
fn by_class(apps: Vec<App>) -> Entries {
    let mut m = HashMap::new();
    for a in apps {
        let v = (a.name.clone(), a.icon.clone());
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
    let fresh = by_class(load());
    *ENTRIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(fresh);
}

/// (name, icon) of the desktop entry a window class belongs to: matched against each entry's
/// StartupWMClass, then its desktop file name (also its last dotted part).
fn entry_for_class(class: &str) -> Option<(String, String)> {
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

/// Icon name for a window class (the class itself when no entry matches).
pub fn icon_for_class(class: &str) -> String {
    entry_for_class(class).map_or_else(|| class.to_lowercase(), |(_, icon)| icon)
}

/// The human name of the app a window belongs to. Falls back to the class itself.
pub fn name_for_class(class: &str) -> String {
    if class.is_empty() {
        return String::new();
    }
    if let Some((n, _)) = entry_for_class(class) {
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
pub fn command_line(app: &App) -> String {
    exec_line(&app.exec, app.terminal)
}

/// One of the app's own actions' Exec line, the same way (in a terminal when the app is).
pub fn action_line(app: &App, action: &AppAction) -> String {
    exec_line(&action.exec, app.terminal)
}

fn exec_line(exec: &str, terminal: bool) -> String {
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
    let cmd = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if terminal {
        format!("kitty -e {cmd}")
    } else {
        cmd
    }
}

/// Fuzzy score of `query` against `text` (higher is better); None if not all characters match
/// in order.
pub fn score(query: &str, text: &str) -> Option<i32> {
    let q: Vec<char> = query.to_lowercase().chars().collect();
    let t: Vec<char> = text.to_lowercase().chars().collect();
    if q.is_empty() {
        return Some(0);
    }
    let tl = text.to_lowercase();
    let ql = query.to_lowercase();
    if tl.starts_with(&ql) {
        return Some(1000 - t.len() as i32);
    }
    if let Some(i) = tl.find(&ql) {
        // Word starts beat middles.
        // The character before, read in the same (lowercased) text the match was found in:
        // lowercasing can change the length ('İ' is two characters), so an index into the
        // original could miss or overrun.
        let word = !tl[..i]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
        return Some(if word { 800 } else { 600 } - i as i32);
    }
    let mut score = 0;
    let mut ti = 0;
    let mut last = None;
    for qc in q {
        let mut found = false;
        while ti < t.len() {
            if t[ti] == qc {
                score += if last == Some(ti.wrapping_sub(1)) {
                    8
                } else {
                    2
                };
                if ti == 0 || !t[ti - 1].is_alphanumeric() {
                    score += 6;
                }
                last = Some(ti);
                ti += 1;
                found = true;
                break;
            }
            ti += 1;
        }
        if !found {
            return None;
        }
    }
    Some(score)
}

/// Like `score`, but the text must contain `query` as typed (no letters picked out one by one):
/// for descriptions and keyword lists, where a scattered match finds nearly anything ("zzqx"
/// matched Xarchiver through its list of archive formats).
pub fn score_contains(query: &str, text: &str) -> Option<i32> {
    let (tl, ql) = (text.to_lowercase(), query.to_lowercase());
    if ql.is_empty() {
        return Some(0);
    }
    let i = tl.find(&ql)?;
    let word = i == 0
        || !tl[..i]
            .chars()
            .next_back()
            .is_some_and(char::is_alphanumeric);
    Some(if word { 800 } else { 600 } - i.min(400) as i32)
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
            action_line(&app, &app.actions[0]),
            "firefox --private-window"
        );
    }

    #[test]
    fn keyword_lists_need_the_text_as_typed() {
        let formats = "archive;zip;compression;bzip2;7z;tar;lzop;zpaq;rar;xz";
        assert!(
            score("zzqx", formats).is_some(),
            "the scattered match is what went wrong"
        );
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
