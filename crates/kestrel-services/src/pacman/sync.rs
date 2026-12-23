//! Bringing sync databases up to date, as `pacman -Sy` does (libalpm's alpm_db_update and
//! dload.c): under the database folder's lock (`db.lck`), each repo's `<repo>.db` is asked of
//! its servers in order, the first that answers wins; a file already there is sent as
//! If-Modified-Since its time, and a newer one takes the server's Last-Modified as its time
//! (curl's FILETIME), so the next ask is conditional again. Up to ParallelDownloads repos at
//! once, 128 MiB at most per database, a download that stalls for 10 s fails (curl's low-speed
//! limit). The file is written beside its place and renamed in, so a reader never sees half of
//! one.
//!
//! Signatures: where the SigLevel checks databases, `<repo>.db.sig` is downloaded with a new
//! database (a missing one is an error only when required), so the folder stays as pacman
//! leaves it for checkupdates, which shares it. The signature is not verified here: that needs
//! an OpenPGP implementation, which kestrel does not carry, and checkupdates' own refresh
//! verifies it. These databases only count updates: nothing is installed from them, and
//! `pacman -Syu` downloads and verifies its own.

use super::{Conf, Repo};
use futures::StreamExt;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use tokio::io::AsyncWriteExt;

/// How a SigLevel treats databases.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DbSig {
    pub check: bool,
    pub optional: bool,
}

/// A SigLevel line, for the database side (the only side used here: nothing is installed).
/// pacman's default when none is given: `Required DatabaseOptional`.
pub fn siglevel(line: Option<&str>) -> DbSig {
    let mut db = DbSig {
        check: true,
        optional: true,
    };
    for w in line
        .unwrap_or("Required DatabaseOptional")
        .split_whitespace()
    {
        if w.starts_with("Package") {
            continue;
        }
        match w.strip_prefix("Database").unwrap_or(w) {
            "Never" => {
                db = DbSig {
                    check: false,
                    optional: false,
                }
            }
            "Optional" => {
                db = DbSig {
                    check: true,
                    optional: true,
                }
            }
            "Required" => {
                db = DbSig {
                    check: true,
                    optional: false,
                }
            }
            _ => {}
        }
    }
    db
}

const DB_MAX: u64 = 128 * 1024 * 1024;
const SIG_MAX: u64 = 16 * 1024;
const STALL: Duration = Duration::from_secs(10);
const CONNECT: Duration = Duration::from_secs(15);

/// The database folder's lock, as libalpm takes it: created exclusively, its descriptor kept
/// open while the work runs (as alpm's `handle->lockfd`), removed after.
///
/// pacman only asks whether `db.lck` exists, so one left by a holder that died (kestrel
/// restarted mid-refresh, a killed `checkupdates`) would block every later refresh, kestrel's
/// and checkupdates' alike, until someone removed it by hand. Every live holder keeps the file
/// open, so a lock file no process has open is stale and is removed before taking it again.
/// The folder is this user's own (`checkup-db-<uid>`), so every process that could hold it can
/// be seen in /proc.
struct Lock {
    path: PathBuf,
    _file: std::fs::File,
}

impl Lock {
    fn take(dir: &Path) -> Result<Lock, String> {
        let path = dir.join("db.lck");
        let create = || {
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&path)
        };
        let file = match create() {
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists && remove_stale(&path) => {
                log::warn!(
                    "updates: {} was left by a process that died",
                    path.display()
                );
                create()
            }
            r => r,
        }
        .map_err(|e| format!("{} could not be taken: {e}", path.display()))?;
        Ok(Lock { path, _file: file })
    }
}

impl Drop for Lock {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Removes the lock file at `path` if no process has it open. True if it was removed (or is
/// already gone).
fn remove_stale(path: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(m) = std::fs::symlink_metadata(path) else {
        return true;
    };
    let id = (m.dev(), m.ino());
    if held(id) {
        return false;
    }
    // Only the file just looked at: one a new holder made meanwhile stays.
    match std::fs::symlink_metadata(path) {
        Ok(n) if (n.dev(), n.ino()) == id => std::fs::remove_file(path).is_ok() || !path.exists(),
        Ok(_) => false,
        Err(_) => true,
    }
}

/// Whether any process this user can see has the file `(dev, inode)` open (what `fuser`
/// reads).
fn held(id: (u64, u64)) -> bool {
    use std::os::unix::fs::MetadataExt;
    let Ok(procs) = std::fs::read_dir("/proc") else {
        // Nothing can be told: the lock is treated as held.
        return true;
    };
    procs
        .flatten()
        .filter(|p| {
            p.file_name()
                .to_str()
                .is_some_and(|n| n.bytes().all(|b| b.is_ascii_digit()))
        })
        .filter_map(|p| std::fs::read_dir(p.path().join("fd")).ok())
        .flat_map(|fds| fds.flatten())
        // stat follows the fd link to the open file itself.
        .any(|fd| std::fs::metadata(fd.path()).is_ok_and(|m| (m.dev(), m.ino()) == id))
}

enum Fetched {
    Unchanged,
    New,
}

/// An HTTP date (RFC 9110's IMF-fixdate).
fn http_date(t: SystemTime) -> String {
    chrono::DateTime::<chrono::Utc>::from(t)
        .format("%a, %d %b %Y %H:%M:%S GMT")
        .to_string()
}

fn parse_http_date(s: &str) -> Option<SystemTime> {
    chrono::DateTime::parse_from_rfc2822(s)
        .ok()
        .map(SystemTime::from)
}

/// Whole seconds since the epoch (HTTP dates have no finer grain).
fn secs(t: SystemTime) -> u64 {
    t.duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `url` into `dest`, unless `dest` (whose time is `since`) is already as new.
async fn fetch(
    url: &str,
    dest: &Path,
    since: Option<SystemTime>,
    max: u64,
) -> Result<Fetched, String> {
    use reqwest::header::{IF_MODIFIED_SINCE, LAST_MODIFIED};
    // The client's overall timeout would cut a large database on a slow link: the stall
    // limit below bounds the body instead.
    let mut req = crate::web::client()
        .get(url)
        .timeout(Duration::from_secs(3600));
    if let Some(t) = since {
        req = req.header(IF_MODIFIED_SINCE, http_date(t));
    }
    let mut resp = tokio::time::timeout(CONNECT, req.send())
        .await
        .map_err(|_| format!("{url}: no answer"))?
        .map_err(|e| format!("{url}: {e}"))?;
    if resp.status() == reqwest::StatusCode::NOT_MODIFIED {
        return Ok(Fetched::Unchanged);
    }
    if !resp.status().is_success() {
        return Err(format!("{url}: {}", resp.status()));
    }
    let modified = resp
        .headers()
        .get(LAST_MODIFIED)
        .and_then(|v| v.to_str().ok())
        .and_then(parse_http_date);
    // A server that ignores If-Modified-Since: curl still treats the condition as unmet.
    if let (Some(s), Some(m)) = (since, modified)
        && secs(m) <= secs(s)
    {
        return Ok(Fetched::Unchanged);
    }
    if resp.content_length().is_some_and(|n| n > max) {
        return Err(format!("{url}: larger than {max} bytes"));
    }
    let part = dest.with_extension(format!(
        "{}.part",
        dest.extension().and_then(|e| e.to_str()).unwrap_or("")
    ));
    // Removed if this download ends without being renamed in: failed, or dropped part way
    // (the refresh cancelled, kestrel stopping).
    let mut guard = Part(part.clone());
    let written = async {
        let mut f = tokio::fs::File::create(&part)
            .await
            .map_err(|e| format!("{}: {e}", part.display()))?;
        let mut n = 0u64;
        loop {
            let chunk = tokio::time::timeout(STALL, resp.chunk())
                .await
                .map_err(|_| format!("{url}: stalled"))?
                .map_err(|e| format!("{url}: {e}"))?;
            let Some(chunk) = chunk else { break };
            n += chunk.len() as u64;
            if n > max {
                return Err(format!("{url}: larger than {max} bytes"));
            }
            f.write_all(&chunk)
                .await
                .map_err(|e| format!("{}: {e}", part.display()))?;
        }
        f.flush()
            .await
            .map_err(|e| format!("{}: {e}", part.display()))?;
        let f = f.into_std().await;
        if let Some(m) = modified {
            let _ = f.set_modified(m);
        }
        drop(f);
        std::fs::rename(&part, dest).map_err(|e| format!("{}: {e}", dest.display()))
    }
    .await;
    if written.is_ok() {
        // Renamed in: nothing left to remove.
        guard.0 = PathBuf::new();
    }
    written.map(|()| Fetched::New)
}

/// A download's `.part` file, removed when dropped (an empty path: none).
struct Part(PathBuf);

impl Drop for Part {
    fn drop(&mut self) {
        if !self.0.as_os_str().is_empty() {
            let _ = std::fs::remove_file(&self.0);
        }
    }
}

/// A server line as libalpm keeps it (one trailing slash dropped).
fn base(server: &str) -> &str {
    server.strip_suffix('/').unwrap_or(server)
}

async fn refresh_repo(r: &Repo, dir: &Path, sig: DbSig) -> Result<(), String> {
    if r.servers.is_empty() {
        return Err(format!("{}: no servers configured", r.name));
    }
    let file = format!("{}.db", r.name);
    let db = dir.join(&file);
    let since = std::fs::metadata(&db).and_then(|m| m.modified()).ok();
    let mut errors = Vec::new();
    let mut served = None;
    for (i, s) in r.servers.iter().enumerate() {
        match fetch(&format!("{}/{file}", base(s)), &db, since, DB_MAX).await {
            Ok(Fetched::Unchanged) => return Ok(()),
            Ok(Fetched::New) => {
                served = Some(i);
                break;
            }
            Err(e) => errors.push(e),
        }
    }
    let Some(first) = served else {
        return Err(errors.join("; "));
    };
    if !sig.check {
        return Ok(());
    }
    // The signature of the database just written, from the server that gave it first.
    let sig_path = dir.join(format!("{file}.sig"));
    let order = std::iter::once(first).chain((0..r.servers.len()).filter(|&i| i != first));
    for i in order {
        let url = format!("{}/{file}.sig", base(&r.servers[i]));
        match fetch(&url, &sig_path, None, SIG_MAX).await {
            Ok(_) => return Ok(()),
            Err(e) => errors.push(e),
        }
    }
    // An older signature would not match the new database.
    let _ = std::fs::remove_file(&sig_path);
    if sig.optional {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// Every repo's database in `root`'s `sync` folder brought up to date. Err (each failure
/// said) if any could not be, as alpm_db_update fails then.
pub async fn refresh(c: &Conf, root: &Path) -> Result<(), String> {
    let dir = &root.join("sync");
    std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let _lock = Lock::take(root)?;
    let default = siglevel(c.siglevel.as_deref());
    // The futures made first: a mapping closure inside the stream leaves its future's
    // lifetimes higher-ranked, and the caller's task then cannot be proven Send.
    let jobs: Vec<_> = c
        .repos
        .iter()
        .map(|r| {
            let sig = r.siglevel.as_deref().map_or(default, |l| siglevel(Some(l)));
            refresh_repo(r, dir, sig)
        })
        .collect();
    let results: Vec<Result<(), String>> = futures::stream::iter(jobs)
        .buffer_unordered(c.parallel.max(1) as usize)
        .collect()
        .await;
    let errors: Vec<String> = results.into_iter().filter_map(Result::err).collect();
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn signature_levels() {
        let db = |check, optional| DbSig { check, optional };
        assert_eq!(siglevel(None), db(true, true));
        assert_eq!(
            siglevel(Some("Required DatabaseRequired TrustedOnly")),
            db(true, false)
        );
        assert_eq!(siglevel(Some("Required")), db(true, false));
        assert_eq!(siglevel(Some("PackageNever")), db(true, true));
        assert_eq!(siglevel(Some("Never")), db(false, false));
    }

    #[test]
    fn a_lock_nobody_holds_is_stale() {
        let dir = std::env::temp_dir().join(format!("kestrel-lock-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        // Held by a live holder: a second take fails and leaves it.
        let first = Lock::take(&dir).unwrap();
        assert!(Lock::take(&dir).is_err());
        assert!(dir.join("db.lck").exists());
        drop(first);
        assert!(!dir.join("db.lck").exists());
        // Left behind (there, nobody has it open): taken over.
        std::fs::write(dir.join("db.lck"), "").unwrap();
        drop(Lock::take(&dir).unwrap());
        assert!(!dir.join("db.lck").exists());
        std::fs::remove_dir(&dir).unwrap();
    }

    #[test]
    fn http_dates() {
        let t = SystemTime::UNIX_EPOCH + Duration::from_secs(1_790_423_627);
        let s = http_date(t);
        assert_eq!(s, "Sat, 26 Sep 2026 11:53:47 GMT");
        assert_eq!(parse_http_date(&s), Some(t));
    }
}
