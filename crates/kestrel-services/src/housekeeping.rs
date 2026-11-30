//! The machine's health, for the few notices worth a notification (GNOME's housekeeping
//! plugin, gsd-disk-space.c, and Cockpit's failed units): disks nearly full, and the user's
//! systemd units that failed. No memory or OOM watching.

use futures::{SinkExt, Stream, StreamExt};
use std::time::Duration;

// --- Disk space --------------------------------------------------------------------------------

/// A filesystem low on space: where (the path checked), bytes free to the user, and its size.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Low {
    pub path: String,
    pub free: u64,
    pub size: u64,
}

impl Low {
    /// The share free, 0 to 1.
    pub fn fraction(&self) -> f64 {
        if self.size == 0 {
            1.0
        } else {
            self.free as f64 / self.size as f64
        }
    }
}

/// GNOME's thresholds (gsd-disk-space.c with its schema's defaults): low when no more than 5 %
/// is free and no more than 1 GB. A big disk with 5 % free still has plenty; a small one with
/// 1 GB free is not full.
pub fn is_low(free: u64, size: u64) -> bool {
    const PERCENT: f64 = 0.05;
    const BYTES: u64 = 1 << 30;
    size > 0 && (free as f64 / size as f64) <= PERCENT && free <= BYTES
}

/// (bytes free to the user, size) of the filesystem holding `path`.
fn statvfs(path: &str) -> Option<(u64, u64)> {
    let c = std::ffi::CString::new(path).ok()?;
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    // Safety: a valid C string and a zeroed struct the call fills.
    if unsafe { libc::statvfs(c.as_ptr(), &mut st) } != 0 || st.f_blocks == 0 {
        return None;
    }
    Some((st.f_bavail * st.f_frsize, st.f_blocks * st.f_frsize))
}

/// The low ones of the system's disk (/) and the home folder's, once each (both on one
/// filesystem: the home folder only, where the user's files are).
pub fn low_now() -> Vec<Low> {
    let home = std::env::var("HOME").unwrap_or_default();
    let mut seen: Vec<(u64, u64)> = Vec::new();
    let mut out = Vec::new();
    for path in [home.as_str(), "/"] {
        if path.is_empty() {
            continue;
        }
        let Some((free, size)) = statvfs(path) else {
            continue;
        };
        // The same numbers read at the same moment: the same filesystem (btrfs subvolumes have
        // ids of their own but share their space).
        if seen.contains(&(free, size)) {
            continue;
        }
        seen.push((free, size));
        if is_low(free, size) {
            out.push(Low {
                path: path.to_string(),
                free,
                size,
            });
        }
    }
    out
}

/// What is left, the way people say it: "640 MB", "1.2 GB".
pub fn left(bytes: u64) -> String {
    let mb = bytes as f64 / 1e6;
    if mb < 1000.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{:.1} GB", mb / 1000.0)
    }
}

/// The low filesystems: sent at each check while there are any (the shell decides whether it
/// is worth saying again), and once when there are none any more. There is no kernel event for
/// a disk filling, so this reads statvfs every five minutes, the first five minutes after the
/// shell starts (never at the busy moment of login).
pub fn low_space() -> impl Stream<Item = Vec<Low>> {
    crate::stream::channel(2, async |mut out| {
        const EVERY: Duration = Duration::from_secs(300);
        let mut was_low = false;
        loop {
            tokio::time::sleep(EVERY).await;
            let low = tokio::task::spawn_blocking(low_now)
                .await
                .unwrap_or_default();
            if low.is_empty() && !was_low {
                continue;
            }
            was_low = !low.is_empty();
            if out.send(low).await.is_err() {
                return;
            }
        }
    })
}

// --- Failed units ------------------------------------------------------------------------------

const SYSTEMD: &str = "org.freedesktop.systemd1";

/// A unit in the failed state: its name and description.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Failed {
    pub unit: String,
    pub description: String,
}

/// Units that are about the machine, not an app: apps' own scopes and services (`app-…`, the
/// freedesktop naming for launched apps) and slices are left out, so an app quitting badly or
/// killed for memory is not a notice.
pub fn worth_telling(unit: &str) -> bool {
    !(unit.starts_with("app-") || unit.ends_with(".scope") || unit.ends_with(".slice"))
}

type UnitRow = (
    String,
    String,
    String,
    String,
    String,
    String,
    zbus::zvariant::OwnedObjectPath,
    u32,
    String,
    zbus::zvariant::OwnedObjectPath,
);

async fn failed_now(c: &zbus::Connection) -> zbus::Result<Vec<Failed>> {
    let rows: Vec<UnitRow> = crate::dbus::proxy(
        c,
        SYSTEMD,
        "/org/freedesktop/systemd1",
        "org.freedesktop.systemd1.Manager",
    )
    .await?
    .call("ListUnitsFiltered", &(vec!["failed"],))
    .await?;
    let mut out: Vec<Failed> = rows
        .into_iter()
        .filter(|r| worth_telling(&r.0))
        .map(|r| Failed {
            unit: r.0,
            description: r.1,
        })
        .collect();
    out.sort();
    Ok(out)
}

/// Why the failed units were not read. systemd reloading (`daemon-reload`, after every package
/// change) drops the calls in flight ("NoReply"): expected, and the watcher starts again on
/// its own (`subs::forever`); anything else is worth a warning.
fn note(e: &zbus::Error) {
    match e {
        zbus::Error::MethodError(name, ..)
            if name.as_str() == "org.freedesktop.DBus.Error.NoReply" =>
        {
            log::debug!("failed units: systemd reloading; asked again");
        }
        _ => log::warn!("failed units: {e}"),
    }
}

/// The user's failed units (the session bus's systemd), whole, on start and after every change
/// systemd announces (it announces unit changes once a client has called `Subscribe`). The
/// first list is what was failed before; the shell tells only of units that join it later.
pub fn failed_units() -> impl Stream<Item = Vec<Failed>> {
    crate::stream::channel(2, async |mut out| {
        let Ok(c) = zbus::Connection::session().await else {
            return;
        };
        let Ok(manager) = crate::dbus::proxy(
            &c,
            SYSTEMD,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await
        else {
            return;
        };
        let subscribed: zbus::Result<()> = manager.call("Subscribe", &()).await;
        if let Err(e) = subscribed {
            note(&e);
            return;
        }
        let Ok(mut changes) = crate::dbus::changes(&c, SYSTEMD).await else {
            return;
        };
        let mut last = None;
        loop {
            match failed_now(&c).await {
                Ok(f) if last.as_ref() != Some(&f) => {
                    last = Some(f.clone());
                    if out.send(f).await.is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                Err(e) => {
                    note(&e);
                    return;
                }
            }
            if changes.next().await.is_none() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_is_gnomes_rule() {
        const GB: u64 = 1 << 30;
        // 4 % free of 500 GB is 20 GB: plenty.
        assert!(!is_low(20 * GB, 500 * GB));
        // 0.8 GB of 500 GB: low.
        assert!(is_low(GB * 8 / 10, 500 * GB));
        // 0.8 GB free of a 10 GB partition is 8 %: not low.
        assert!(!is_low(GB * 8 / 10, 10 * GB));
    }

    #[test]
    fn apps_are_not_the_machine() {
        assert!(worth_telling("tumblerd.service"));
        assert!(!worth_telling("app-firefox@123.service"));
        assert!(!worth_telling("app-gnome-kitty-42.scope"));
        assert!(!worth_telling("session.slice"));
    }
}
