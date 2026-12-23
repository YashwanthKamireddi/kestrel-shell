//! A git project at a glance, read from its own files, never by running git (ARCHITECTURE.md,
//! "talk, don't spawn"): the branch from `HEAD`, the remote from `config`, the latest commits
//! from `HEAD`'s reflog (each line holds the commit, when, and its subject). What would need
//! the objects or the index (changed files, how far ahead) is not read, so it is not shown.
//! Blocking (a few small reads): for a background thread.

use std::path::{Path, PathBuf};

/// What the Command surface's detail shows of a project.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    /// The branch checked out, or the commit's short hash when none is (detached).
    pub branch: Option<String>,
    /// The remote it pushes to: its name and where (a host, or a path), `origin` first.
    pub remote: Option<(String, String)>,
    /// The latest commits made here, newest first.
    pub commits: Vec<Commit>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Commit {
    /// Its short hash (7 characters, as git shows them).
    pub hash: String,
    pub subject: String,
    /// When, in seconds since 1970.
    pub at: i64,
}

/// The most commits a summary holds.
const COMMITS: usize = 3;
/// How much of the reflog's end is read: its newest lines (an old repository's runs to MBs).
const TAIL: u64 = 32 * 1024;

/// `dir`'s summary; empty where something can't be read (not a repository, no commits yet).
pub fn summary(dir: &Path) -> Summary {
    let (Some(git), Some(common)) = (git_dir(dir), common(dir)) else {
        return Summary::default();
    };
    // A worktree keeps its own HEAD and reflog; the config is the main repository's.
    let head = std::fs::read_to_string(git.join("HEAD")).unwrap_or_default();
    let config = std::fs::read_to_string(common.join("config")).unwrap_or_default();
    Summary {
        branch: branch(&head),
        remote: remote(&config),
        commits: commits(&tail(&git.join("logs/HEAD")), COMMITS),
    }
}

/// The repository's own folder: `.git`, or where a `.git` file points (a worktree, a
/// submodule).
fn git_dir(dir: &Path) -> Option<PathBuf> {
    let dot = dir.join(".git");
    let meta = std::fs::metadata(&dot).ok()?;
    if meta.is_dir() {
        return Some(dot);
    }
    let text = std::fs::read_to_string(&dot).ok()?;
    let to = text.trim().strip_prefix("gitdir:")?.trim();
    Some(dir.join(to))
}

/// The last `TAIL` bytes of `p`, from its first whole line.
fn tail(p: &Path) -> String {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(p) else {
        return String::new();
    };
    let len = f.metadata().map_or(0, |m| m.len());
    let from = len.saturating_sub(TAIL);
    if f.seek(SeekFrom::Start(from)).is_err() {
        return String::new();
    }
    let mut bytes = Vec::new();
    let _ = f.read_to_end(&mut bytes);
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if from == 0 {
        return text;
    }
    text.split_once('\n')
        .map_or(String::new(), |(_, rest)| rest.to_string())
}

/// The branch `HEAD` names ("ref: refs/heads/main"), or its commit's short hash.
fn branch(head: &str) -> Option<String> {
    let head = head.trim();
    if let Some(r) = head.strip_prefix("ref:") {
        let r = r.trim();
        return Some(r.strip_prefix("refs/heads/").unwrap_or(r).to_string());
    }
    (head.len() >= 7 && head.chars().all(|c| c.is_ascii_hexdigit())).then(|| head[..7].to_string())
}

/// The remote in a git config: `origin` if there is one, else the first with a url; its
/// name and where it is (`host`).
fn remote(config: &str) -> Option<(String, String)> {
    remote_url(config).map(|(name, url)| (name, host(&url)))
}

/// The remote `remote` picks, with its url as written.
fn remote_url(config: &str) -> Option<(String, String)> {
    let mut found: Vec<(String, String)> = Vec::new();
    let mut section: Option<String> = None;
    for line in config.lines().map(str::trim) {
        if line.starts_with('[') {
            section = line
                .strip_prefix("[remote \"")
                .and_then(|r| r.strip_suffix("\"]"))
                .map(str::to_string);
            continue;
        }
        if let (Some(name), Some((k, v))) = (&section, line.split_once('='))
            && k.trim() == "url"
        {
            found.push((name.clone(), v.trim().to_string()));
        }
    }
    let i = found.iter().position(|(n, _)| n == "origin").unwrap_or(0);
    (!found.is_empty()).then(|| found.swap_remove(i))
}

/// The config of the repository at `dir` (a worktree's is its main repository's), and that
/// repository's own folder.
fn common(dir: &Path) -> Option<PathBuf> {
    let git = git_dir(dir)?;
    Some(
        std::fs::read_to_string(git.join("commondir"))
            .ok()
            .map(|c| git.join(c.trim()))
            .unwrap_or(git),
    )
}

/// The repository `dir` is in: `dir` or the nearest folder above it with a `.git`.
/// Blocking (a stat per level).
pub fn root(dir: &Path) -> Option<PathBuf> {
    dir.ancestors()
        .find(|d| d.join(".git").exists())
        .map(Path::to_path_buf)
}

/// The full name of the one object whose hash starts with `prefix` (hex, 7 to 40 characters)
/// in the repository at `dir`: a loose object's file, or a pack's index (version 2: its
/// fan-out table, then the sorted names: git's pack-format.txt), read as git reads them,
/// never by running git. None when there is none, or more than one. Blocking (a folder
/// listing and the packs' indexes).
pub fn object(dir: &Path, prefix: &str) -> Option<String> {
    let prefix = prefix.to_ascii_lowercase();
    if !(7..=40).contains(&prefix.len()) || !prefix.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let objects = common(dir)?.join("objects");
    let mut found: Vec<String> = Vec::new();
    let mut add = |name: String| {
        if !found.contains(&name) {
            found.push(name);
        }
    };
    // Loose: objects/ab/cdef…
    if let Ok(rd) = std::fs::read_dir(objects.join(&prefix[..2])) {
        for e in rd.flatten() {
            let name = format!("{}{}", &prefix[..2], e.file_name().to_string_lossy());
            if name.len() == 40 && name.starts_with(&prefix) {
                add(name);
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(objects.join("pack")) {
        for e in rd.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x == "idx")
                && let Ok(idx) = std::fs::read(&p)
            {
                in_index(&idx, &prefix).into_iter().for_each(&mut add);
            }
        }
    }
    (found.len() == 1).then(|| found.remove(0))
}

/// The names in a version-2 pack index starting with `prefix` (at most two: one is the
/// answer, two say it is ambiguous): the fan-out table gives the run of names whose first
/// byte is the prefix's.
fn in_index(idx: &[u8], prefix: &str) -> Vec<String> {
    const HEAD: usize = 8;
    const FAN: usize = 256 * 4;
    if idx.len() < HEAD + FAN || idx[..4] != [0xff, b't', b'O', b'c'] || idx[4..8] != [0, 0, 0, 2] {
        return Vec::new();
    }
    let Some(first) = prefix.get(..2).and_then(|p| u8::from_str_radix(p, 16).ok()) else {
        return Vec::new();
    };
    let fan = |i: usize| -> usize {
        let at = HEAD + i * 4;
        u32::from_be_bytes([idx[at], idx[at + 1], idx[at + 2], idx[at + 3]]) as usize
    };
    let end = fan(usize::from(first));
    let start = if first == 0 {
        0
    } else {
        fan(usize::from(first) - 1)
    };
    let names = HEAD + FAN;
    let mut out = Vec::new();
    for i in start..end {
        let Some(raw) = idx.get(names + i * 20..names + i * 20 + 20) else {
            break;
        };
        let hex: String = raw.iter().map(|b| format!("{b:02x}")).collect();
        if hex.starts_with(prefix) {
            out.push(hex);
            if out.len() == 2 {
                break;
            }
        }
    }
    out
}

/// The web page of the repository at `dir`: its remote's (`origin` first) as https; none for
/// a remote that is a path. Blocking (its config read).
pub fn page(dir: &Path) -> Option<String> {
    let config = std::fs::read_to_string(common(dir)?.join("config")).ok()?;
    web(&remote_url(&config)?.1)
}

// --- What a push leaves behind (`ci`) ---------------------------------------------------------

/// The repository at `dir` on GitHub, "owner/name", from its remote (`origin` first); none
/// when that remote is elsewhere. Blocking (its config read).
pub fn github(dir: &Path) -> Option<String> {
    let page = page(dir)?;
    let slug = page.strip_prefix("https://github.com/")?;
    (slug.split('/').count() == 2).then(|| slug.to_string())
}

/// The folder of the remote-tracking refs of the remote `github` reads: `refs/remotes/<name>`
/// in the repository's own folder. A push moves the pushed branch's ref there (git renames its
/// `.lock` into place), a fetch the ones it brought. Blocking (its config read).
pub fn tracking_dir(dir: &Path) -> Option<PathBuf> {
    let common = common(dir)?;
    let config = std::fs::read_to_string(common.join("config")).ok()?;
    let (name, _) = remote_url(&config)?;
    Some(common.join("refs").join("remotes").join(name))
}

/// The repository's refs folder (watched until its tracking folder is made by a first push).
pub fn refs_dir(dir: &Path) -> Option<PathBuf> {
    Some(common(dir)?.join("refs"))
}

/// HEAD's reflog at `dir` (its own worktree's): a line for every commit, checkout or pull.
pub fn head_log(dir: &Path) -> Option<PathBuf> {
    Some(git_dir(dir)?.join("logs").join("HEAD"))
}

/// The commit in `file` when it is one of the tracked remote's branches (not its `HEAD`, not a
/// lock being written). Blocking.
pub fn tracked(dir: &Path, file: &Path) -> Option<String> {
    let rel = file.strip_prefix(tracking_dir(dir)?).ok()?;
    let name = rel.to_string_lossy();
    if name.is_empty() || name == "HEAD" || name.ends_with(".lock") {
        return None;
    }
    full_hash(&std::fs::read_to_string(file).ok()?)
}

/// The commit the remote has of the branch checked out at `dir`, as the last push or fetch
/// left its tracking ref (loose, or in `packed-refs`); none when detached or never pushed.
/// Blocking (a few small reads).
pub fn pushed_tip(dir: &Path) -> Option<String> {
    let head = std::fs::read_to_string(git_dir(dir)?.join("HEAD")).ok()?;
    let local = head.trim().strip_prefix("ref:")?.trim();
    let branch = local.strip_prefix("refs/heads/")?;
    let tracking = tracking_dir(dir)?;
    if let Some(sha) = std::fs::read_to_string(tracking.join(branch))
        .ok()
        .and_then(|t| full_hash(&t))
    {
        return Some(sha);
    }
    let common = common(dir)?;
    let name = tracking.file_name()?.to_string_lossy().into_owned();
    let want = format!("refs/remotes/{name}/{branch}");
    let packed = std::fs::read_to_string(common.join("packed-refs")).ok()?;
    packed.lines().find_map(|l| {
        let (sha, r) = l.split_once(' ')?;
        (r.trim() == want).then(|| full_hash(sha)).flatten()
    })
}

/// A full commit hash (40 hex characters), from a ref file's text.
fn full_hash(text: &str) -> Option<String> {
    let t = text.trim();
    (t.len() == 40 && t.bytes().all(|b| b.is_ascii_hexdigit())).then(|| t.to_ascii_lowercase())
}

/// A remote's url as its web page: `scp`-like (`git@host:owner/repo.git`), `ssh://` or
/// `https://`, the user, the port and `.git` taken off.
pub fn web(url: &str) -> Option<String> {
    let (host, path) = if let Some((_, rest)) = url.split_once("://") {
        let rest = rest.split_once('@').map_or(rest, |(_, r)| r);
        let (host, path) = rest.split_once('/')?;
        (host.split(':').next()?, path)
    } else {
        let rest = url.split_once('@').map_or(url, |(_, r)| r);
        let (host, path) = rest.split_once(':')?;
        if host.contains('/') {
            return None;
        }
        (host, path)
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    (!host.is_empty() && path.contains('/')).then(|| format!("https://{host}/{path}"))
}

/// Where a remote's url is: its host ("git@github.com:a/b.git", "https://github.com/a/b"),
/// else the url as it is (a path).
fn host(url: &str) -> String {
    let rest = url.split_once("://").map_or(url, |(_, r)| r);
    let rest = rest.split_once('@').map_or(rest, |(_, r)| r);
    if url.contains("://") || url.contains('@') {
        let end = rest.find([':', '/']).unwrap_or(rest.len());
        return rest[..end].to_string();
    }
    url.to_string()
}

/// The newest `max` commits in a reflog's lines (`<old> <new> <who> <when> <zone>\t<what>`),
/// newest first: only the lines that made a commit ("commit: …", "commit (amend): …"), the
/// rest (checkouts, resets, pulls) moved HEAD without one.
fn commits(log: &str, max: usize) -> Vec<Commit> {
    log.lines()
        .rev()
        .filter_map(|l| {
            let (meta, what) = l.split_once('\t')?;
            let subject = what.strip_prefix("commit")?.split_once(": ")?.1.trim();
            let mut words = meta.split_whitespace();
            let hash = words.nth(1)?;
            // The time is the second word from the end (before the zone).
            let at = meta.split_whitespace().rev().nth(1)?.parse().ok()?;
            Some(Commit {
                hash: hash.get(..7)?.to_string(),
                subject: subject.to_string(),
                at,
            })
        })
        .take(max)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_remote_is_its_web_page() {
        assert_eq!(
            web("git@github.com:u/gitops-infra.git").as_deref(),
            Some("https://github.com/u/gitops-infra")
        );
        assert_eq!(
            web("https://gitlab.example.test:8443/a/b.git").as_deref(),
            Some("https://gitlab.example.test/a/b")
        );
        assert_eq!(
            web("ssh://git@codeberg.org/a/b").as_deref(),
            Some("https://codeberg.org/a/b")
        );
        assert_eq!(web("/srv/git/x"), None);
    }

    #[test]
    fn an_object_is_found_by_its_start_in_a_pack_index() {
        let mut idx = vec![0xff, b't', b'O', b'c', 0, 0, 0, 2];
        let names: [[u8; 20]; 2] = [[0xa1; 20], [0xa2; 20]];
        for i in 0..256u32 {
            let n = names.iter().filter(|n| u32::from(n[0]) <= i).count() as u32;
            idx.extend(n.to_be_bytes());
        }
        for n in names {
            idx.extend(n);
        }
        assert_eq!(in_index(&idx, "a1a1a1a"), ["a1".repeat(20)]);
        assert!(in_index(&idx, "a3a3a3a").is_empty());
        assert!(in_index(&idx[..10], "a1a1a1a").is_empty());
    }

    /// Against this repository itself: HEAD's commit is found by its short hash.
    #[test]
    fn this_repositorys_head_is_found_by_its_start() {
        let here = Path::new(env!("CARGO_MANIFEST_DIR"));
        let Some(repo) = root(here) else { return };
        let Some(git) = git_dir(&repo) else { return };
        let head = std::fs::read_to_string(git.join("HEAD")).unwrap_or_default();
        let full = match head.trim().strip_prefix("ref: ") {
            Some(r) => std::fs::read_to_string(common(&repo).unwrap().join(r))
                .or_else(|_| std::fs::read_to_string(git.join(r)))
                .unwrap_or_default(),
            None => head.clone(),
        };
        let full = full.trim();
        // A ref only in packed-refs: nothing to check against here.
        if full.len() != 40 {
            return;
        }
        assert_eq!(object(&repo, &full[..9]).as_deref(), Some(full));
    }

    #[test]
    fn head_names_its_branch_or_commit() {
        assert_eq!(
            branch("ref: refs/heads/feat/desk-v2\n").as_deref(),
            Some("feat/desk-v2")
        );
        assert_eq!(
            branch("a1b2c3d4e5f60718293a4b5c6d7e8f9012345678").as_deref(),
            Some("a1b2c3d")
        );
        assert_eq!(branch(""), None);
    }

    #[test]
    fn the_remote_is_origin_and_its_host() {
        let config = "[core]\n\tbare = false\n[remote \"upstream\"]\n\turl = https://example.test/x.git\n\
                      [remote \"origin\"]\n\turl = git@github.com:u/gitops-infra.git\n\tfetch = +refs/heads/*\n";
        assert_eq!(remote(config), Some(("origin".into(), "github.com".into())));
        assert_eq!(
            remote("[remote \"lab\"]\n url = /srv/git/x\n"),
            Some(("lab".into(), "/srv/git/x".into()))
        );
        assert_eq!(remote("[core]\n"), None);
        assert_eq!(
            host("https://u@gitlab.example.test:8443/a/b"),
            "gitlab.example.test"
        );
    }

    #[test]
    fn the_reflog_gives_the_latest_commits_newest_first() {
        let z = "0000000000000000000000000000000000000000";
        let log = format!(
            "{z} 77c2b90aaaa Ann <a@x> 1700000000 +0530\tcommit (initial): Split staging and prod overlays\n\
             77c2b90aaaa 9f04e1abbbb Ann <a@x> 1700000100 +0530\tcommit: Bump cert-manager to 1.16\n\
             9f04e1abbbb 9f04e1abbbb Ann <a@x> 1700000150 +0530\tcheckout: moving from main to feat\n\
             9f04e1abbbb a1b2c3dcccc Ann <a@x> 1700000200 +0530\tcommit (amend): Fix ingress timeout on staging\n"
        );
        let c = commits(&log, 3);
        let subjects: Vec<&str> = c.iter().map(|c| c.subject.as_str()).collect();
        assert_eq!(
            subjects,
            [
                "Fix ingress timeout on staging",
                "Bump cert-manager to 1.16",
                "Split staging and prod overlays"
            ]
        );
        assert_eq!(c[0].hash, "a1b2c3d");
        assert_eq!(c[0].at, 1_700_000_200);
        assert_eq!(commits(&log, 1).len(), 1);
    }
}
