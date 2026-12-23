//! Pending package updates (crate::pacman: pacman's databases, the sync ones in a temporary
//! folder as checkupdates does, and the AUR's web API, as yay -Qua does). Checked a minute after
//! start, every two hours, and again right after any package is installed or upgraded
//! (pacman's database changes).

use futures::{SinkExt, Stream, StreamExt};
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct State {
    pub repo: usize,
    pub aur: usize,
}

impl State {
    pub fn total(&self) -> usize {
        self.repo + self.aur
    }
}

/// One pending update: name, version now, version offered, from the AUR.
#[derive(Clone, Debug, PartialEq)]
pub struct Package {
    pub name: String,
    pub from: String,
    pub to: String,
    pub aur: bool,
}

/// Every pending update, repo and AUR: None if the repos could not be checked (offline), and
/// the AUR part None if the AUR could not be reached.
async fn pending() -> Option<(Vec<Package>, Option<Vec<Package>>)> {
    let crate::pacman::RepoCheck {
        updates: repo,
        foreign,
    } = crate::pacman::repo_updates().await?;
    let to = |u: crate::pacman::Update| Package {
        name: u.name,
        from: u.from,
        to: u.to,
        aur: u.aur,
    };
    let aur = crate::pacman::aur_updates(&foreign)
        .await
        .map(|v| v.into_iter().map(to).collect());
    Some((repo.into_iter().map(to).collect(), aur))
}

/// Every pending update, by name (repo and AUR), and whether the AUR was reached; Err when the
/// repos could not be checked. A failed check read as "no updates" said "Up to date" offline
/// (Settings › Updates, QA 2026-12-14).
pub async fn list() -> Result<(Vec<Package>, bool), String> {
    let Some((mut v, aur)) = pending().await else {
        return Err("The repositories can't be checked (offline, or checkupdates failed)".into());
    };
    let reached = aur.is_some();
    v.extend(aur.unwrap_or_default());
    v.sort_by(|a, b| a.name.cmp(&b.name));
    Ok((v, reached))
}

/// Resolves when pacman's local database changes (packages installed, upgraded or removed),
/// in pacman.conf's DBPath (as upgrade.rs reads it; the path was written in here). An error
/// when it can't be watched: then only the two-hour look sees an upgrade, and that is said.
async fn pacman_changed() -> Result<(), String> {
    let local = tokio::task::spawn_blocking(|| crate::pacman::conf().dbpath.join("local"))
        .await
        .map_err(|e| format!("pacman.conf could not be read ({e})"))?;
    let ino = inotify::Inotify::init().map_err(|e| format!("inotify: {e}"))?;
    let mask =
        inotify::WatchMask::CREATE | inotify::WatchMask::DELETE | inotify::WatchMask::MOVED_TO;
    ino.watches()
        .add(&local, mask)
        .map_err(|e| format!("{}: {e}", local.display()))?;
    let mut events = ino
        .into_event_stream([0u8; 1024])
        .map_err(|e| format!("inotify: {e}"))?;
    let _ = events.next().await;
    Ok(())
}

/// When this process started (the first look-up waits out its first minute).
static STARTED: std::sync::LazyLock<std::time::Instant> =
    std::sync::LazyLock::new(std::time::Instant::now);
/// The last count, kept when nothing listens (the module taken off the bar): shown at once
/// when it is put back.
static KEPT: std::sync::Mutex<Option<State>> = std::sync::Mutex::new(None);

/// Marks this process's start (call early: `stream`'s first wait counts from it).
pub fn started() {
    std::sync::LazyLock::force(&STARTED);
}

/// The service's state stream: a snapshot on start and after every change. The first look-up
/// stays out of the shell's first minute (it asks the mirrors); started later (the module put
/// on the bar), it looks at once, the last count shown meanwhile. It waited a minute every
/// time it started, so the module came long after it was turned on (a report 2026-11-28).
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(1, async |mut out| {
        let kept = KEPT.lock().ok().and_then(|k| *k);
        if let Some(k) = kept
            && out.send(k).await.is_err()
        {
            return;
        }
        let quiet = Duration::from_secs(60).saturating_sub(STARTED.elapsed());
        if !quiet.is_zero() {
            tokio::time::sleep(quiet).await;
        }
        let mut last: Option<State> = kept;
        loop {
            // Offline (or the mirrors unreachable) the count is unknown, not zero: the last one
            // stays, it is tried again in ten minutes, and the health row says the count is
            // from before (it showed as current with nothing saying so).
            let Some((repo, aur)) = pending().await else {
                crate::health::answering(Err(
                    "not answering: the package databases could not be checked (offline?)".into(),
                ));
                tokio::time::sleep(Duration::from_secs(600)).await;
                continue;
            };
            // The AUR not reached: its last count stays, said the same way.
            crate::health::answering(match &aur {
                Some(_) => Ok(()),
                None => Err("not answering: the AUR could not be reached".into()),
            });
            let s = State {
                repo: repo.len(),
                aur: aur.map_or_else(|| last.map_or(0, |l| l.aur), |a| a.len()),
            };
            if last != Some(s) {
                last = Some(s);
                if let Ok(mut k) = KEPT.lock() {
                    *k = Some(s);
                }
                if out.send(s).await.is_err() {
                    return;
                }
            }
            // Wait for the two-hour mark or a pacman transaction, whichever comes first.
            let timer = tokio::time::sleep(Duration::from_secs(2 * 3600));
            tokio::pin!(timer);
            let changed = async {
                match pacman_changed().await {
                    Ok(()) => {}
                    Err(e) => {
                        log::error!("updates: upgrades are not seen as they happen: {e}");
                        std::future::pending::<()>().await;
                    }
                }
            };
            tokio::select! {
                () = &mut timer => {}
                () = changed => {
                    // Let the transaction finish before counting again.
                    tokio::time::sleep(Duration::from_secs(5)).await;
                }
            }
        }
    })
}

/// A firmware update fwupd offers (from the LVFS): the device, its version now and the new
/// one, and fwupd's id for it.
#[derive(Clone, Debug, PartialEq)]
pub struct Firmware {
    pub device: String,
    pub from: String,
    pub to: String,
    pub id: String,
    /// Plugged in needed, and a restart after.
    pub needs_ac: bool,
    pub needs_reboot: bool,
}

/// Firmware updates from fwupd's metadata as it has it (no download; fwupd refreshes it on
/// its own timer), asked over its D-Bus API (org.freedesktop.fwupd: GetDevices, then
/// GetUpgrades for each updatable one), as fwupdmgr get-updates asks. Empty without fwupd.
pub async fn firmware() -> Vec<Firmware> {
    use std::collections::HashMap;
    use zbus::zvariant::OwnedValue;
    // fwupd's FwupdDeviceFlags (libfwupd/fwupd-device.rs).
    const UPDATABLE: u64 = 1 << 1;
    const REQUIRE_AC: u64 = 1 << 3;
    const NEEDS_REBOOT: u64 = 1 << 8;
    type Dict = HashMap<String, OwnedValue>;
    let Ok(c) = crate::dbus::connect(crate::dbus::Bus::System).await else {
        return Vec::new();
    };
    let Ok(fwupd) =
        crate::dbus::proxy(&c, "org.freedesktop.fwupd", "/", "org.freedesktop.fwupd").await
    else {
        return Vec::new();
    };
    let devices: Vec<Dict> = fwupd.call("GetDevices", &()).await.unwrap_or_default();
    let text = |d: &Dict, k: &str| {
        d.get(k)
            .and_then(|v| String::try_from(v.clone()).ok())
            .unwrap_or_default()
    };
    let mut list = Vec::new();
    for d in &devices {
        let flags = d
            .get("Flags")
            .and_then(|v| u64::try_from(v.clone()).ok())
            .unwrap_or(0);
        if flags & UPDATABLE == 0 {
            continue;
        }
        let id = text(d, "DeviceId");
        // An error ("nothing to do") means no update for it.
        let releases: Vec<Dict> = fwupd
            .call("GetUpgrades", &(id.as_str(),))
            .await
            .unwrap_or_default();
        let Some(r) = releases.first() else {
            continue;
        };
        let name = text(d, "Name");
        list.push(Firmware {
            device: if name.is_empty() {
                "Device".into()
            } else {
                name
            },
            from: text(d, "Version"),
            to: text(r, "Version"),
            id,
            needs_ac: flags & REQUIRE_AC != 0,
            needs_reboot: flags & NEEDS_REBOOT != 0,
        });
    }
    list
}

#[cfg(test)]
mod live_fw {
    /// Firmware updates as fwupd reports them here (by hand: `--ignored`).
    #[tokio::test]
    #[ignore]
    async fn asks_fwupd() {
        println!("{:?}", super::firmware().await);
    }
}
