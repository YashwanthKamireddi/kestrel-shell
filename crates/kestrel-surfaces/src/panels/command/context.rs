//! Context follows focus (docs/research/LINUX-SHELLS-DEEP-2026-12-15.md §4.3): Command opened
//! over a terminal or an editor working in one of the user's projects takes that project as its
//! context. Its rows come first among their kind (`belongs`: files in it, its agents, its herdr
//! workspace and Zed window, its windows), so the order changes and nothing is hidden; the
//! project is a quiet chip before the query, and Esc or Backspace on the empty field takes it
//! away (everything is global again). IDEs' "scope to project" and Plan 9's `wdir` in each plumb
//! message are the same idea; plumbing looks for a relative place in it first (`Bases`).
//!
//! Which project is known from what is in memory when it opens, so the chip is there on its
//! first frame (nothing is read for it): the coding agent the window shows (its folder), the
//! herdr pane it shows (as last read: its folder), a folder in its title (a shell's
//! "user@host:~/Projects/kestrel", an editor's "main.rs (~/Projects/kestrel/src)"), else a
//! project's name as a word of its title ("kestrel — Zed"). The project is one the developer
//! sources know (`dev`: the git projects, the recent ones, Zed's). Over a browser or a chat app,
//! none.

use super::*;
use crate::services::herdr::bare_title;
use crate::services::hyprland::Window;
use std::path::Path;

/// The project Command was opened over.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Context {
    pub name: String,
    pub dir: PathBuf,
}

/// The coding agents' titles (each bare of a mark) and folders, for `of`.
pub(super) fn agent_dirs(
    agents: &[crate::services::agents::Session],
) -> Vec<(Vec<String>, PathBuf)> {
    agents
        .iter()
        .map(|s| {
            let titles = [&s.title, &s.name]
                .into_iter()
                .map(|t| bare_title(t))
                .filter(|t| !t.is_empty())
                .collect();
            (titles, s.cwd.clone())
        })
        .collect()
}

/// Whether window `w` is a terminal (its app's kind, `Categories=`), as the terminal a herdr
/// pane or an agent shows in is.
pub(super) fn is_terminal(st: &State, w: &Window) -> bool {
    kinds(st, w).any(|k| k == "TerminalEmulator")
}

/// The kinds of the app window `w` is of (its desktop entry's `Categories=`).
fn kinds<'a>(st: &'a State, w: &Window) -> impl Iterator<Item = &'a str> {
    let one = std::slice::from_ref(w);
    st.apps
        .iter()
        .filter(move |a| !actions::app_windows(a, one).is_empty())
        .flat_map(|a| a.categories.split(';'))
}

/// Whether window `w` works in folders: a terminal or an editor, or a coding agent's window.
fn works_in_folders(st: &State, w: &Window) -> bool {
    let title = bare_title(&w.title);
    kinds(st, w).any(|k| matches!(k, "TerminalEmulator" | "TextEditor" | "IDE" | "Development"))
        || (!title.is_empty() && st.agent_dirs.iter().any(|(t, _)| t.contains(&title)))
}

/// The projects the developer sources know: (name, folder), each folder once.
fn projects(st: &State) -> Vec<(String, PathBuf)> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    let mut add = |name: String, dir: PathBuf| {
        if !name.is_empty() && !out.iter().any(|(_, d)| *d == dir) {
            out.push((name, dir));
        }
    };
    for p in st.recent_projects.iter().chain(&st.projects) {
        add(p.name.clone(), p.dir.clone());
    }
    for z in &st.dev.zed {
        if let Some(d) = z.paths.first() {
            add(z.name(), d.clone());
        }
    }
    out
}

/// The folders written in a title: words that are a path from `/` or `~/` (after a `:`, as a
/// shell's "user@host:~/dir" has it; out of brackets and quotes).
fn folders_in(title: &str) -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    title
        .split_whitespace()
        .flat_map(|w| w.split(':'))
        .map(|w| w.trim_matches(|c: char| "()[]<>\"'`,;".contains(c)))
        .filter_map(|w| match w.strip_prefix('~') {
            Some(rest) if rest.is_empty() || rest.starts_with('/') => {
                Some(home.as_ref()?.join(rest.trim_start_matches('/')))
            }
            _ if w.starts_with('/') => Some(PathBuf::from(w)),
            _ => None,
        })
        .collect()
}

/// The project folder `dir` is in (the deepest that holds it), among `known`.
fn holding(known: &[(String, PathBuf)], dir: &Path) -> Option<Context> {
    known
        .iter()
        .filter(|(_, d)| !d.as_os_str().is_empty() && dir.starts_with(d))
        .max_by_key(|(_, d)| d.components().count())
        .map(|(name, d)| Context {
            name: name.clone(),
            dir: d.clone(),
        })
}

/// The project window `w` works in, if it is a terminal or an editor in one (the module's
/// order). Nothing is read: only what is in memory.
pub(super) fn of(st: &State, w: &Window) -> Option<Context> {
    if !works_in_folders(st, w) {
        return None;
    }
    let known = projects(st);
    let title = bare_title(&w.title);
    let agent = st
        .agent_dirs
        .iter()
        .filter(|(t, _)| !title.is_empty() && t.contains(&title))
        .map(|(_, d)| d.clone());
    let pane = super::pane::of_window(st, w)
        .filter(|p| !p.cwd.is_empty())
        .map(|p| PathBuf::from(&p.cwd));
    let found = agent
        .chain(pane)
        .chain(folders_in(&w.title))
        .find_map(|d| holding(&known, &d));
    found.or_else(|| {
        let words: Vec<String> = w
            .title
            .split(|c: char| !(c.is_alphanumeric() || "-_.".contains(c)))
            .filter(|x| !x.is_empty())
            .map(str::to_lowercase)
            .collect();
        known
            .iter()
            .find(|(name, _)| words.contains(&name.to_lowercase()))
            .map(|(name, dir)| Context {
                name: name.clone(),
                dir: dir.clone(),
            })
    })
}

/// Whether row `e` is of the context's project: a file in it, its agents, its herdr workspace,
/// its Zed window or git row, a window working in it.
pub(super) fn belongs(st: &State, e: &Entry<'_>) -> bool {
    let Some(c) = st.context() else {
        return false;
    };
    match e {
        Entry::File(p, _) | Entry::FileDo(p, _) | Entry::OpenWith(p, _) => p.starts_with(&c.dir),
        Entry::Thing(plumb::Thing::Place {
            path, found: true, ..
        }) => path.starts_with(&c.dir),
        Entry::Agent(p, _) => p.dir == c.dir,
        Entry::Dev(dev::Row::Project(p) | dev::Row::ProjectDo(p, _)) => p.dir == c.dir,
        Entry::Dev(dev::Row::Herdr(w)) => w.label == c.name,
        Entry::Dev(dev::Row::Zed(z)) => z.paths.first() == Some(&c.dir),
        Entry::Window(w) | Entry::Back(w) => of(st, w).is_some_and(|x| x.dir == c.dir),
        _ => false,
    }
}

/// `rows` with the context's first, the rest after them, each in its own order (none moved
/// without a context).
pub(super) fn first<'a>(st: &State, rows: Vec<Entry<'a>>) -> Vec<Entry<'a>> {
    if st.context().is_none() {
        return rows;
    }
    let (mine, rest): (Vec<Entry<'a>>, Vec<Entry<'a>>) =
        rows.into_iter().partition(|e| belongs(st, e));
    mine.into_iter().chain(rest).collect()
}
