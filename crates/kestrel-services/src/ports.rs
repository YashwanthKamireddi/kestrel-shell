//! The ports this user's programs listen on (p3dro's port watcher, read natively): the
//! kernel's TCP tables (`/proc/net/tcp`, `tcp6`), one row per (port, program), whether it is
//! open to the network or only to this computer, and how many connections it has. The table
//! rows carry their owner's uid, so another user's and the system's sockets are left out
//! without looking at them; which program holds a socket is found from `/proc/<pid>/fd`, and
//! only again when the set of listening sockets changed. Nothing is spawned (p3dro runs a
//! Python `ss` wrapper every 5 s).

use std::collections::{BTreeMap, HashMap};

/// One port being listened on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Port {
    pub port: u16,
    /// Reachable from the network (bound to every address or a non-loopback one), not only
    /// from this computer.
    pub exposed: bool,
    /// The program (its pid and name), when found.
    pub pid: Option<u32>,
    pub program: String,
    /// Established connections to it now.
    pub connections: u32,
}

/// A socket row of the TCP table: local address, port, state, uid, inode.
struct Row {
    loopback: bool,
    port: u16,
    remote_port: u16,
    state: u8,
    uid: u32,
    inode: u64,
}

/// The rows of `/proc/net/tcp` or `tcp6` (`v6`: addresses are 32 hex digits).
fn rows(text: &str, v6: bool) -> Vec<Row> {
    text.lines()
        .skip(1)
        .filter_map(|l| {
            let f: Vec<&str> = l.split_whitespace().collect();
            let (local, remote) = (f.get(1)?, f.get(2)?);
            let (addr, port) = local.split_once(':')?;
            let remote_port = u16::from_str_radix(remote.split_once(':')?.1, 16).ok()?;
            let loopback = if v6 {
                // ::1 (in the kernel's word order) or ::ffff:127.x.
                addr == "00000000000000000000000001000000"
                    || (addr.starts_with("0000000000000000FFFF0000") && addr.ends_with("7F"))
            } else {
                addr.ends_with("7F")
            };
            Some(Row {
                loopback,
                port: u16::from_str_radix(port, 16).ok()?,
                remote_port,
                state: u8::from_str_radix(f.get(3)?, 16).ok()?,
                uid: f.get(7)?.parse().ok()?,
                inode: f.get(9)?.parse().ok()?,
            })
        })
        .collect()
}

/// This user's processes holding each of `inodes` (socket inode → pid, name).
fn holders(inodes: &[u64]) -> HashMap<u64, (u32, String)> {
    let mut out = HashMap::new();
    let Ok(procs) = std::fs::read_dir("/proc") else {
        return out;
    };
    let me = unsafe { libc::getuid() };
    for p in procs.flatten() {
        let Some(pid) = p.file_name().to_str().and_then(|s| s.parse::<u32>().ok()) else {
            continue;
        };
        // Only this user's (another's fds cannot be read anyway).
        let mine = std::fs::metadata(p.path())
            .map(|m| std::os::unix::fs::MetadataExt::uid(&m) == me)
            .unwrap_or(false);
        if !mine {
            continue;
        }
        let Ok(fds) = std::fs::read_dir(p.path().join("fd")) else {
            continue;
        };
        for fd in fds.flatten() {
            let Ok(target) = std::fs::read_link(fd.path()) else {
                continue;
            };
            let t = target.to_string_lossy();
            if let Some(inode) = t
                .strip_prefix("socket:[")
                .and_then(|r| r.strip_suffix(']'))
                .and_then(|n| n.parse::<u64>().ok())
                && inodes.contains(&inode)
            {
                let name = std::fs::read_to_string(p.path().join("comm"))
                    .unwrap_or_default()
                    .trim()
                    .to_string();
                out.insert(inode, (pid, name));
            }
        }
        if out.len() == inodes.len() {
            break;
        }
    }
    out
}

/// What was found last: the listening inodes and their holders (looked up again only when
/// the inodes change).
#[derive(Default)]
pub struct Scanner {
    inodes: Vec<u64>,
    held: HashMap<u64, (u32, String)>,
}

impl Scanner {
    /// The ports this user listens on now, by port, a program once.
    pub fn scan(&mut self) -> Vec<Port> {
        let me = unsafe { libc::getuid() };
        let mut all = Vec::new();
        for (path, v6) in [("/proc/net/tcp", false), ("/proc/net/tcp6", true)] {
            if let Ok(t) = std::fs::read_to_string(path) {
                all.extend(rows(&t, v6));
            }
        }
        // LISTEN is state 0A; ESTABLISHED 01.
        let listening: Vec<&Row> = all
            .iter()
            .filter(|r| r.state == 0x0A && r.uid == me)
            .collect();
        let mut inodes: Vec<u64> = listening.iter().map(|r| r.inode).collect();
        inodes.sort_unstable();
        if inodes != self.inodes {
            self.held = holders(&inodes);
            self.inodes = inodes;
        }
        let mut ports: BTreeMap<(u16, Option<u32>), Port> = BTreeMap::new();
        for r in listening {
            let held = self.held.get(&r.inode);
            let key = (r.port, held.map(|h| h.0));
            let p = ports.entry(key).or_insert_with(|| Port {
                port: r.port,
                exposed: false,
                pid: held.map(|h| h.0),
                program: held.map(|h| h.1.clone()).unwrap_or_default(),
                connections: 0,
            });
            p.exposed |= !r.loopback;
        }
        for p in ports.values_mut() {
            p.connections = all
                .iter()
                .filter(|r| r.state == 0x01 && r.port == p.port && r.remote_port != 0)
                .count() as u32;
        }
        ports.into_values().collect()
    }
}

/// The ports a program started from a terminal listens on (`system::from_terminal`: a dev
/// server, a test's server), read now and every 3 s, sent when they changed (a listening socket
/// opening or closing has no event to hear). A daemon's (sccache's) and an app's own are not the user's
/// doing now; Command's Ports scope lists every one (`Scanner`).
pub fn stream() -> impl futures::Stream<Item = Vec<Port>> {
    use futures::SinkExt;
    crate::stream::channel(2, async |mut out| {
        let mut scanner = Scanner::default();
        let mut last: Option<Vec<Port>> = None;
        loop {
            let (s, now) = tokio::task::spawn_blocking(move || {
                let mut now = scanner.scan();
                now.retain(|p| p.pid.is_some_and(crate::system::from_terminal));
                (scanner, now)
            })
            .await
            .unwrap_or_default();
            scanner = s;
            if last.as_ref() != Some(&now) {
                if out.send(now.clone()).await.is_err() {
                    return;
                }
                last = Some(now);
            }
            tokio::time::sleep(std::time::Duration::from_secs(3)).await;
        }
    })
}

/// Done when nothing of this user's listens on `port` any more: the tables read every 2 s (a
/// socket closing has no event to hear).
pub async fn freed(port: u16) {
    let mut scanner = Scanner::default();
    loop {
        let (s, held) = tokio::task::spawn_blocking(move || {
            let held = scanner.scan().iter().any(|p| p.port == port);
            (scanner, held)
        })
        .await
        .unwrap_or_else(|_| (Scanner::default(), true));
        scanner = s;
        if !held {
            return;
        }
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    }
}

/// Asks program `pid` to stop (SIGTERM), or makes it (`force`: SIGKILL). Only this user's.
pub fn stop(pid: u32, force: bool) -> Result<(), String> {
    let sig = if force { libc::SIGKILL } else { libc::SIGTERM };
    // Safety: a signal to a pid; the kernel refuses another user's.
    if unsafe { libc::kill(pid as i32, sig) } == 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error().to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_listening_rows_and_tells_loopback_from_exposed() {
        let v4 = "  sl  local_address rem_address   st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 0100007F:0BB8 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 111 1\n   1: 00000000:1F90 00000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 222 1\n";
        let r = rows(v4, false);
        assert_eq!(r.len(), 2);
        assert_eq!((r[0].port, r[0].loopback, r[0].inode), (3000, true, 111));
        assert_eq!((r[1].port, r[1].loopback), (8080, false));
        let v6 = "  sl  local_address remote_address st tx_queue rx_queue tr tm->when retrnsmt   uid  timeout inode\n   0: 00000000000000000000000001000000:1538 00000000000000000000000000000000:0000 0A 00000000:00000000 00:00000000 00000000  1000        0 333 1\n";
        let r = rows(v6, true);
        assert_eq!((r[0].port, r[0].loopback), (5432, true));
    }
}
