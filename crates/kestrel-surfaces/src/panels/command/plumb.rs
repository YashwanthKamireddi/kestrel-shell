//! Plumbing (docs/research/WORLD-UX-2026-12-15.md §1 idea 1): what a piece of text is, and
//! what can be done with it. One table reads the query, the selection (`open command
//! --selection`), a clip and, through `read`, any text another surface holds (a notification's
//! body is the next to use it).
//!
//! Two proven designs, put together:
//! - **Plan 9's plumber** (plumb(7), <https://9fans.github.io/plan9port/man/man7/plumb.html>):
//!   text is routed by an ordered list of rules, "generally in order from most specific to
//!   least", each a pattern and what follows a match. The rules are data, so one is added
//!   without touching the code that applies them: `RULES` here, each named (`Rule::name`) so a
//!   Lua rule can later be put before or after one by its name. A plumb message carries the
//!   `wdir` of the window the text came from; `Bases` is that: where a relative path or a
//!   repository is looked for.
//! - **Emacs Embark** (<https://github.com/oantolin/embark>): a target finder says what the
//!   thing at point is; each kind of target has its own keymap of actions, its default on RET.
//!   `VERBS` is that keymap per kind: its first Enter's, the rest Ctrl+K's (with a chord where
//!   the Thing → Actions table gives one, `actions::chord`).
//!
//! What only the text can tell is known at once (`read`). What needs the disk to be sure (the
//! file is there, the commit is in a repository the user has, which repository an issue is in) is
//! settled off the UI thread (`settle`); only a settled thing is offered for the query.

use super::*;
use std::path::Path;

/// What kind of thing a text is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Place,
    Commit,
    Issue,
    Link,
    Email,
    Port,
    Colour,
    Quantity,
}

impl Kind {
    /// Its heading and its row's word.
    pub fn name(self) -> &'static str {
        match self {
            Kind::Place => "File",
            Kind::Commit => "Commit",
            Kind::Issue => "Issue",
            Kind::Link => "Link",
            Kind::Email => "Email",
            Kind::Port => "Port",
            Kind::Colour => "Colour",
            Kind::Quantity => "Quantity",
        }
    }

    pub fn icon(self) -> Icon {
        match self {
            Kind::Place => Icon::Code,
            Kind::Commit => Icon::GitBranch,
            Kind::Issue => Icon::CircleDot,
            Kind::Link => Icon::Globe,
            Kind::Email => Icon::Mail,
            Kind::Port => Icon::Network,
            Kind::Colour => Icon::Pipette,
            Kind::Quantity => Icon::Calculator,
        }
    }
}

/// A piece of text read as a thing.
#[derive(Clone, Debug, PartialEq)]
pub enum Thing {
    /// A place in a file: `src/main.rs:42:5` (rustc's, ripgrep's, Claude Code's), `~/notes.md`.
    /// `path` is as written until settled (`found`), then the file found.
    Place {
        text: String,
        path: PathBuf,
        line: Option<u32>,
        col: Option<u32>,
        found: bool,
    },
    /// A commit's hash; settled: its full name, its repository and that one's web page.
    Commit {
        text: String,
        full: Option<String>,
        repo: Option<PathBuf>,
        page: Option<String>,
    },
    /// An issue or pull request (`#123`, `owner/repo#123`); settled: its repository's page.
    Issue {
        text: String,
        number: u32,
        page: Option<String>,
    },
    Link(String),
    Email(String),
    Port(u16),
    Colour {
        text: String,
        rgb: [u8; 3],
    },
    /// A number with a unit, and what it is in the usual other units (`convert::quantity`).
    Quantity {
        text: String,
        answers: Vec<Answer>,
    },
}

impl Thing {
    pub fn kind(&self) -> Kind {
        match self {
            Thing::Place { .. } => Kind::Place,
            Thing::Commit { .. } => Kind::Commit,
            Thing::Issue { .. } => Kind::Issue,
            Thing::Link(_) => Kind::Link,
            Thing::Email(_) => Kind::Email,
            Thing::Port(_) => Kind::Port,
            Thing::Colour { .. } => Kind::Colour,
            Thing::Quantity { .. } => Kind::Quantity,
        }
    }

    /// The text as written.
    pub fn text(&self) -> String {
        match self {
            Thing::Place { text, .. }
            | Thing::Commit { text, .. }
            | Thing::Issue { text, .. }
            | Thing::Colour { text, .. }
            | Thing::Quantity { text, .. }
            | Thing::Link(text)
            | Thing::Email(text) => text.clone(),
            Thing::Port(n) => format!("localhost:{n}"),
        }
    }

    /// Whether what it is was made sure of: the file found, the commit in a repository, the
    /// issue's repository known. Only the text is needed for the rest.
    pub fn settled(&self) -> bool {
        match self {
            Thing::Place { found, .. } => *found,
            Thing::Commit { repo, .. } => repo.is_some(),
            Thing::Issue { page, .. } => page.is_some(),
            _ => true,
        }
    }

    /// Whether it can be acted on as read from the text: settled, or a place (looked for when
    /// acted on, in the folders of the window the text came from). A commit or `#123` needs its
    /// repository first.
    pub fn usable(&self) -> bool {
        self.settled() || matches!(self, Thing::Place { .. })
    }

    /// Its row's second line: where it is, or what it reads as.
    pub fn note(&self) -> String {
        match self {
            Thing::Place { path, line, .. } => {
                let folder = path.parent().map(ui::home_path).unwrap_or_default();
                match line {
                    Some(l) => format!("Line {l} \u{b7} {folder}"),
                    None => folder,
                }
            }
            Thing::Commit { repo, .. } => repo
                .as_ref()
                .and_then(|r| r.file_name())
                .map_or("Commit".into(), |n| {
                    format!("Commit \u{b7} {}", n.to_string_lossy())
                }),
            Thing::Issue { page, .. } => page
                .as_deref()
                .and_then(|p| p.split_once("://"))
                .map_or("Issue".into(), |(_, r)| format!("Issue \u{b7} {r}")),
            Thing::Quantity { answers, .. } => answers
                .iter()
                .map(|a| a.text.as_str())
                .collect::<Vec<_>>()
                .join(" \u{b7} "),
            t => t.kind().name().into(),
        }
    }
}

/// How a text is read: as one thing (the query: all of it must be the thing), or for the things
/// in it (a selection, a clip, a notification: a compiler's line holds a place).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Read {
    Whole,
    Scan,
}

/// One rule: the kind of thing it finds (what a rule added from Lua names to go before or
/// after it), and what it reads in one word.
pub struct Rule {
    pub kind: Kind,
    pub find: fn(&str) -> Option<Thing>,
}

/// The rules, most specific first (plumb(7)). A word may be more than one thing (`#123` is an
/// issue and a colour): each is offered, in this order, as Embark offers every target at point.
pub const RULES: &[Rule] = &[
    Rule {
        kind: Kind::Link,
        find: link,
    },
    Rule {
        kind: Kind::Email,
        find: email,
    },
    Rule {
        kind: Kind::Port,
        find: port,
    },
    Rule {
        kind: Kind::Issue,
        find: issue,
    },
    Rule {
        kind: Kind::Colour,
        find: colour,
    },
    Rule {
        kind: Kind::Commit,
        find: commit,
    },
    Rule {
        kind: Kind::Place,
        find: place,
    },
    Rule {
        kind: Kind::Quantity,
        find: quantity,
    },
];

/// The most things a scanned text gives.
const MOST: usize = 4;

/// What `text` is (`Read::Whole`) or holds (`Read::Scan`), from the text alone: the rules'
/// order, each thing once. Settle the ones that need the disk (`settle`) before offering them.
pub fn read(text: &str, how: Read) -> Vec<Thing> {
    let t = text.trim();
    // A long text is scanned at its start (a selection can be megabytes).
    let t = &t[..t.char_indices().nth(8192).map_or(t.len(), |(i, _)| i)];
    if t.is_empty() {
        return Vec::new();
    }
    let words: Vec<&str> = match how {
        // Words with spaces between them are one thing only as a quantity ("5 km").
        Read::Whole if t.contains(char::is_whitespace) => {
            return quantity(t).into_iter().collect();
        }
        Read::Whole => vec![t],
        Read::Scan => t.split_whitespace().take(400).map(bare).collect(),
    };
    let mut out: Vec<Thing> = Vec::new();
    for w in words.into_iter().filter(|w| !w.is_empty()) {
        for r in RULES {
            if let Some(found) = (r.find)(w)
                && !out.contains(&found)
            {
                debug_assert_eq!(found.kind(), r.kind, "a rule finds its own kind");
                out.push(found);
            }
        }
        if out.len() >= MOST {
            break;
        }
    }
    out.truncate(MOST);
    out
}

/// Every place with a line in `text` (a compiler's, a test's, grep's), in the order written,
/// each once: emacs' compilation mode's list for `next-error`. Read line by line, the whole
/// text (its last places are a build's last errors). `path:line:` followed by more (grep's
/// `a.rs:12:fn x`) is read up to its line. Settle them (`settle`) before acting on them.
pub fn places(text: &str) -> Vec<Thing> {
    let mut out: Vec<Thing> = Vec::new();
    for w in text.split_whitespace().map(bare).filter(|w| !w.is_empty()) {
        let found = place(w).or_else(|| w.rsplit_once(':').and_then(|(head, _)| place(head)));
        if let Some(t @ Thing::Place { line: Some(_), .. }) = found
            && !out.contains(&t)
        {
            out.push(t);
        }
    }
    out
}

/// A word without what wraps it in prose: quotes, brackets, a sentence's last stop or comma.
fn bare(w: &str) -> &str {
    w.trim_start_matches(['"', '\'', '`', '(', '[', '<'])
        .trim_end_matches(['"', '\'', '`', ')', ']', '>', ',', '.', ';', ':', '!', '?'])
}

fn link(w: &str) -> Option<Thing> {
    let rest = w
        .strip_prefix("https://")
        .or_else(|| w.strip_prefix("http://"))?;
    (!rest.is_empty()).then(|| Thing::Link(w.into()))
}

fn email(w: &str) -> Option<Thing> {
    let w = w.strip_prefix("mailto:").unwrap_or(w);
    let (local, domain) = w.split_once('@')?;
    let local_ok = !local.is_empty()
        && local
            .chars()
            .all(|c| c.is_alphanumeric() || "._%+-".contains(c));
    let domain_ok = domain.contains('.')
        && !domain.starts_with('.')
        && !domain.ends_with('.')
        && domain
            .chars()
            .all(|c| c.is_alphanumeric() || c == '.' || c == '-');
    (local_ok && domain_ok).then(|| Thing::Email(w.into()))
}

/// `:5173`, `localhost:3000`, `127.0.0.1:8080`, `0.0.0.0:80`, `[::1]:443`.
fn port(w: &str) -> Option<Thing> {
    let (host, n) = w.rsplit_once(':')?;
    if !matches!(
        host,
        "" | "localhost" | "127.0.0.1" | "0.0.0.0" | "[::1]" | "[::]"
    ) || n.is_empty()
        || n.len() > 5
        || !n.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let n: u16 = n.parse().ok().filter(|n| *n > 0)?;
    Some(Thing::Port(n))
}

/// `#123` in the repository the text came from, or `owner/repo#123` on GitHub.
fn issue(w: &str) -> Option<Thing> {
    let (repo, n) = w.split_once('#')?;
    if n.is_empty() || n.len() > 7 || n.starts_with('0') || !n.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let number = n.parse().ok()?;
    let page = if repo.is_empty() {
        None
    } else {
        let (owner, name) = repo.split_once('/')?;
        let part = |s: &str| {
            !s.is_empty()
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c))
        };
        if !part(owner) || !part(name) {
            return None;
        }
        Some(format!("https://github.com/{repo}"))
    };
    Some(Thing::Issue {
        text: w.into(),
        number,
        page,
    })
}

/// `#rgb`, `#rrggbb` or `#rrggbbaa`.
fn colour(w: &str) -> Option<Thing> {
    let hex = w.strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 6 | 8) || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let digit = |i: usize, n: usize| u8::from_str_radix(&hex[i..i + n], 16).ok();
    let rgb = if hex.len() == 3 {
        [digit(0, 1)? * 17, digit(1, 1)? * 17, digit(2, 1)? * 17]
    } else {
        [digit(0, 2)?, digit(2, 2)?, digit(4, 2)?]
    };
    Some(Thing::Colour {
        text: w.into(),
        rgb,
    })
}

/// 7 to 40 hex digits with a digit and a letter among them (a word like "defaced" is not
/// asked of the disk): a commit, once a repository has it (`settle`).
fn commit(w: &str) -> Option<Thing> {
    let ok = (7..=40).contains(&w.len())
        && w.bytes().all(|b| b.is_ascii_hexdigit())
        && w.bytes().any(|b| b.is_ascii_digit())
        && w.bytes().any(|b| b.is_ascii_alphabetic());
    ok.then(|| Thing::Commit {
        text: w.into(),
        full: None,
        repo: None,
        page: None,
    })
}

/// `path:line[:col]`, an absolute or home path, or a relative path with a folder and an
/// extension (`src/main.rs`).
fn place(w: &str) -> Option<Thing> {
    if w.contains("://") {
        return None;
    }
    // The numbers at the end: `a.rs:42:5`, `a.rs:42`.
    let mut parts = w.rsplitn(3, ':');
    let last = parts.next()?;
    let number = |s: &str| {
        (!s.is_empty() && s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit()))
            .then(|| s.parse::<u32>().ok())
            .flatten()
            .filter(|n| *n > 0)
    };
    let (path, line, col) = match (number(last), parts.next(), parts.next()) {
        (Some(c), Some(l), Some(p)) if number(l).is_some() => (p, number(l), Some(c)),
        (Some(l), Some(p), rest) => {
            let p = match rest {
                Some(r) => &w[..r.len() + 1 + p.len()],
                None => p,
            };
            (p, Some(l), None)
        }
        _ => (w, None, None),
    };
    if path.is_empty() || !path.chars().any(char::is_alphabetic) || path.contains(':') {
        return None;
    }
    let name = path.rsplit('/').next().unwrap_or(path);
    let extension = name
        .rsplit_once('.')
        .is_some_and(|(stem, ext)| !stem.is_empty() && ext.chars().all(char::is_alphanumeric));
    let rooted = ["/", "~/", "./", "../"].iter().any(|p| path.starts_with(p));
    let ok = if line.is_some() {
        rooted || path.contains('/') || extension
    } else {
        rooted || (path.contains('/') && extension)
    };
    ok.then(|| Thing::Place {
        text: w.into(),
        path: PathBuf::from(path),
        line,
        col,
        found: false,
    })
}

fn quantity(w: &str) -> Option<Thing> {
    let answers = super::convert::quantity(w);
    (!answers.is_empty()).then(|| Thing::Quantity {
        text: w.into(),
        answers,
    })
}

// --- Where a text came from ------------------------------------------------------------------

/// Where a relative place and a repository are looked for, most likely first: the folders the
/// window the text came from works in (its process's and its children's: a terminal's shells),
/// then the user's projects (plumb(7)'s `wdir`).
#[derive(Clone, Debug, Default)]
pub struct Bases {
    /// Folders known first: the project Command opened over (`context`), a pane's own.
    pub dirs: Vec<PathBuf>,
    /// The window's process.
    pub pid: Option<u32>,
    /// The user's projects (the recent ones first), and the folder they are under.
    pub projects: Vec<PathBuf>,
    pub under: Option<PathBuf>,
}

impl Bases {
    /// For the window `pid` runs in (none: the window in front), with the user's projects as the
    /// surface knows them.
    pub(super) fn of(st: &State, live: &Live, pid: Option<u32>) -> Bases {
        let front = || {
            live.windows
                .iter()
                .filter(|w| w.pid != 0)
                .min_by_key(|w| w.focus)
                .map(|w| w.pid)
        };
        let mut projects: Vec<PathBuf> = st.recent_projects.iter().map(|p| p.dir.clone()).collect();
        for p in &st.projects {
            if !projects.contains(&p.dir) {
                projects.push(p.dir.clone());
            }
        }
        Bases {
            dirs: st.context().iter().map(|c| c.dir.clone()).collect(),
            pid: pid.filter(|p| *p != 0).or_else(front),
            projects,
            under: (!st.projects_dir.as_os_str().is_empty()).then(|| st.projects_dir.clone()),
        }
    }

    /// The folders, in order, each once. Blocking (the process tree and a folder listing).
    pub fn folders(&self) -> Vec<PathBuf> {
        let mut out: Vec<PathBuf> = Vec::new();
        let mut add = |p: PathBuf| {
            if !out.contains(&p) {
                out.push(p);
            }
        };
        for d in &self.dirs {
            add(d.clone());
        }
        if let Some(pid) = self.pid {
            for d in working_dirs(pid) {
                add(d);
            }
        }
        for p in &self.projects {
            add(p.clone());
        }
        if let Some(under) = &self.under
            && let Ok(rd) = std::fs::read_dir(under)
        {
            let mut found: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| p.join(".git").exists())
                .collect();
            found.sort();
            for p in found {
                add(p);
            }
        }
        out
    }
}

/// The working folders of process `pid` and its descendants, the deepest (a terminal's shell,
/// the editor in it) first. Read from /proc (`task/*/children`), a few dozen at most.
fn working_dirs(pid: u32) -> Vec<PathBuf> {
    const MOST: usize = 48;
    let mut seen = vec![pid];
    let mut i = 0;
    while i < seen.len() && seen.len() < MOST {
        let p = seen[i];
        i += 1;
        let Ok(tasks) = std::fs::read_dir(format!("/proc/{p}/task")) else {
            continue;
        };
        for t in tasks.flatten() {
            let kids = std::fs::read_to_string(t.path().join("children")).unwrap_or_default();
            for k in kids
                .split_whitespace()
                .filter_map(|k| k.parse::<u32>().ok())
            {
                if !seen.contains(&k) && seen.len() < MOST {
                    seen.push(k);
                }
            }
        }
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for p in seen.into_iter().rev() {
        if let Ok(d) = std::fs::read_link(format!("/proc/{p}/cwd"))
            && !out.contains(&d)
        {
            out.push(d);
        }
    }
    out
}

/// `things` made sure of against `bases`: a place found where it is (relative to the first
/// folder that has it), a commit in the first repository that has it, an issue's repository the
/// first with a web page. What can't be made sure of is left out. Blocking.
pub fn settle(things: Vec<Thing>, bases: &Bases) -> Vec<Thing> {
    let mut folders: Option<Vec<PathBuf>> = None;
    let mut folders = || -> Vec<PathBuf> { folders.get_or_insert_with(|| bases.folders()).clone() };
    let repos = |folders: &[PathBuf]| -> Vec<PathBuf> {
        let mut v: Vec<PathBuf> = Vec::new();
        for r in folders.iter().filter_map(|f| crate::services::git::root(f)) {
            if !v.contains(&r) {
                v.push(r);
            }
        }
        v
    };
    things
        .into_iter()
        .filter_map(|t| match t {
            t if t.settled() => Some(t),
            Thing::Place {
                text,
                path,
                line,
                col,
                ..
            } => {
                let path = find(&path, &folders())?;
                Some(Thing::Place {
                    text,
                    path,
                    line,
                    col,
                    found: true,
                })
            }
            Thing::Commit { text, .. } => repos(&folders()).into_iter().find_map(|r| {
                let full = crate::services::git::object(&r, &text)?;
                Some(Thing::Commit {
                    text: text.clone(),
                    full: Some(full),
                    page: crate::services::git::page(&r),
                    repo: Some(r),
                })
            }),
            Thing::Issue { text, number, .. } => {
                let page = repos(&folders())
                    .iter()
                    .find_map(|r| crate::services::git::page(r))?;
                Some(Thing::Issue {
                    text,
                    number,
                    page: Some(page),
                })
            }
            t => Some(t),
        })
        .collect()
}

/// `path` as a file that is there: itself when absolute (`~` read as home), else under the
/// first of `folders` that has it. Blocking (a stat each).
fn find(path: &Path, folders: &[PathBuf]) -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    if let Ok(rest) = path.strip_prefix("~") {
        return Some(home()?.join(rest)).filter(|p| p.exists());
    }
    if path.is_absolute() {
        return path.exists().then(|| path.to_path_buf());
    }
    folders
        .iter()
        .map(|f| f.join(path))
        .find(|p| p.exists())
        .map(|p| clean(&p))
}

/// `a/./b/../c` as `a/c`, without touching the disk.
fn clean(p: &Path) -> PathBuf {
    use std::path::Component;
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

// --- What can be done with a thing -----------------------------------------------------------

/// One thing a thing can have done to it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verb {
    /// In the user's editor, at the line.
    Edit,
    /// In the app that opens its kind.
    OpenFile,
    ShowFolder,
    /// Its page (a commit's, an issue's), or a link.
    Open,
    /// `git show` in a terminal, in its repository.
    GitShow,
    Mail,
    /// In the browser (a port).
    Browse,
    /// The Running scope, narrowed to it (a port).
    ShowRunning,
    /// Its text copied: a path (absolute once found), a hash (whole), a page, an address.
    Copy,
    /// A colour in another form.
    CopyRgb,
    CopyHsl,
    /// A quantity's `n`th answer copied.
    CopyAnswer(u8),
}

/// Each kind's actions, its default first (Embark's keymap per kind).
const VERBS: &[(Kind, &[Verb])] = &[
    (
        Kind::Place,
        &[Verb::Edit, Verb::OpenFile, Verb::ShowFolder, Verb::Copy],
    ),
    (Kind::Commit, &[Verb::Open, Verb::GitShow, Verb::Copy]),
    (Kind::Issue, &[Verb::Open, Verb::Copy]),
    (Kind::Link, &[Verb::Open, Verb::Copy]),
    (Kind::Email, &[Verb::Mail, Verb::Copy]),
    (Kind::Port, &[Verb::Browse, Verb::Copy, Verb::ShowRunning]),
    (Kind::Colour, &[Verb::Copy, Verb::CopyRgb, Verb::CopyHsl]),
    (
        Kind::Quantity,
        &[
            Verb::CopyAnswer(0),
            Verb::CopyAnswer(1),
            Verb::CopyAnswer(2),
        ],
    ),
];

/// What can be done with `t`, its default first: its kind's actions that apply to it (a
/// commit with no web page shows itself with `git show`, so that is not offered twice).
pub fn verbs(t: &Thing) -> Vec<Verb> {
    let all = VERBS
        .iter()
        .find(|(k, _)| *k == t.kind())
        .map_or(&[][..], |(_, v)| v);
    all.iter()
        .copied()
        .filter(|v| match (v, t) {
            (Verb::GitShow, Thing::Commit { page, .. }) => page.is_some(),
            (Verb::CopyAnswer(i), Thing::Quantity { answers, .. }) => {
                usize::from(*i) < answers.len()
            }
            _ => true,
        })
        .collect()
}

/// The editor a place opens in: `editor` in config.toml, else $VISUAL or $EDITOR.
pub(super) fn editor(configured: Option<&str>) -> Option<String> {
    configured
        .map(str::to_string)
        .or_else(|| std::env::var("VISUAL").ok())
        .or_else(|| std::env::var("EDITOR").ok())
        .filter(|e| !e.trim().is_empty())
}

/// An editor's program name ("nvim" for "/usr/bin/nvim -p").
fn program(editor: &str) -> &str {
    let first = editor.split_whitespace().next().unwrap_or(editor);
    first.rsplit('/').next().unwrap_or(first)
}

/// How an editor is told the line: Vim's family and most terminal editors take `+LINE FILE`;
/// Helix, Zed and Sublime `FILE:LINE:COL`; VS Code `-g FILE:LINE:COL`. And whether it runs in a
/// terminal. An editor not listed is taken as a terminal one with `+LINE` ($EDITOR's custom).
const EDITORS: &[(&str, Form, bool)] = &[
    ("nvim", Form::Plus, true),
    ("vim", Form::Plus, true),
    ("vi", Form::Plus, true),
    ("nano", Form::Plus, true),
    ("micro", Form::Plus, true),
    ("kak", Form::Plus, true),
    ("hx", Form::Colon, true),
    ("helix", Form::Colon, true),
    ("emacs", Form::Plus, false),
    ("gedit", Form::Plus, false),
    ("gnome-text-editor", Form::Plus, false),
    ("zed", Form::Colon, false),
    ("zeditor", Form::Colon, false),
    ("subl", Form::Colon, false),
    ("code", Form::Goto, false),
    ("codium", Form::Goto, false),
    ("cursor", Form::Goto, false),
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Form {
    Plus,
    Colon,
    Goto,
}

/// `s` quoted for `sh`.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}

/// The command line that opens `file` at `line`/`col` in `editor`, in `dir` (its project):
/// a terminal editor in the default terminal, started in the project so its tools find it.
fn edit_line(
    editor: &str,
    file: &Path,
    line: Option<u32>,
    col: Option<u32>,
    dir: &Path,
) -> Result<String, String> {
    let (form, terminal) = EDITORS
        .iter()
        .find(|(n, ..)| *n == program(editor))
        .map_or((Form::Plus, true), |(_, f, t)| (*f, *t));
    let f = file.to_string_lossy();
    let at = |sep: &str| {
        let mut s = f.to_string();
        if let Some(l) = line {
            s = format!("{s}{sep}{l}");
            if let Some(c) = col {
                s = format!("{s}{sep}{c}");
            }
        }
        quote(&s)
    };
    let cmd = match (form, line) {
        (Form::Plus, Some(l)) => format!("{editor} +{l} {}", quote(&f)),
        (Form::Plus, None) => format!("{editor} {}", quote(&f)),
        (Form::Colon, _) => format!("{editor} {}", at(":")),
        (Form::Goto, _) => format!("{editor} -g {}", at(":")),
    };
    if !terminal {
        return Ok(cmd);
    }
    let script = format!("cd {} && exec {cmd}", quote(&dir.to_string_lossy()));
    let title = file
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    crate::services::defaults::in_terminal(&format!("sh -c {}", quote(&script)), Some(&title))
}

/// A colour in CSS's `rgb()` and `hsl()`.
fn css(rgb: [u8; 3], hsl: bool) -> String {
    let [r, g, b] = rgb;
    if !hsl {
        return format!("rgb({r}, {g}, {b})");
    }
    let (r, g, b) = (
        f32::from(r) / 255.0,
        f32::from(g) / 255.0,
        f32::from(b) / 255.0,
    );
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let l = (max + min) / 2.0;
    let d = max - min;
    let (h, s) = if d == 0.0 {
        (0.0, 0.0)
    } else {
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            60.0 * ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            60.0 * ((b - r) / d + 2.0)
        } else {
            60.0 * ((r - g) / d + 4.0)
        };
        (h, s)
    };
    format!(
        "hsl({}, {}%, {}%)",
        h.round() as i32,
        (s * 100.0).round() as i32,
        (l * 100.0).round() as i32
    )
}

/// A colour as `#rrggbb`.
fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

/// What `v` does to `t`, in words (the menu's and the detail's).
pub fn label(t: &Thing, v: Verb, editor: Option<&str>) -> String {
    let host = |page: &Option<String>| {
        page.as_deref()
            .and_then(|p| p.split_once("://"))
            .map(|(_, r)| r.split('/').next().unwrap_or(r).to_string())
    };
    match (v, t) {
        (Verb::Edit, Thing::Place { line, .. }) => {
            let ed = editor.map_or("the editor".to_string(), |e| program(e).to_string());
            match line {
                Some(l) => format!("Open in {ed} at line {l}"),
                None => format!("Open in {ed}"),
            }
        }
        (Verb::OpenFile, _) => "Open with its app".into(),
        (Verb::ShowFolder, _) => "Show in folder".into(),
        (Verb::Open, Thing::Commit { page, .. }) => match host(page) {
            Some(h) => format!("Show on {h}"),
            None => "Show the commit".into(),
        },
        (Verb::Open, Thing::Issue { number, page, .. }) => match host(page) {
            Some(h) => format!("Open #{number} on {h}"),
            None => format!("Open #{number}"),
        },
        (Verb::Open, _) => "Open link".into(),
        (Verb::GitShow, _) => "Show with git in a terminal".into(),
        (Verb::Mail, _) => "Write an email".into(),
        (Verb::Browse, Thing::Port(n)) => format!("Open localhost:{n}"),
        (Verb::Browse, _) => "Open in the browser".into(),
        (Verb::ShowRunning, _) => "Show in Running".into(),
        (Verb::Copy, Thing::Place { .. }) => "Copy path".into(),
        (Verb::Copy, Thing::Commit { .. }) => "Copy hash".into(),
        (Verb::Copy, Thing::Issue { .. }) => "Copy link".into(),
        (Verb::Copy, Thing::Port(_) | Thing::Email(_)) => "Copy address".into(),
        (Verb::Copy, Thing::Colour { rgb, .. }) => format!("Copy {}", hex(*rgb)),
        (Verb::Copy, _) => "Copy".into(),
        (Verb::CopyRgb, Thing::Colour { rgb, .. }) => format!("Copy {}", css(*rgb, false)),
        (Verb::CopyHsl, Thing::Colour { rgb, .. }) => format!("Copy {}", css(*rgb, true)),
        (Verb::CopyAnswer(i), Thing::Quantity { answers, .. }) => answers
            .get(usize::from(i))
            .map_or("Copy".into(), |a| format!("Copy {}", a.text)),
        _ => "Copy".into(),
    }
}

pub fn icon(v: Verb) -> Icon {
    match v {
        Verb::Edit => Icon::Pencil,
        Verb::OpenFile => Icon::File,
        Verb::ShowFolder => Icon::Folder,
        Verb::Open | Verb::Browse => Icon::ArrowOutward,
        Verb::GitShow => Icon::Terminal,
        Verb::Mail => Icon::Mail,
        Verb::ShowRunning => Icon::Activity,
        Verb::Copy | Verb::CopyRgb | Verb::CopyHsl | Verb::CopyAnswer(_) => Icon::Copy,
    }
}

/// The page a commit or an issue is on.
fn page_of(t: &Thing) -> Option<String> {
    match t {
        Thing::Commit {
            page: Some(p),
            full,
            text,
            ..
        } => {
            let hash = full.as_deref().unwrap_or(text);
            // GitLab puts its own pages under `/-/`.
            Some(if p.contains("gitlab") {
                format!("{p}/-/commit/{hash}")
            } else {
                format!("{p}/commit/{hash}")
            })
        }
        Thing::Issue {
            page: Some(p),
            number,
            ..
        } => Some(if p.contains("gitlab") {
            format!("{p}/-/issues/{number}")
        } else {
            // GitHub, Gitea and Forgejo send an issue's number to its pull request when it is one.
            format!("{p}/issues/{number}")
        }),
        Thing::Link(u) => Some(u.clone()),
        _ => None,
    }
}

/// `v` done to `t`. A place not found yet is looked for first (from a clip: in `bases`), off
/// the UI thread; what fails says why on the island.
pub(super) fn act(t: &Thing, v: Verb, editor: Option<String>, bases: Bases) -> Act {
    let copy = |text: String| {
        Act::Try(
            "Not copied",
            Task::future(crate::panels::clipboard::copy_text(text)),
        )
        .and(Act::Close)
    };
    let open = |target: String| Act::Dispatch(Action::Open(target)).and(Act::Close);
    match (v, t) {
        (
            Verb::Edit | Verb::OpenFile | Verb::ShowFolder | Verb::Copy,
            Thing::Place {
                path, line, col, ..
            },
        ) => {
            let (path, line, col) = (path.clone(), *line, *col);
            let what = match v {
                Verb::Copy => "Not copied",
                _ => "Not opened",
            };
            /// What is done once the file is found.
            enum Then {
                Run(Action),
                Copy(String),
            }
            Act::Try(
                what,
                Task::future(async move {
                    let shown = path.display().to_string();
                    let then = super::super::blocking("Finding a file", move || {
                        let file = find(&path, &bases.folders())
                            .ok_or_else(|| format!("{shown} is in none of your folders"))?;
                        let name = file.to_string_lossy().into_owned();
                        let dir = file
                            .parent()
                            .and_then(crate::services::git::root)
                            .or_else(|| file.parent().map(Path::to_path_buf))
                            .unwrap_or_default();
                        Ok::<_, String>(match (v, editor) {
                            (Verb::Edit, Some(e)) => {
                                Then::Run(Action::Exec(edit_line(&e, &file, line, col, &dir)?))
                            }
                            (Verb::ShowFolder, _) => Then::Run(Action::Open(
                                file.parent()
                                    .unwrap_or(&file)
                                    .to_string_lossy()
                                    .into_owned(),
                            )),
                            (Verb::Copy, _) => Then::Copy(name),
                            // No editor set: the app that opens its kind.
                            _ => Then::Run(Action::Open(name)),
                        })
                    })
                    .await??;
                    match then {
                        Then::Run(a) => crate::services::compositor::run(a).await,
                        Then::Copy(text) => crate::panels::clipboard::copy_text(text).await,
                    }
                }),
            )
            .and(Act::Close)
        }
        (Verb::Open, t) => match page_of(t) {
            Some(p) => open(p),
            // No web page: shown with git, in its repository.
            None => act(t, Verb::GitShow, editor, bases),
        },
        (
            Verb::GitShow,
            Thing::Commit {
                repo: Some(r),
                full,
                text,
                ..
            },
        ) => {
            let hash = full.clone().unwrap_or_else(|| text.clone());
            let script = format!(
                "git -C {} show {}; exec \"${{SHELL:-sh}}\"",
                quote(&r.to_string_lossy()),
                quote(&hash)
            );
            match crate::services::defaults::in_terminal(
                &format!("sh -c {}", quote(&script)),
                Some(&hash[..hash.len().min(7)]),
            ) {
                Ok(line) => Act::Dispatch(Action::Exec(line)).and(Act::Close),
                Err(why) => Act::Failed("Not shown".into(), why),
            }
        }
        (Verb::Mail, Thing::Email(a)) => open(format!("mailto:{a}")),
        (Verb::Browse, Thing::Port(n)) => open(format!("http://localhost:{n}")),
        (Verb::Copy, Thing::Commit { full, text, .. }) => {
            copy(full.clone().unwrap_or_else(|| text.clone()))
        }
        (Verb::Copy, Thing::Issue { .. }) => match page_of(t) {
            Some(p) => copy(p),
            None => Act::None,
        },
        (Verb::Copy, Thing::Colour { rgb, .. }) => copy(hex(*rgb)),
        (Verb::CopyRgb, Thing::Colour { rgb, .. }) => copy(css(*rgb, false)),
        (Verb::CopyHsl, Thing::Colour { rgb, .. }) => copy(css(*rgb, true)),
        (Verb::CopyAnswer(i), Thing::Quantity { answers, .. }) => {
            match answers.get(usize::from(i)) {
                Some(a) => copy(a.text.clone()),
                None => Act::None,
            }
        }
        (Verb::Copy, t) => copy(t.text()),
        // Handled by the surface (`ShowRunning` moves it), or nothing for this kind.
        _ => Act::None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn kinds(text: &str, how: Read) -> Vec<Kind> {
        read(text, how).iter().map(Thing::kind).collect()
    }

    #[test]
    fn each_kind_is_read_from_the_text_alone() {
        use Kind::*;
        assert_eq!(kinds("src/main.rs:42", Read::Whole), [Place]);
        assert_eq!(kinds("https://example.org/a", Read::Whole), [Link]);
        assert_eq!(kinds("me@example.org", Read::Whole), [Email]);
        assert_eq!(kinds("localhost:5173", Read::Whole), [Port]);
        assert_eq!(kinds(":3000", Read::Whole), [Port]);
        // A number after `#` is an issue, and (three hex digits) a colour too.
        assert_eq!(kinds("#123", Read::Whole), [Issue, Colour]);
        assert_eq!(kinds("#4c8df6", Read::Whole), [Colour]);
        assert_eq!(kinds("serde-rs/json#1024", Read::Whole), [Issue]);
        assert_eq!(kinds("a1b2c3d", Read::Whole), [Commit]);
        assert_eq!(kinds("5 km", Read::Whole), [Quantity]);
        assert_eq!(kinds("300MiB", Read::Whole), [Quantity]);
        // Not things: a word, a time, a sentence, a host and port is a place to look for.
        assert!(kinds("firefox", Read::Whole).is_empty());
        assert!(kinds("12:30", Read::Whole).is_empty());
        assert!(kinds("defaced", Read::Whole).is_empty());
        assert!(kinds("open the file", Read::Whole).is_empty());
    }

    #[test]
    fn a_place_keeps_its_line_and_column() {
        let p = |t: &str| match read(t, Read::Whole).into_iter().next() {
            Some(Thing::Place {
                path, line, col, ..
            }) => Some((path.display().to_string(), line, col)),
            _ => None,
        };
        assert_eq!(
            p("src/main.rs:42:5"),
            Some(("src/main.rs".into(), Some(42), Some(5)))
        );
        assert_eq!(p("main.rs:7"), Some(("main.rs".into(), Some(7), None)));
        assert_eq!(p("~/notes.md"), Some(("~/notes.md".into(), None, None)));
        assert_eq!(
            p("crates/a/b.toml"),
            Some(("crates/a/b.toml".into(), None, None))
        );
        // A name with no folder and no line is a word, not a place.
        assert_eq!(p("notes.md"), None);
    }

    /// A compiler's line, scanned: the place in it, without its wrapping.
    #[test]
    fn a_scanned_text_gives_the_things_in_it() {
        let found = read(
            "error[E0308]: mismatched types\n  --> src/app/mod.rs:120:9 (see https://doc.rust-lang.org/E0308.html).",
            Read::Scan,
        );
        let texts: Vec<String> = found.iter().map(Thing::text).collect();
        assert_eq!(
            texts,
            [
                "src/app/mod.rs:120:9",
                "https://doc.rust-lang.org/E0308.html"
            ]
        );
    }

    #[test]
    fn every_kind_has_a_default_and_verbs_that_apply() {
        for t in [
            "src/main.rs:42",
            "a1b2c3d",
            "#12",
            "https://x.org",
            "a@b.org",
            ":80",
            "#fff",
            "5 km",
        ] {
            for thing in read(t, Read::Whole) {
                assert!(!verbs(&thing).is_empty(), "{t}");
            }
        }
        // A commit with no web page shows itself with git: not offered twice.
        let c = &read("a1b2c3d", Read::Whole)[0];
        assert!(!verbs(c).contains(&Verb::GitShow));
    }

    #[test]
    fn a_place_opens_in_the_editor_at_its_line() {
        let dir = Path::new("/p/kestrel");
        let file = Path::new("/p/kestrel/src/main.rs");
        let gui = edit_line("zed", file, Some(42), Some(5), dir).unwrap();
        assert_eq!(gui, "zed '/p/kestrel/src/main.rs:42:5'");
        let code = edit_line("code", file, Some(42), None, dir).unwrap();
        assert_eq!(code, "code -g '/p/kestrel/src/main.rs:42'");
        // A terminal editor: in the project, at the line (in whatever terminal is set up).
        if let Ok(t) = edit_line("nvim", file, Some(42), None, dir) {
            assert!(t.contains("exec nvim +42"), "{t}");
            assert!(t.contains("cd "), "{t}");
        }
    }

    #[test]
    fn colours_copy_in_each_form() {
        assert_eq!(hex([76, 141, 246]), "#4c8df6");
        assert_eq!(css([255, 0, 0], false), "rgb(255, 0, 0)");
        assert_eq!(css([255, 0, 0], true), "hsl(0, 100%, 50%)");
        assert_eq!(css([128, 128, 128], true), "hsl(0, 0%, 50%)");
    }

    /// Settled against real folders: a relative place is found under the folder that has it, a
    /// place nowhere is left out.
    #[test]
    fn a_relative_place_is_found_where_it_is() {
        let root = std::env::temp_dir().join(format!("kestrel-plumb-{}", std::process::id()));
        let _ = std::fs::create_dir_all(root.join("proj/src"));
        std::fs::write(root.join("proj/src/main.rs"), "fn main() {}").unwrap();
        let bases = Bases {
            dirs: Vec::new(),
            pid: None,
            projects: vec![root.join("other"), root.join("proj")],
            under: None,
        };
        let found = settle(read("src/main.rs:1", Read::Whole), &bases);
        match found.as_slice() {
            [Thing::Place { path, .. }] => assert_eq!(*path, root.join("proj/src/main.rs")),
            f => panic!("{f:?}"),
        }
        assert!(settle(read("src/none.rs:1", Read::Whole), &bases).is_empty());
        let _ = std::fs::remove_dir_all(&root);
    }
}
