//! Opening a file, folder or link with its default app, done directly (no `xdg-open`): the
//! type from the shared MIME database (`mime/globs2`, `subclasses`, `aliases` in each data
//! directory, by the shared-mime-info spec), its default app from mimeapps.list (crate::xdg),
//! that app's command line from its desktop file (crate::defaults::command_for). The caller
//! starts the command through the compositor, so the app is never kestrel's child.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

struct Glob {
    weight: u32,
    mime: String,
    case_sensitive: bool,
    /// The pattern's characters, lower-cased unless it is case-sensitive (made once).
    chars: Vec<char>,
}

struct Db {
    /// Every pattern, in the files' order (a tie goes to the first).
    globs: Vec<Glob>,
    /// The `*.suffix` patterns (all but a few dozen of ~1,500), by their suffix: lower-cased
    /// ones in `suffix`, case-sensitive ones as written in `suffix_cs`. Each name looks up its
    /// own suffixes instead of trying every pattern (xdgmime's suffix tree, as a map).
    suffix: HashMap<String, Vec<usize>>,
    suffix_cs: HashMap<String, Vec<usize>>,
    /// The rest (literal names, `README*`, `*.[1-9]`…), tried one by one.
    other: Vec<usize>,
    /// type → its parent types (`text/rust` → `text/plain`).
    parents: HashMap<String, Vec<String>>,
    /// alias → its real type.
    aliases: HashMap<String, String>,
}

/// The database, read once (it changes only when packages install new types).
fn db() -> &'static Db {
    static DB: OnceLock<Db> = OnceLock::new();
    DB.get_or_init(|| {
        let mut db = Db {
            globs: Vec::new(),
            suffix: HashMap::new(),
            suffix_cs: HashMap::new(),
            other: Vec::new(),
            parents: HashMap::new(),
            aliases: HashMap::new(),
        };
        // The user's directory first: its entries win (read first, kept first below).
        for dir in crate::xdg::data_all() {
            let mime = dir.join("mime");
            if let Ok(t) = std::fs::read_to_string(mime.join("globs2")) {
                for l in t.lines().filter(|l| !l.starts_with('#')) {
                    let mut f = l.split(':');
                    let (Some(w), Some(m), Some(p)) = (f.next(), f.next(), f.next()) else {
                        continue;
                    };
                    if p == "__NOGLOBS__" {
                        continue;
                    }
                    let case_sensitive = f.next().is_some_and(|flags| flags.contains("cs"));
                    let chars = if case_sensitive {
                        p.chars().collect()
                    } else {
                        p.to_lowercase().chars().collect()
                    };
                    let i = db.globs.len();
                    match p.strip_prefix("*.") {
                        Some(s) if !s.contains(['*', '?', '[']) => {
                            let (map, key) = if case_sensitive {
                                (&mut db.suffix_cs, s.to_string())
                            } else {
                                (&mut db.suffix, s.to_lowercase())
                            };
                            map.entry(key).or_default().push(i);
                        }
                        _ => db.other.push(i),
                    }
                    db.globs.push(Glob {
                        weight: w.parse().unwrap_or(50),
                        mime: m.into(),
                        case_sensitive,
                        chars,
                    });
                }
            }
            if let Ok(t) = std::fs::read_to_string(mime.join("subclasses")) {
                for (child, parent) in t.lines().filter_map(|l| l.split_once(' ')) {
                    db.parents
                        .entry(child.into())
                        .or_default()
                        .push(parent.into());
                }
            }
            if let Ok(t) = std::fs::read_to_string(mime.join("aliases")) {
                for (alias, real) in t.lines().filter_map(|l| l.split_once(' ')) {
                    db.aliases
                        .entry(alias.into())
                        .or_insert_with(|| real.into());
                }
            }
        }
        db
    })
}

/// `*`, `?` and `[…]` glob matching, as fnmatch does for file names.
fn glob_match(pattern: &[char], name: &[char]) -> bool {
    match pattern.first() {
        None => name.is_empty(),
        Some('*') => (0..=name.len()).any(|i| glob_match(&pattern[1..], &name[i..])),
        Some('?') => !name.is_empty() && glob_match(&pattern[1..], &name[1..]),
        Some('[') => {
            let Some(end) = pattern
                .iter()
                .skip(1)
                .position(|c| *c == ']')
                .map(|i| i + 1)
            else {
                return name.first() == Some(&'[') && glob_match(&pattern[1..], &name[1..]);
            };
            let Some(c) = name.first() else {
                return false;
            };
            let set = &pattern[1..end];
            let (negate, set) = match set.first() {
                Some('!' | '^') => (true, &set[1..]),
                _ => (false, set),
            };
            let mut hit = false;
            let mut i = 0;
            while i < set.len() {
                if i + 2 < set.len() && set[i + 1] == '-' {
                    hit |= (set[i]..=set[i + 2]).contains(c);
                    i += 3;
                } else {
                    hit |= set[i] == *c;
                    i += 1;
                }
            }
            hit != negate && glob_match(&pattern[end + 1..], &name[1..])
        }
        Some(p) => name.first() == Some(p) && glob_match(&pattern[1..], &name[1..]),
    }
}

/// `name` matches the shell-style `pattern` (`*`, `?`, `[…]`).
pub fn glob_matches(pattern: &str, name: &str) -> bool {
    glob_match(
        &pattern.chars().collect::<Vec<_>>(),
        &name.chars().collect::<Vec<_>>(),
    )
}

/// The type a file name says it is: of the patterns that match, the highest weight, then the
/// longest pattern, then the first (shared-mime-info, "Recommended checking order"). Its own
/// suffixes are looked up (`Db::suffix`), the few other patterns tried: every file of a folder
/// tried all ~1,500 patterns, building each one's characters again, before the file picker
/// could show (~1 s for 5,000 files).
pub fn type_by_name(name: &str) -> Option<String> {
    let d = db();
    let lower = name.to_lowercase();
    // The best so far: (weight, pattern length, its place in the files, reversed for ties).
    let mut best: Option<(u32, usize, std::cmp::Reverse<usize>)> = None;
    let mut consider = |i: usize| {
        let g = &d.globs[i];
        let key = (g.weight, g.chars.len(), std::cmp::Reverse(i));
        if best.is_none_or(|b| key > b) {
            best = Some(key);
        }
    };
    for (at, _) in name.match_indices('.') {
        d.suffix_cs
            .get(&name[at + 1..])
            .into_iter()
            .flatten()
            .for_each(|&i| consider(i));
    }
    for (at, _) in lower.match_indices('.') {
        d.suffix
            .get(&lower[at + 1..])
            .into_iter()
            .flatten()
            .for_each(|&i| consider(i));
    }
    if !d.other.is_empty() {
        let exact: Vec<char> = name.chars().collect();
        let low: Vec<char> = lower.chars().collect();
        for &i in &d.other {
            let g = &d.globs[i];
            if glob_match(&g.chars, if g.case_sensitive { &exact } else { &low }) {
                consider(i);
            }
        }
    }
    best.map(|(_, _, std::cmp::Reverse(i))| d.globs[i].mime.clone())
}

/// The type of what is at `path`: a folder, the name's type, else plain text when it reads
/// as text (the database's own fallback rule), else unknown bytes.
pub fn type_of(path: &Path) -> String {
    if path.is_dir() {
        return "inode/directory".into();
    }
    if let Some(m) = path
        .file_name()
        .and_then(|n| type_by_name(&n.to_string_lossy()))
    {
        return m;
    }
    let mut head = vec![0u8; 4096];
    let n = std::fs::File::open(path)
        .and_then(|mut f| std::io::Read::read(&mut f, &mut head))
        .unwrap_or(0);
    let head = &head[..n];
    // UTF-16 with its byte-order mark is text too (Windows' desktop.ini).
    if head.starts_with(&[0xff, 0xfe]) || head.starts_with(&[0xfe, 0xff]) {
        return "text/plain".into();
    }
    let text = !head.contains(&0)
        && match std::str::from_utf8(head) {
            Ok(_) => true,
            // A character cut at the 4 KiB edge is still text.
            Err(e) => e.error_len().is_none(),
        };
    if text {
        "text/plain".into()
    } else {
        "application/octet-stream".into()
    }
}

/// What a type is called, in words ("JPEG image", "Rust source code"): the untranslated
/// `<comment>` of its entry in the shared MIME database (`mime/<type>.xml`), as GIO's
/// `g_content_type_get_description` reads it. One small file read: off the UI thread.
pub fn describe(mime: &str) -> Option<String> {
    let mime = db().aliases.get(mime).map_or(mime, String::as_str);
    // A type is two plain names: nothing that could leave the folder.
    if mime.contains("..") || mime.split('/').count() != 2 {
        return None;
    }
    crate::xdg::data_all().into_iter().find_map(|dir| {
        let xml = std::fs::read_to_string(dir.join("mime").join(format!("{mime}.xml"))).ok()?;
        comment(&xml)
    })
}

/// The first `<comment>` without a language in a MIME type's XML entry, its entities read.
fn comment(xml: &str) -> Option<String> {
    let body = xml.split("<comment>").nth(1)?.split("</comment>").next()?;
    let words = body
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&");
    let words = words.trim();
    (!words.is_empty()).then(|| words.to_string())
}

/// `mime`, then its parents, breadth first (an app for `text/plain` opens `text/rust`).
fn with_parents(mime: &str) -> Vec<String> {
    let db = db();
    let first = db.aliases.get(mime).cloned().unwrap_or_else(|| mime.into());
    let mut out = vec![first];
    let mut i = 0;
    while i < out.len() {
        for p in db.parents.get(&out[i]).into_iter().flatten() {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        i += 1;
    }
    // Every text file is plain text, every file is bytes (the spec's implicit parents).
    for implicit in ["text/plain", "application/octet-stream"] {
        let applies = implicit == "application/octet-stream" || out[0].starts_with("text/");
        if applies && !out.iter().any(|m| m == implicit) {
            out.push(implicit.into());
        }
    }
    out
}

/// Whether a file of type `file_type` is a `wanted` (a file-type filter's MIME type): itself,
/// one of its parents (`text/rust` is a `text/plain`), a family (`image/*`), or anything
/// (`*/*`), as GTK's chooser matches a filter's types (g_content_type_is_a).
pub fn is_a(file_type: &str, wanted: &str) -> bool {
    if wanted == "*/*" {
        return true;
    }
    let types = with_parents(file_type);
    match wanted.strip_suffix("/*") {
        Some(family) => types.iter().any(|t| t.split('/').next() == Some(family)),
        None => {
            let wanted = db().aliases.get(wanted).map_or(wanted, String::as_str);
            types.iter().any(|t| t == wanted)
        }
    }
}

/// "%20" and the like back to their characters (file:// URLs). Reads the two hex digits as
/// bytes: cutting the text at byte positions panicked when a "%" was followed by a letter and
/// then an accented one ("%aé": the cut fell inside the "é").
pub fn percent_decode(s: &str) -> String {
    fn hex(b: u8) -> Option<u8> {
        char::from(b)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
    }
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && let (Some(&h), Some(&l)) = (b.get(i + 1), b.get(i + 2))
            && let (Some(h), Some(l)) = (hex(h), hex(l))
        {
            out.push(h * 16 + l);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A link's scheme (`https`, `mailto`…), if `target` is a link and not a path.
fn scheme(target: &str) -> Option<&str> {
    let (s, _) = target.split_once(':')?;
    let mut c = s.chars();
    (c.next()?.is_ascii_alphabetic()
        && c.all(|c| c.is_ascii_alphanumeric() || "+.-".contains(c))
        && s.len() > 1)
        .then_some(s)
}

/// The command line that opens `target` (a path, `~/…`, `file://…` or a link) with its default
/// app, or why there is none.
pub fn command(target: &str) -> Result<String, String> {
    let target = target.trim();
    let path: Option<PathBuf> = if let Some(p) = target.strip_prefix("file://") {
        Some(PathBuf::from(percent_decode(p)))
    } else if let Some(rest) = target.strip_prefix('~') {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        Some(home.join(rest.trim_start_matches('/')))
    } else if target.starts_with('/') || scheme(target).is_none() {
        Some(PathBuf::from(target))
    } else {
        None
    };
    let (types, arg) = match &path {
        Some(p) => (with_parents(&type_of(p)), p.to_string_lossy().into_owned()),
        None => {
            let s = scheme(target).unwrap_or_default().to_lowercase();
            (vec![format!("x-scheme-handler/{s}")], target.to_string())
        }
    };
    // As GIO (what GTK file managers use) picks: a default someone chose for the type or any
    // parent type first (Markdown opens in the text editor), only then an app that merely
    // lists the type (one claiming dozens of types once caught every .md file).
    types
        .iter()
        .find_map(|m| crate::xdg::chosen_app(m))
        .or_else(|| types.iter().find_map(|m| crate::xdg::listing_app(m)))
        .and_then(|id| crate::defaults::command_of(&id, &arg))
        .ok_or_else(|| format!("No app opens {}", types[0]))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The indexed lookup names the same type as trying every pattern in order (the spec's
    /// rule: highest weight, longest pattern, first), for names of every kind.
    #[test]
    fn indexed_lookup_matches_trying_every_pattern() {
        if db().globs.is_empty() {
            return; // no shared MIME database here
        }
        let every = |name: &str| {
            let lower: Vec<char> = name.to_lowercase().chars().collect();
            let exact: Vec<char> = name.chars().collect();
            let mut best: Option<(u32, usize, std::cmp::Reverse<usize>)> = None;
            for (i, g) in db().globs.iter().enumerate() {
                if glob_match(&g.chars, if g.case_sensitive { &exact } else { &lower }) {
                    let key = (g.weight, g.chars.len(), std::cmp::Reverse(i));
                    if best.is_none_or(|b| key > b) {
                        best = Some(key);
                    }
                }
            }
            best.map(|(_, _, std::cmp::Reverse(i))| db().globs[i].mime.clone())
        };
        for name in [
            "a.png",
            "Shot.PNG",
            "a.tar.gz",
            "b.TAR.XZ",
            "Makefile",
            "README",
            "README.md",
            "core",
            "x.1",
            "main.rs",
            "doc.docx",
            "a.C",
            "a.c",
            "page.mhtml",
            "noext",
            ".bashrc",
            "été.txt",
            "archive.7z",
            "x.desktop",
            "CMakeLists.txt",
            "a.b.c.d",
        ] {
            assert_eq!(type_by_name(name), every(name), "{name}");
        }
    }

    #[test]
    fn a_types_name_is_its_untranslated_comment() {
        let xml = "<mime-type type=\"text/x-c\">\n  <!--made-->\n  <comment>C &amp; C++ \
                   source</comment>\n  <comment xml:lang=\"de\">C-Quelltext</comment>";
        assert_eq!(comment(xml).as_deref(), Some("C & C++ source"));
        assert_eq!(comment("<mime-type/>"), None);
        assert_eq!(describe("../../etc/passwd"), None);
    }

    fn m(p: &str, n: &str) -> bool {
        glob_match(
            &p.chars().collect::<Vec<_>>(),
            &n.chars().collect::<Vec<_>>(),
        )
    }

    #[test]
    fn globs() {
        assert!(m("*.rs", "main.rs"));
        assert!(!m("*.rs", "main.rsx"));
        assert!(m("Makefile", "Makefile"));
        assert!(m("*.[ch]", "x.h"));
        assert!(!m("*.[!ch]", "x.c"));
        assert!(m("README*", "README.md"));
    }

    #[test]
    fn types_match_as_gtk_matches_filters() {
        // Needs the shared MIME database (shared-mime-info); skipped where it is absent.
        if type_by_name("a.png").is_none() {
            return;
        }
        let png = type_by_name("a.png").unwrap();
        assert!(is_a(&png, "image/png"));
        assert!(is_a(&png, "image/*"));
        assert!(is_a(&png, "*/*"));
        assert!(!is_a(&png, "video/*"));
        let docx = type_by_name("a.docx").unwrap();
        assert!(is_a(
            &docx,
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        ));
        // A parent: a Rust file is plain text.
        if let Some(rs) = type_by_name("main.rs") {
            assert!(is_a(&rs, "text/plain"));
        }
    }

    #[test]
    fn links_and_paths() {
        assert_eq!(scheme("https://x.org"), Some("https"));
        assert_eq!(scheme("mailto:a@b"), Some("mailto"));
        assert_eq!(scheme("/home/x:y"), None);
        assert_eq!(scheme("C:"), None);
        assert_eq!(percent_decode("/a%20b/%C3%A9"), "/a b/é");
        // A "%" not followed by two hex digits stays; an accented letter right after it
        // (where a byte cut would fall inside it) does not panic.
        assert_eq!(percent_decode("%aé"), "%aé");
        assert_eq!(percent_decode("50%"), "50%");
        assert_eq!(percent_decode("%é"), "%é");
    }
}

#[cfg(test)]
mod live {
    /// This machine's files: the app chosen here and by xdg-mime (run by hand: `--ignored`).
    #[test]
    #[ignore]
    fn same_apps_as_xdg_open() {
        let home = std::env::var("HOME").unwrap();
        let mut files: Vec<String> = Vec::new();
        for dir in [
            "Documents",
            "Downloads",
            "Pictures",
            "Videos",
            "Projects/kestrel",
            "Projects/kestrel/src",
        ] {
            if let Ok(rd) = std::fs::read_dir(format!("{home}/{dir}")) {
                files.extend(
                    rd.flatten()
                        .take(25)
                        .map(|e| e.path().to_string_lossy().into_owned()),
                );
            }
        }
        let (mut same, mut differ) = (0, 0);
        for f in &files {
            let ours = super::type_of(std::path::Path::new(f));
            let theirs = std::process::Command::new("xdg-mime")
                .args(["query", "filetype", f])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .unwrap_or_default();
            let app = |m: &str| {
                let types = super::with_parents(m);
                types
                    .iter()
                    .find_map(|t| crate::xdg::chosen_app(t))
                    .or_else(|| types.iter().find_map(|t| crate::xdg::listing_app(t)))
            };
            let theirs_app = std::process::Command::new("xdg-mime")
                .args(["query", "default", &theirs])
                .output()
                .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
                .ok()
                .filter(|s| !s.is_empty());
            let (a, b) = (app(&ours), theirs_app);
            if a == b || b.is_none() {
                same += 1;
            } else {
                differ += 1;
                println!("{f}: ours {ours} -> {a:?}; xdg {theirs} -> {b:?}");
            }
        }
        println!("{same} same app, {differ} differ, of {}", files.len());
    }
}
