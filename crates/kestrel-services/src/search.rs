//! Finding files by name, directly (no `fd` processes): the walker fd and ripgrep are built
//! on, with fd's defaults: hidden files skipped unless asked, `.gitignore` (inside a git
//! repository), `.ignore` and `.fdignore` respected, every core used, stopped as soon as
//! enough is found. The typed text matches a file's name anywhere in it, ignoring case (fd
//! reads it as a regular expression; a search box should not).

use ignore::{WalkBuilder, WalkState};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Copy, Debug)]
pub struct Options {
    pub max_results: usize,
    pub max_depth: Option<usize>,
    /// Files only (no folders).
    pub files_only: bool,
    pub hidden: bool,
    /// Stay on the drive it starts on (from `/`, not into /proc, /sys or other disks).
    pub one_file_system: bool,
}

/// The files (and folders, unless `files_only`) below `dir` whose name contains `query`.
pub fn find(dir: &Path, query: &str, o: Options) -> Vec<PathBuf> {
    let q = query.to_lowercase();
    if q.is_empty() || o.max_results == 0 {
        return Vec::new();
    }
    let found = Mutex::new(Vec::new());
    let full = AtomicBool::new(false);
    WalkBuilder::new(dir)
        .hidden(!o.hidden)
        .max_depth(o.max_depth)
        .same_file_system(o.one_file_system)
        .add_custom_ignore_filename(".fdignore")
        .threads(std::thread::available_parallelism().map_or(4, usize::from))
        .build_parallel()
        .run(|| {
            Box::new(|entry| {
                if full.load(Ordering::Relaxed) {
                    return WalkState::Quit;
                }
                let Ok(e) = entry else {
                    return WalkState::Continue;
                };
                // The starting folder itself is not a result.
                if e.depth() == 0 {
                    return WalkState::Continue;
                }
                let is_file = e.file_type().is_some_and(|t| !t.is_dir());
                if (is_file || !o.files_only)
                    && e.file_name().to_string_lossy().to_lowercase().contains(&q)
                {
                    let mut f = found
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if f.len() < o.max_results {
                        f.push(e.into_path());
                    }
                    if f.len() >= o.max_results {
                        full.store(true, Ordering::Relaxed);
                        return WalkState::Quit;
                    }
                }
                WalkState::Continue
            })
        });
    found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// A file found by `list`: where it is, its name in lower case, its size and when it last
/// changed.
#[derive(Clone, Debug)]
pub struct Listed {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
}

/// Every file below `dir` (fd's defaults, as `find`: hidden files and ignored ones skipped),
/// for a search that narrows as it is typed: one walk (~25 000 files of a home folder in
/// ~20 ms on every core), then each keystroke filters and ranks in memory, as Alfred and fzf
/// do. Walking again per keystroke and keeping the first few found gave results in whatever
/// order the threads found them, changing under the typing (a recording 2026-11-27).
pub fn list(dir: &Path) -> Vec<Listed> {
    let found = Mutex::new(Vec::new());
    WalkBuilder::new(dir)
        .hidden(true)
        .add_custom_ignore_filename(".fdignore")
        .threads(std::thread::available_parallelism().map_or(4, usize::from))
        .build_parallel()
        .run(|| {
            Box::new(|entry| {
                let Ok(e) = entry else {
                    return WalkState::Continue;
                };
                if e.depth() == 0 || e.file_type().is_none_or(|t| t.is_dir()) {
                    return WalkState::Continue;
                }
                let meta = e.metadata().ok();
                let l = Listed {
                    name: e.file_name().to_string_lossy().to_lowercase(),
                    size: meta.as_ref().map_or(0, std::fs::Metadata::len),
                    modified: meta.and_then(|m| m.modified().ok()),
                    path: e.into_path(),
                };
                found
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .push(l);
                WalkState::Continue
            })
        });
    found
        .into_inner()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The home folder's files (`list`), one listing for everyone who searches them (Command's
/// Files, the file picker): walked again only when the one kept is older than `fresh`, so a
/// search opened twice in a row walks once. Blocking when it walks (~20 ms on every core for
/// ~25 000 files): for a background thread. `None` without HOME.
pub fn home_listing(fresh: std::time::Duration) -> Option<std::sync::Arc<Vec<Listed>>> {
    static KEPT: Mutex<Option<(std::time::Instant, std::sync::Arc<Vec<Listed>>)>> =
        Mutex::new(None);
    let home = std::env::var_os("HOME").filter(|h| !h.is_empty())?;
    if let Some((at, l)) = KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .as_ref()
        && at.elapsed() < fresh
    {
        return Some(l.clone());
    }
    let l = std::sync::Arc::new(list(Path::new(&home)));
    *KEPT
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) =
        Some((std::time::Instant::now(), l.clone()));
    Some(l)
}

/// How spread out `word`'s letters are in `name` when they are there in order: the characters
/// between the first and the last matched past the word's own length (0: together), taking each
/// letter at its first place after the one before. `None`: not there in order.
fn spread(name: &str, word: &str) -> Option<i64> {
    let mut first = None;
    let mut last = 0usize;
    let mut chars = name.char_indices();
    for w in word.chars() {
        let (at, _) = chars.by_ref().find(|&(_, c)| c == w)?;
        first.get_or_insert(at);
        last = at;
    }
    let span = name[first.unwrap_or(0)..=last].chars().count();
    Some((span - word.chars().count()) as i64)
}

/// The best of `list` for `term` (every word in the name), at most `most`, as Spotlight and
/// Alfred rank them: the whole name or its start first, then words that begin a word of the
/// name, then the user's own folders (Desktop, Documents, Downloads, Pictures, Music, Videos),
/// then what changed lately, then shallower and shorter; ties by path, so the order never
/// changes under the typing.
pub fn rank<'a>(
    list: &'a [Listed],
    term: &str,
    now: std::time::SystemTime,
    most: usize,
) -> Vec<&'a Listed> {
    rank_by(list, |l| (&l.path, &l.name, l.modified), term, now, most)
}

/// `rank` over anything with a path, a lower-case name and a time (`of` gives them): the
/// file picker ranks a folder's own rows by the same rules.
pub fn rank_by<'a, T>(
    list: &'a [T],
    of: impl Fn(&'a T) -> (&'a Path, &'a str, Option<std::time::SystemTime>),
    term: &str,
    now: std::time::SystemTime,
    most: usize,
) -> Vec<&'a T> {
    let words: Vec<String> = term.split_whitespace().map(str::to_lowercase).collect();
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
    .map(|d| crate::xdg::user_dir(d))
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
    let mut scored: Vec<(i64, &Path, &T)> = list
        .iter()
        .filter_map(|x| {
            let (path, name, modified) = of(x);
            // Each word in the name; else its letters in order and close together (fzf's
            // subsequence rule, held to a typed word missing its separators: "filerep" is
            // file-report), ranked under every name that holds the words whole. Letters spread
            // over a whole name ("dark" in old-wallpaper-backup) are not a match.
            let mut loose: i64 = 0;
            for w in &words {
                if name.contains(w.as_str()) {
                    continue;
                }
                let gap = spread(name, w)?;
                if gap > w.chars().count() as i64 / 2 {
                    return None;
                }
                loose += 400 + gap;
            }
            Some((x, path, name, modified, loose))
        })
        .map(|(x, path, name, modified, loose)| {
            let stem = name.rsplit_once('.').map_or(name, |(s, _)| s);
            let mut score: i64 = -loose;
            if stem == whole {
                score += 1000;
            } else if name.starts_with(&words[0]) {
                score += 300;
            }
            score += 100 * words.iter().filter(|w| starts_word(name, w)).count() as i64;
            if mine.iter().any(|d| path.starts_with(d)) {
                score += 150;
            }
            let age = modified
                .and_then(|m| now.duration_since(m).ok())
                .map_or(u64::MAX, |d| d.as_secs());
            score += match age {
                a if a < 86_400 => 120,
                a if a < 7 * 86_400 => 80,
                a if a < 30 * 86_400 => 40,
                _ => 0,
            };
            let depth = path
                .strip_prefix(&home)
                .map_or(20, |p| p.components().count());
            score -= 10 * depth as i64;
            score -= name.len() as i64 / 2;
            (score, path, x)
        })
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(b.1)));
    scored.into_iter().take(most).map(|(_, _, x)| x).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A word typed without its separators still finds the name, under the names that hold it
    /// whole; letters not there in order find nothing.
    #[test]
    fn letters_in_order_find_under_whole_words() {
        let l = |p: &str| Listed {
            path: p.into(),
            name: Path::new(p)
                .file_name()
                .unwrap()
                .to_string_lossy()
                .to_lowercase(),
            size: 0,
            modified: None,
        };
        let list = [
            l("/x/file-report.txt"),
            l("/x/filerep.txt"),
            l("/x/notes.md"),
        ];
        let names: Vec<&str> = rank(&list, "filerep", std::time::SystemTime::now(), 10)
            .into_iter()
            .map(|l| l.name.as_str())
            .collect();
        assert_eq!(names, ["filerep.txt", "file-report.txt"]);
        assert!(rank(&list, "zq", std::time::SystemTime::now(), 10).is_empty());
        assert_eq!(spread("file-report.txt", "filerep"), Some(1));
    }

    #[test]
    fn finds_by_name_respecting_ignore_files_and_hidden() {
        let d = std::env::temp_dir().join(format!("kestrel-search-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("sub/deeper")).unwrap();
        std::fs::create_dir_all(d.join(".hid")).unwrap();
        std::fs::write(d.join("Report.PDF"), "").unwrap();
        std::fs::write(d.join("sub/deeper/report-2.txt"), "").unwrap();
        std::fs::write(d.join(".hid/report-hidden"), "").unwrap();
        std::fs::write(d.join("sub/report-ignored"), "").unwrap();
        std::fs::write(d.join(".fdignore"), "report-ignored\n").unwrap();
        let o = Options {
            max_results: 10,
            max_depth: None,
            files_only: true,
            hidden: false,
            one_file_system: true,
        };
        let mut names: Vec<String> = find(&d, "REPORT", o)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        names.sort();
        assert_eq!(names, vec!["Report.PDF", "report-2.txt"]);
        let hidden = find(&d, "report", Options { hidden: true, ..o });
        assert_eq!(hidden.len(), 3);
        assert_eq!(
            find(
                &d,
                "report",
                Options {
                    max_results: 1,
                    ..o
                }
            )
            .len(),
            1
        );
        let _ = std::fs::remove_dir_all(&d);
    }
}

#[cfg(test)]
mod live {
    /// The same search here and with fd on the home folder (by hand: `--ignored`).
    #[test]
    #[ignore]
    fn finds_what_fd_finds() {
        let home = std::path::PathBuf::from(std::env::var("HOME").unwrap());
        for q in ["readme", "kestrel", "cargo.toml"] {
            let o = super::Options {
                max_results: 100_000,
                max_depth: Some(6),
                files_only: true,
                hidden: false,
                one_file_system: false,
            };
            let t = std::time::Instant::now();
            let ours = super::find(&home, q, o).len();
            let ours_t = t.elapsed();
            let t = std::time::Instant::now();
            let fd = std::process::Command::new("fd")
                .args([
                    "--type",
                    "f",
                    "--ignore-case",
                    "--fixed-strings",
                    "--max-depth",
                    "6",
                    "--",
                    q,
                ])
                .arg(&home)
                .output()
                .map(|o| {
                    o.stdout
                        .split(|b| *b == b'\n')
                        .filter(|l| !l.is_empty())
                        .count()
                })
                .unwrap_or(0);
            println!(
                "{q}: ours {ours} in {ours_t:?}, fd {fd} in {:?}",
                t.elapsed()
            );
        }
    }
}
