//! Developer sources the launcher offers, as Raycast's and DMS's do: the SSH hosts named in
//! ~/.ssh/config (and the files it includes), and Zed's recent projects from Zed's own
//! workspace database (`zed/db/0-<channel>/db.sqlite`, read with `crate::sqlite`).
//!
//! Each is read again only after inotify said its files changed (`sources`): the watch only
//! marks a source stale, so a change costs nothing until the launcher next asks. A source
//! whose folder could not be watched is read on every ask. Blocking reads: never on the UI
//! thread.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

/// A host from the SSH config: its name as `ssh` takes it, and where it goes ("me@build:2222";
/// empty when the config does not say).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SshHost {
    pub name: String,
    pub detail: String,
}

/// A project opened lately in Zed: its folders (or files), as Zed opens them again.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ZedProject {
    pub paths: Vec<PathBuf>,
}

impl ZedProject {
    /// Its name: the first folder's.
    pub fn name(&self) -> String {
        self.paths
            .first()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources {
    pub ssh: Vec<SshHost>,
    pub zed: Vec<ZedProject>,
    /// Zed's program on PATH (`zeditor` on Arch, `zed` elsewhere); None: Zed is not installed.
    pub zed_bin: Option<String>,
}

// --- SSH ---------------------------------------------------------------------------------

/// Nested Includes followed at most this deep (OpenSSH's own limit).
const INCLUDE_DEPTH: usize = 16;

/// The hosts in the SSH config at `path` in the order they appear, each once: every `Host`
/// pattern that names one host (no `*`, `?` or `!`), with the HostName, User and Port ssh
/// would use for it (the first value from the blocks whose patterns match it, wildcard ones
/// too). `Include` is followed (relative paths from ~/.ssh, `~/`, `*` and `?` in the file
/// name); `Match` blocks name no host and lend none their settings. Also the files read and
/// the folders included from, to watch. Blocking.
pub fn ssh_hosts(path: &Path) -> (Vec<SshHost>, Vec<PathBuf>) {
    let ssh_dir = path.parent().map(Path::to_path_buf).unwrap_or_default();
    let home = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default();
    let mut p = Parse {
        ssh_dir,
        home,
        hosts: Vec::new(),
        blocks: Vec::new(),
        read: Vec::new(),
    };
    p.file(path, 0);
    let hosts = p
        .hosts
        .iter()
        .map(|h| {
            let mut d = Detail::default();
            for b in p.blocks.iter().filter(|b| b.matches(h)) {
                for (slot, v) in [
                    (&mut d.hostname, &b.detail.hostname),
                    (&mut d.user, &b.detail.user),
                    (&mut d.port, &b.detail.port),
                ] {
                    if slot.is_none() {
                        slot.clone_from(v);
                    }
                }
            }
            let name = d.hostname.map(|n| n.replace("%h", h));
            let mut detail = match (&d.user, &name) {
                (Some(u), Some(n)) => format!("{u}@{n}"),
                (Some(u), None) => format!("{u}@{h}"),
                (None, Some(n)) if n != h => n.clone(),
                _ => String::new(),
            };
            if let Some(port) = d.port.filter(|p| p != "22") {
                if detail.is_empty() {
                    detail = h.clone();
                }
                detail = format!("{detail}:{port}");
            }
            SshHost {
                name: h.clone(),
                detail,
            }
        })
        .collect();
    (hosts, p.read)
}

#[derive(Clone, Default)]
struct Detail {
    hostname: Option<String>,
    user: Option<String>,
    port: Option<String>,
}

/// A `Host` block: its patterns and the first values it gives.
struct Block {
    patterns: Vec<String>,
    detail: Detail,
}

impl Block {
    /// Whether the block is for `host`: a pattern matches it and no `!` pattern does.
    fn matches(&self, host: &str) -> bool {
        let mut any = false;
        for p in &self.patterns {
            match p.strip_prefix('!') {
                Some(n) if glob(n, host, false) => return false,
                Some(_) => {}
                None => any |= glob(p, host, false),
            }
        }
        any
    }
}

struct Parse {
    ssh_dir: PathBuf,
    home: PathBuf,
    hosts: Vec<String>,
    blocks: Vec<Block>,
    /// The files read and the folders their Includes looked in.
    read: Vec<PathBuf>,
}

/// A line's keyword (lower case) and its arguments ("Key value", "Key=value", quoted words).
fn split_line(line: &str) -> Option<(String, Vec<String>)> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') {
        return None;
    }
    let end = line.find(|c: char| c.is_whitespace() || c == '=')?;
    let key = line[..end].to_ascii_lowercase();
    let rest = line[end..].trim_start();
    let rest = rest.strip_prefix('=').unwrap_or(rest).trim_start();
    let mut args = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    for c in rest.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !cur.is_empty() {
                    args.push(std::mem::take(&mut cur));
                }
            }
            c => cur.push(c),
        }
    }
    if !cur.is_empty() {
        args.push(cur);
    }
    Some((key, args))
}

impl Parse {
    fn file(&mut self, path: &Path, depth: usize) {
        self.read.push(path.to_path_buf());
        let Ok(text) = std::fs::read_to_string(path) else {
            return;
        };
        // The block the lines below belong to (none in a Match block, or before any Host).
        let mut current: Option<usize> = None;
        for line in text.lines() {
            let Some((key, args)) = split_line(line) else {
                continue;
            };
            match key.as_str() {
                "host" => {
                    for h in &args {
                        if !h.contains(['*', '?']) && !h.starts_with('!') && !self.hosts.contains(h)
                        {
                            self.hosts.push(h.clone());
                        }
                    }
                    self.blocks.push(Block {
                        patterns: args,
                        detail: Detail::default(),
                    });
                    current = Some(self.blocks.len() - 1);
                }
                "match" => current = None,
                "include" if depth < INCLUDE_DEPTH => {
                    for a in args {
                        for f in self.expand(&a) {
                            self.file(&f, depth + 1);
                        }
                    }
                    // The lines after it are the including block's again, as ssh restores it.
                }
                "hostname" | "user" | "port" => {
                    let (Some(i), Some(v)) = (current, args.into_iter().next()) else {
                        continue;
                    };
                    let d = &mut self.blocks[i].detail;
                    // The first value given wins, as ssh takes it.
                    let slot = match key.as_str() {
                        "hostname" => &mut d.hostname,
                        "user" => &mut d.user,
                        _ => &mut d.port,
                    };
                    slot.get_or_insert(v);
                }
                _ => {}
            }
        }
    }

    /// The files an Include argument names, in name order: `~/` from home, a relative path
    /// from ~/.ssh, `*` and `?` in the file name.
    fn expand(&mut self, arg: &str) -> Vec<PathBuf> {
        let p = match arg.strip_prefix("~/") {
            Some(rest) => self.home.join(rest),
            None if arg.starts_with('/') => PathBuf::from(arg),
            None => self.ssh_dir.join(arg),
        };
        let name = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if !name.contains(['*', '?']) {
            return vec![p];
        }
        let Some(dir) = p.parent() else {
            return Vec::new();
        };
        self.read.push(dir.to_path_buf());
        let mut v: Vec<PathBuf> = std::fs::read_dir(dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.file_type().is_ok_and(|t| !t.is_dir()))
            .filter(|e| glob(&name, &e.file_name().to_string_lossy(), true))
            .map(|e| e.path())
            .collect();
        v.sort();
        v
    }
}

/// Whether `text` matches the shell pattern `pat` (`*` any run, `?` any one character, case
/// as typed). As a file name (`file`), a hidden one needs a pattern that starts with a dot,
/// as glob(3) has it.
fn glob(pat: &str, text: &str, file: bool) -> bool {
    if file && text.starts_with('.') && !pat.starts_with('.') {
        return false;
    }
    let (p, t): (Vec<char>, Vec<char>) = (pat.chars().collect(), text.chars().collect());
    let (mut i, mut j) = (0, 0);
    let mut star: Option<(usize, usize)> = None;
    while j < t.len() {
        if i < p.len() && (p[i] == '?' || p[i] == t[j]) {
            i += 1;
            j += 1;
        } else if i < p.len() && p[i] == '*' {
            star = Some((i, j));
            i += 1;
        } else if let Some((si, sj)) = star {
            i = si + 1;
            j = sj + 1;
            star = Some((si, sj + 1));
        } else {
            return false;
        }
    }
    p[i..].iter().all(|c| *c == '*')
}

fn ssh_config() -> PathBuf {
    std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_default()
        .join(".ssh/config")
}

// --- Zed -----------------------------------------------------------------------------------

/// Zed's channels' database folders that exist (`zed/db/0-stable`, `0-preview`…).
fn zed_db_dirs() -> Vec<PathBuf> {
    let root = crate::xdg::data_home().join("zed/db");
    std::fs::read_dir(root)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("0-") && n != "0-global")
                && p.join("db.sqlite").exists()
        })
        .collect()
}

/// When a channel's database last changed (its log included).
fn changed(dir: &Path) -> Option<std::time::SystemTime> {
    ["db.sqlite", "db.sqlite-wal"]
        .iter()
        .filter_map(|f| dir.join(f).metadata().ok()?.modified().ok())
        .max()
}

/// The projects opened lately in the Zed used last (the channel whose database changed last),
/// newest first: its `workspaces` rows with local paths, those still on disk. Blocking.
pub fn zed_projects(dirs: &[PathBuf]) -> Vec<ZedProject> {
    const MAX: usize = 24;
    let Some(dir) = dirs.iter().max_by_key(|d| changed(d)) else {
        return Vec::new();
    };
    let Some(db) = crate::sqlite::Db::open(&dir.join("db.sqlite")) else {
        return Vec::new();
    };
    let Some((cols, root)) = db.table("workspaces") else {
        return Vec::new();
    };
    let col = |n: &str| cols.iter().position(|c| c == n);
    let (Some(paths), Some(stamp)) = (col("paths"), col("timestamp")) else {
        return Vec::new();
    };
    let remote = col("remote_connection_id");
    let mut found: Vec<(String, Vec<PathBuf>)> = Vec::new();
    db.rows(root, |_, v| {
        use crate::sqlite::Value;
        if remote
            .and_then(|r| v.get(r))
            .is_some_and(|r| *r != Value::Null)
        {
            return;
        }
        let Some(p) = v.get(paths).and_then(Value::text) else {
            return;
        };
        let p: Vec<PathBuf> = p
            .lines()
            .filter(|l| !l.trim().is_empty())
            .map(PathBuf::from)
            .collect();
        if p.is_empty() {
            return;
        }
        let when = v
            .get(stamp)
            .and_then(Value::text)
            .unwrap_or_default()
            .to_string();
        found.push((when, p));
    });
    found.sort_by(|a, b| b.0.cmp(&a.0));
    let mut seen = HashSet::new();
    found
        .into_iter()
        .filter(|(_, p)| seen.insert(p.clone()) && p.iter().all(|p| p.exists()))
        .take(MAX)
        .map(|(_, paths)| ZedProject { paths })
        .collect()
}

/// Zed's program on PATH.
fn zed_bin() -> Option<String> {
    let path = std::env::var_os("PATH")?;
    ["zeditor", "zed"]
        .into_iter()
        .find(|b| std::env::split_paths(&path).any(|d| d.join(b).is_file()))
        .map(str::to_string)
}

// --- Kept, and read again when changed --------------------------------------------------------

/// Which source a watched folder belongs to.
#[derive(Clone, Copy)]
enum Kind {
    Ssh,
    Zed,
}

static SSH_STALE: AtomicBool = AtomicBool::new(true);
static ZED_STALE: AtomicBool = AtomicBool::new(true);

fn stale(k: Kind) -> &'static AtomicBool {
    match k {
        Kind::Ssh => &SSH_STALE,
        Kind::Zed => &ZED_STALE,
    }
}

#[derive(Default)]
struct Kept {
    sources: Arc<Sources>,
    /// The inotify watches (none: inotify is not there, so every ask reads again).
    watches: Option<inotify::Watches>,
}

static KEPT: Mutex<Option<Kept>> = Mutex::new(None);
/// Each watched folder's source, for the watch task.
static WATCHED: Mutex<Option<HashMap<inotify::WatchDescriptor, Kind>>> = Mutex::new(None);

/// The sources, each read again only when inotify saw its files change since the last read
/// (the first ask reads both and starts the watch). Off the UI thread.
pub async fn sources() -> Arc<Sources> {
    let watches = start_watching();
    tokio::task::spawn_blocking(move || refresh(watches))
        .await
        .unwrap_or_default()
}

/// The watch, started on the first ask: a task that sleeps until a watched folder changes and
/// marks its source stale. Its watches (None when inotify is not there).
fn start_watching() -> Option<inotify::Watches> {
    let mut kept = KEPT.lock().ok()?;
    if let Some(k) = kept.as_ref() {
        return k.watches.clone();
    }
    let ino = inotify::Inotify::init().ok();
    let watches = ino.as_ref().map(|i| i.watches());
    *kept = Some(Kept {
        sources: Arc::default(),
        watches: watches.clone(),
    });
    if let Some(stream) = ino.and_then(|i| i.into_event_stream([0u8; 1024]).ok()) {
        tokio::spawn(async move {
            use futures::StreamExt;
            let mut stream = stream;
            while let Some(Ok(e)) = stream.next().await {
                let kind = WATCHED
                    .lock()
                    .ok()
                    .and_then(|w| w.as_ref()?.get(&e.wd).copied());
                if let Some(k) = kind {
                    stale(k).store(true, Ordering::Relaxed);
                }
            }
        });
    }
    watches
}

/// Watches `dirs` for `kind`; false when one could not be watched.
fn watch(watches: &mut Option<inotify::Watches>, dirs: &[PathBuf], kind: Kind) -> bool {
    use inotify::WatchMask as M;
    let Some(w) = watches.as_mut() else {
        return false;
    };
    let mask = M::CREATE | M::DELETE | M::MODIFY | M::CLOSE_WRITE | M::MOVED_TO | M::MOVED_FROM;
    let mut all = true;
    for d in dirs {
        match w.add(d, mask) {
            Ok(wd) => {
                if let Ok(mut m) = WATCHED.lock() {
                    m.get_or_insert_with(HashMap::new).insert(wd, kind);
                }
            }
            Err(_) => all = false,
        }
    }
    all
}

fn refresh(mut watches: Option<inotify::Watches>) -> Arc<Sources> {
    // Taken before reading: a change while reading marks it stale again.
    let ssh = SSH_STALE.swap(false, Ordering::Relaxed);
    let zed = ZED_STALE.swap(false, Ordering::Relaxed);
    let Ok(mut kept) = KEPT.lock() else {
        return Arc::default();
    };
    let kept = kept.get_or_insert_with(Kept::default);
    if !ssh && !zed {
        return kept.sources.clone();
    }
    let mut s = (*kept.sources).clone();
    if ssh {
        let (hosts, read) = ssh_hosts(&ssh_config());
        s.ssh = hosts;
        // The folders of the files read (an editor replaces a file by renaming over it).
        let mut dirs: Vec<PathBuf> = read
            .iter()
            .map(|f| {
                if f.is_dir() {
                    f.clone()
                } else {
                    f.parent().map(Path::to_path_buf).unwrap_or_default()
                }
            })
            .collect();
        dirs.sort();
        dirs.dedup();
        if !watch(&mut watches, &dirs, Kind::Ssh) {
            SSH_STALE.store(true, Ordering::Relaxed);
        }
    }
    if zed {
        let dirs = zed_db_dirs();
        s.zed = zed_projects(&dirs);
        s.zed_bin = zed_bin();
        // No database yet: looked for again next time.
        if dirs.is_empty() || !watch(&mut watches, &dirs, Kind::Zed) {
            ZED_STALE.store(true, Ordering::Relaxed);
        }
    }
    kept.sources = Arc::new(s);
    kept.sources.clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dir(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("kestrel-ssh-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("config.d")).unwrap();
        d
    }

    #[test]
    fn hosts_are_read_with_includes_and_match_blocks_skipped() {
        let d = dir("main");
        std::fs::write(
            d.join("config"),
            "# made-up hosts\n\
             Host alpha alpha-alias *.example !beta\n  HostName 10.0.0.5\n  User dev\n  Port 2222\n\
             Include config.d/*\n\
             Match host alpha exec \"true\"\n  HostName nowhere.test\n  User wrong\n\
             Host=gamma\n  hostname=gamma.test\n\
             Host \"quoted host\" alpha\n  User second\n\
             Host ?ild*\n\
             Host * !gamma\n  ServerAliveInterval 30\n  User everyone\n",
        )
        .unwrap();
        std::fs::write(
            d.join("config.d/10-work"),
            "Host build\n  HostName build.test\n  User ci\n  Port 22\nInclude ~/no/such/file\n",
        )
        .unwrap();
        std::fs::write(d.join("config.d/20-lab"), "Host lab\n").unwrap();
        // Hidden and nested files are not what `*` names.
        std::fs::write(d.join("config.d/.hidden"), "Host hidden\n").unwrap();
        let (hosts, read) = ssh_hosts(&d.join("config"));
        let got: Vec<(&str, &str)> = hosts
            .iter()
            .map(|h| (h.name.as_str(), h.detail.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                ("alpha", "dev@10.0.0.5:2222"),
                ("alpha-alias", "dev@10.0.0.5:2222"),
                ("build", "ci@build.test"),
                ("lab", "everyone@lab"),
                ("gamma", "gamma.test"),
                ("quoted host", "second@quoted host"),
            ]
        );
        assert!(read.contains(&d.join("config.d")));
        assert!(read.contains(&d.join("config.d/20-lab")));
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn an_include_loop_ends() {
        let d = dir("loop");
        std::fs::write(d.join("config"), "Host one\nInclude config\n").unwrap();
        let (hosts, _) = ssh_hosts(&d.join("config"));
        assert_eq!(hosts.len(), 1);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn globs_match_file_names() {
        assert!(glob("*", "work", true));
        assert!(glob("*.conf", "a.conf", true));
        assert!(!glob("*.conf", "a.conf.bak", true));
        assert!(glob("h?st*", "host-1", true));
        assert!(!glob("*", ".hidden", true));
        assert!(glob(".*", ".hidden", true));
        assert!(glob("*", ".hidden", false));
    }
}
