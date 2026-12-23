//! The machine's health, for the few notices worth a notification (GNOME's housekeeping
//! plugin, gsd-disk-space.c, and Cockpit's failed units): disks nearly full, and the user's
//! systemd units that failed, apps the system closed because memory ran out, and programs that
//! crashed.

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
/// is free and no more than 1 GiB (gsd's GIGABYTE is 1024³ bytes). A big disk with 5 % free
/// still has plenty; a small one with 1 GiB free is not full.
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
        // Its calls give up after `dbus::CALL_TIMEOUT` (a plain connection waited forever on a
        // wedged systemd), and every early end says why in the log.
        let c = match crate::dbus::connect(crate::dbus::Bus::Session).await {
            Ok(c) => c,
            Err(e) => return note(&e),
        };
        let manager = match crate::dbus::proxy(
            &c,
            SYSTEMD,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await
        {
            Ok(m) => m,
            Err(e) => return note(&e),
        };
        let subscribed: zbus::Result<()> = manager.call("Subscribe", &()).await;
        if let Err(e) = subscribed {
            note(&e);
            return;
        }
        let mut changes = match crate::dbus::changes(&c, SYSTEMD).await {
            Ok(changes) => changes,
            Err(e) => return note(&e),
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

// --- Apps closed for memory -------------------------------------------------------------------

/// The app a unit is: "app-kestrel-kitty-1a2b3c4d.service" is kitty, "app-org.chromium.Chromium-
/// 1648.scope" is org.chromium.Chromium (the systemd desktop-environment naming: app-
/// [launcher-]ID-RANDOM). None for a unit that is not an app's.
pub fn app_of_unit(unit: &str) -> Option<String> {
    let rest = unit.strip_prefix("app-")?;
    let rest = rest
        .strip_suffix(".service")
        .or_else(|| rest.strip_suffix(".scope"))?;
    // The random part after the last dash, then kestrel's own launcher word.
    let (id, _) = rest.rsplit_once('-')?;
    let id = id.strip_prefix("kestrel-").unwrap_or(id);
    (!id.is_empty()).then(|| id.to_string())
}

/// A unit's name from its systemd object path ("/org/freedesktop/systemd1/unit/app_2dkitty_2eservice"
/// is "app-kitty.service": bus-escaped, `_XX` a byte in hex).
fn unit_of_path(path: &str) -> Option<String> {
    let esc = path.strip_prefix("/org/freedesktop/systemd1/unit/")?;
    let b = esc.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'_' && i + 2 < b.len() {
            let hex = std::str::from_utf8(&b[i + 1..i + 3]).ok()?;
            out.push(u8::from_str_radix(hex, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Apps the system closed because memory ran out, as each happens: the user's systemd marks the
/// app's unit `Result=oom-kill` (the kernel's OOM killer or systemd-oomd ended it), which an app
/// unit only gets that way (KDE Plasma 6.3's notice). Each app runs as its unit
/// (`systemd::launch`, or the scope Chromium makes itself); before, such an app just vanished.
pub fn apps_killed() -> impl Stream<Item = String> {
    crate::stream::channel(4, async |mut out| {
        let c = match crate::dbus::connect(crate::dbus::Bus::Session).await {
            Ok(c) => c,
            Err(e) => return note(&e),
        };
        let manager = match crate::dbus::proxy(
            &c,
            SYSTEMD,
            "/org/freedesktop/systemd1",
            "org.freedesktop.systemd1.Manager",
        )
        .await
        {
            Ok(m) => m,
            Err(e) => return note(&e),
        };
        let subscribed: zbus::Result<()> = manager.call("Subscribe", &()).await;
        if let Err(e) = subscribed {
            return note(&e);
        }
        let rule = match zbus::MatchRule::builder()
            .msg_type(zbus::message::Type::Signal)
            .sender(SYSTEMD)
            .and_then(|r| r.interface("org.freedesktop.DBus.Properties"))
            .and_then(|r| r.member("PropertiesChanged"))
            .and_then(|r| r.path_namespace("/org/freedesktop/systemd1/unit"))
        {
            Ok(r) => r.build(),
            Err(e) => return note(&e),
        };
        let mut signals = match zbus::MessageStream::for_match_rule(rule, &c, Some(64)).await {
            Ok(s) => s,
            Err(e) => return note(&e),
        };
        while let Some(m) = signals.next().await {
            let Ok(m) = m else { continue };
            type Changed = (
                String,
                std::collections::HashMap<String, zbus::zvariant::OwnedValue>,
                Vec<String>,
            );
            let Ok((iface, changed, _)) = m.body().deserialize::<Changed>() else {
                continue;
            };
            if iface != "org.freedesktop.systemd1.Service"
                && iface != "org.freedesktop.systemd1.Scope"
            {
                continue;
            }
            let oom = changed
                .get("Result")
                .and_then(|v| String::try_from(v.clone()).ok())
                .is_some_and(|r| r == "oom-kill");
            if !oom {
                continue;
            }
            let Some(unit) = m.header().path().and_then(|p| unit_of_path(p.as_str())) else {
                continue;
            };
            let Some(app) = app_of_unit(&unit) else {
                continue;
            };
            log::error!("{unit}: closed by the system, memory ran out");
            // Its name as its desktop entry gives it (read off the async threads).
            let name = match tokio::task::spawn_blocking({
                let app = app.clone();
                move || crate::apps::name_for_class(&app)
            })
            .await
            {
                Ok(n) => n,
                Err(e) => {
                    log::error!("{unit}: its app's name not read ({e})");
                    app
                }
            };
            if out.send(name).await.is_err() {
                return;
            }
        }
    })
}

// --- Programs that crashed ---------------------------------------------------------------------

/// Where systemd-coredump keeps each crash's core (`Storage=external`, the default), one file
/// per crash, readable by its owner (an ACL); a crash it does not keep is not told.
const COREDUMPS: &str = "/var/lib/systemd/coredump";
/// The same program's crashes told once a minute at most (Omarchy's crash watch: a program
/// crashing in a loop is one notice, not a stream).
const CRASH_QUIET: Duration = Duration::from_secs(60);
/// At start, a kestrel crash this recent is told: it was this shell's last run, restarted.
const OWN_CRASH: Duration = Duration::from_secs(120);

/// A program that crashed: its process name and pid (what `coredumpctl info` takes).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Crash {
    /// The name it is known by (its desktop entry's, else its process name).
    pub name: String,
    pub program: String,
    pub pid: u32,
    /// When, from the file name (microseconds since 1970).
    pub at_us: u64,
}

/// A core's file name read: "core.COMM.UID.BOOT_ID.PID.USEC[.zst|.lz4|.xz]", COMM with its dots,
/// slashes and spaces written `\xHH` (systemd's coredump.c `make_filename`). Only `uid`'s.
pub fn crash_of_file(name: &str, uid: u32) -> Option<Crash> {
    let parts: Vec<&str> = name.strip_prefix("core.")?.split('.').collect();
    let (comm, u, _boot, pid, at) = match parts.as_slice() {
        [c, u, b, p, t] | [c, u, b, p, t, _] => (*c, *u, *b, *p, *t),
        _ => return None,
    };
    if u.parse::<u32>().ok()? != uid {
        return None;
    }
    let mut program = Vec::with_capacity(comm.len());
    let b = comm.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match (b[i], b.get(i + 1)) {
            (b'\\', Some(b'x')) if i + 4 <= b.len() => {
                let hex = std::str::from_utf8(&b[i + 2..i + 4]).ok()?;
                program.push(u8::from_str_radix(hex, 16).ok()?);
                i += 4;
            }
            (c, _) => {
                program.push(c);
                i += 1;
            }
        }
    }
    let program = String::from_utf8_lossy(&program).into_owned();
    Some(Crash {
        name: program.clone(),
        program,
        pid: pid.parse().ok()?,
        at_us: at.parse().ok()?,
    })
}

/// The user's programs that crash, as systemd-coredump keeps each one's core (the folder
/// followed with inotify: no journal reader, nothing polled). At start, a kestrel crash of the
/// last two minutes is told too: the shell that crashed could not tell it. Each program at most
/// once a minute; the same crash never twice.
pub fn apps_crashed() -> impl Stream<Item = Crash> {
    crate::stream::channel(4, async |mut out| {
        // Safety: getuid cannot fail.
        let uid = unsafe { libc::getuid() };
        let Ok(ino) = inotify::Inotify::init() else {
            return;
        };
        // Its core made in place or moved into it (written under a temporary name first).
        let mask = inotify::WatchMask::CREATE | inotify::WatchMask::MOVED_TO;
        if let Err(e) = ino.watches().add(COREDUMPS, mask) {
            log::info!("crashes: {COREDUMPS} not followed ({e})");
            return std::future::pending().await;
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 1024]) else {
            return;
        };
        let mut told: std::collections::HashMap<String, std::time::Instant> =
            std::collections::HashMap::new();
        let mut seen: std::collections::HashSet<u32> = std::collections::HashSet::new();
        let now_us = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_micros() as u64)
            .unwrap_or(0);
        let own: Vec<Crash> = std::fs::read_dir(COREDUMPS)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|e| crash_of_file(&e.file_name().to_string_lossy(), uid))
            .filter(|c| {
                c.program == "kestrel"
                    && now_us.saturating_sub(c.at_us) < OWN_CRASH.as_micros() as u64
            })
            .collect();
        for c in own {
            seen.insert(c.pid);
            told.insert(c.program.clone(), std::time::Instant::now());
            if out.send(c).await.is_err() {
                return;
            }
        }
        while let Some(e) = events.next().await {
            let Ok(e) = e else { continue };
            let Some(c) = e
                .name
                .as_deref()
                .and_then(|n| crash_of_file(&n.to_string_lossy(), uid))
            else {
                continue;
            };
            if !seen.insert(c.pid) {
                continue;
            }
            log::warn!("{} (pid {}) crashed", c.program, c.pid);
            let now = std::time::Instant::now();
            if told
                .get(&c.program)
                .is_some_and(|t| now.duration_since(*t) < CRASH_QUIET)
            {
                continue;
            }
            told.insert(c.program.clone(), now);
            // Its name as its desktop entry gives it (read off the async threads).
            let program = c.program.clone();
            let name = tokio::task::spawn_blocking(move || crate::apps::name_for_class(&program))
                .await
                .unwrap_or_else(|_| c.program.clone());
            if out.send(Crash { name, ..c }).await.is_err() {
                return;
            }
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_apps_unit_names_its_app_and_its_path_its_unit() {
        assert_eq!(
            app_of_unit("app-kestrel-kitty-1a2b3c4d.service").as_deref(),
            Some("kitty")
        );
        assert_eq!(
            app_of_unit("app-org.chromium.Chromium-1648.scope").as_deref(),
            Some("org.chromium.Chromium")
        );
        assert_eq!(app_of_unit("kestrel.service"), None);
        assert_eq!(
            unit_of_path("/org/freedesktop/systemd1/unit/app_2dkitty_2d1_2eservice").as_deref(),
            Some("app-kitty-1.service")
        );
    }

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

    /// Names systemd-coredump wrote on the development machine (2026-12-17), and its escapes.
    #[test]
    fn a_cores_file_name_says_who_crashed() {
        let name =
            "core.Xwayland.1000.dc3d4791eba8467b9ed1f8d46ebdfc91.564280.1797521583000000.zst";
        assert_eq!(
            crash_of_file(name, 1000),
            Some(Crash {
                name: "Xwayland".into(),
                program: "Xwayland".into(),
                pid: 564280,
                at_us: 1797521583000000
            })
        );
        assert_eq!(crash_of_file(name, 1001), None, "another user's");
        let web = "core.Web\\x20Content.1000.dc3d.42.1797521583000000";
        assert_eq!(crash_of_file(web, 1000).unwrap().program, "Web Content");
        assert_eq!(crash_of_file(".#core.Xwayland.1000.x.1.2", 1000), None);
        assert_eq!(crash_of_file("core.too.few", 1000), None);
    }

    #[test]
    fn apps_are_not_the_machine() {
        assert!(worth_telling("tumblerd.service"));
        assert!(!worth_telling("app-firefox@123.service"));
        assert!(!worth_telling("app-gnome-kitty-42.scope"));
        assert!(!worth_telling("session.slice"));
    }
}
