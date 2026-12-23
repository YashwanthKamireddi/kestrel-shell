//! Service streams as subscriptions (`kestrel_runtime::Subscription`). Each subscription exists only while the app asks for
//! it, so a module that is switched off never starts its service. Every one but the one-shot
//! `at` runs under `forever`: if its stream ends or panics it is made again, so nothing freezes
//! on its last answer (docs/ARCHITECTURE.md, Stability: truth over events).

use crate::services::stream::forever;
use crate::services::{
    audio, bluetooth, clock, hyprland, mpris, network, notifications, power, system, tray, updates,
    vpn, web,
};
use kestrel_runtime::Subscription;

pub fn hyprland() -> Subscription<hyprland::State> {
    Subscription::run(|| forever("hyprland", hyprland::stream))
}
pub fn clock() -> Subscription<()> {
    Subscription::run(|| forever("clock", clock::stream))
}
pub fn seconds() -> Subscription<()> {
    Subscription::run(|| forever("seconds", clock::seconds))
}
/// Memory running short, as systemd tells its services (`services::pressure`).
pub fn pressure() -> Subscription<()> {
    Subscription::run(|| forever("pressure", crate::services::pressure::stream))
}
/// Away from the computer or back (`services::away`).
pub fn away() -> Subscription<bool> {
    Subscription::run(|| forever("away", crate::services::away::stream))
}
/// Caffeine as `kestrel idle` holds it (`services::idle::caffeine`).
pub fn idle_caffeine() -> Subscription<Option<bool>> {
    Subscription::run(|| forever("idle", crate::services::idle::caffeine))
}
/// The network's speed (`services::netspeed`).
pub fn netspeed() -> Subscription<(u64, u64)> {
    Subscription::run(|| forever("netspeed", crate::services::netspeed::stream))
}
/// How many containers run (`services::containers::count`).
/// What the user asked to be told of (`app::watch`), each as it comes; made again when the list
/// changes.
pub fn watches(list: Vec<crate::app::watch::When>) -> Subscription<crate::app::watch::Came> {
    Subscription::run_with(list, |l| crate::app::watch::stream(l.clone()))
}
pub fn containers() -> Subscription<usize> {
    Subscription::run(|| forever("containers", crate::services::containers::count))
}
/// The coding agents' sessions (`services::agents`).
pub fn agents() -> Subscription<crate::services::agents::Snapshot> {
    Subscription::run(|| forever("agents", crate::services::agents::stream))
}
/// The checks on GitHub of the repositories under `projects` (`services::ci`); made again
/// when the folder changes.
pub fn ci(projects: std::path::PathBuf) -> Subscription<crate::services::ci::Snapshot> {
    Subscription::run_with(projects, |p: &std::path::PathBuf| {
        let p = p.clone();
        forever("ci", move || crate::services::ci::stream(p.clone()))
    })
}
/// The ports this user listens on (`services::ports`).
pub fn ports() -> Subscription<Vec<crate::services::ports::Port>> {
    Subscription::run(|| forever("ports", crate::services::ports::stream))
}
/// Dictation's state, its microphone level while it listens, and how a session ended
/// (`services::dictation`, voxtype's runtime folder).
pub fn dictation() -> Subscription<crate::services::dictation::Event> {
    Subscription::run(|| forever("dictation", crate::services::dictation::stream))
}
pub fn camera() -> Subscription<Vec<String>> {
    Subscription::run(|| forever("camera", crate::services::camera::stream))
}
/// The apps the screen is shared with (PipeWire's picture, `services::pipewire`).
pub fn screen_shared() -> Subscription<Vec<String>> {
    Subscription::run(|| forever("screen-shared", crate::services::pipewire::screen_shared))
}
pub fn audio() -> Subscription<audio::State> {
    Subscription::run(|| forever("audio", audio::stream))
}
pub fn network() -> Subscription<network::State> {
    Subscription::run(|| forever("network", network::stream))
}
pub fn bluetooth() -> Subscription<bluetooth::State> {
    Subscription::run(|| forever("bluetooth", bluetooth::stream))
}
/// The AirPods at BlueZ object `path` (…/dev_B4_59_…): charge and fit.
pub fn airpods(path: &str) -> Subscription<Option<crate::services::airpods::Pods>> {
    let address = path
        .rsplit('/')
        .next()
        .and_then(|d| d.strip_prefix("dev_"))
        .unwrap_or_default()
        .replace('_', ":");
    Subscription::run_with(address, |a: &String| {
        let a = a.clone();
        forever("airpods", move || crate::services::airpods::stream(&a))
    })
}
pub fn bt_agent() -> Subscription<crate::services::bluetooth::Ask> {
    Subscription::run(|| forever("bluetooth-agent", crate::services::bluetooth::agent))
}
pub fn wifi_agent() -> Subscription<crate::services::network::Ask> {
    Subscription::run(|| forever("wifi-agent", crate::services::network::agent))
}
pub fn bt_visible() -> Subscription<String> {
    Subscription::run(|| forever("bluetooth-visible", crate::services::bluetooth::visible))
}

pub fn bt_search() -> Subscription<String> {
    Subscription::run(|| forever("bluetooth-search", crate::services::bluetooth::search))
}
/// GNOME Keyring's password prompts (kestrel is its system prompter).
pub fn keyring() -> Subscription<crate::services::keyring::Ask> {
    Subscription::run(|| forever("keyring", crate::services::keyring::stream))
}

pub fn polkit() -> Subscription<crate::services::polkit::Event> {
    Subscription::run(|| forever("polkit", crate::services::polkit::stream))
}
/// What apps ask through kestrel's portal backend (a file, which app opens something, a
/// screenshot or a colour).
pub fn portal() -> Subscription<crate::services::portal::Event> {
    Subscription::run(|| forever("portal", crate::services::portal::stream))
}
pub fn power() -> Subscription<power::State> {
    Subscription::run(|| forever("power", power::stream))
}
/// The screens followed: the layout kept for a set of screens applied as it is plugged in,
/// workspaces back on their screen as it returns (`services::displays::follow`); only what
/// went wrong comes out.
pub fn displays() -> Subscription<String> {
    Subscription::run(|| forever("displays", crate::services::displays::follow))
}
/// The keyboard backlight changed by its key: (level, top).
pub fn keyboard_light() -> Subscription<(i32, i32)> {
    Subscription::run(|| forever("keyboard-light", power::keyboard_light))
}
/// The laptop screen's backlight, each time it changes (`power::backlight_changes`).
pub fn backlight() -> Subscription<f32> {
    Subscription::run(|| forever("backlight", power::backlight_changes))
}
pub fn mpris() -> Subscription<mpris::State> {
    Subscription::run(|| forever("mpris", mpris::stream))
}
pub fn copied() -> Subscription<crate::services::clipboard::Copied> {
    Subscription::run(|| forever("clipboard", crate::services::clipboard::stream))
}
/// The key the clipboard and notification histories are sealed with, from the keyring
/// (`services::vault::keys`), or why it was not given.
pub fn history_key() -> Subscription<Result<crate::services::vault::Key, String>> {
    Subscription::run(|| forever("history key", crate::services::vault::keys))
}
/// The tray: only its host beside the prompt process (which keeps the watcher through shell
/// restarts, `services::tray::Role`), the whole of it otherwise.
pub fn tray() -> Subscription<tray::State> {
    if crate::app::separate_prompts() {
        Subscription::run(|| forever("tray", || tray::stream_as(tray::Role::Host)))
    } else {
        Subscription::run(|| forever("tray", tray::stream))
    }
}
pub fn notifications() -> Subscription<notifications::Event> {
    Subscription::run(|| forever("notifications", notifications::stream))
}
/// EasyEffects running or not, its presets (only while it is installed).
pub fn effects() -> Subscription<Option<crate::services::easyeffects::State>> {
    Subscription::run(|| forever("easyeffects", crate::services::easyeffects::stream))
}
pub fn vpn() -> Subscription<vpn::State> {
    Subscription::run(|| forever("vpn", vpn::stream))
}
/// The tailnet from tailscaled's own bus (only while its page shows).
pub fn tailnet() -> Subscription<Result<vpn::Tailnet, String>> {
    Subscription::run(|| forever("tailnet", vpn::tailnet))
}
/// WARP's state and tunnel figures (only while its page shows).
pub fn warp() -> Subscription<Result<Option<vpn::Warp>, String>> {
    Subscription::run(|| forever("warp", vpn::warp_live))
}
pub fn system() -> Subscription<system::State> {
    Subscription::run(|| forever("system", system::stream))
}
pub fn updates() -> Subscription<updates::State> {
    Subscription::run(|| forever("updates", updates::stream))
}
/// Filesystems nearly full (`/` and the home folder), read every five minutes.
pub fn low_space() -> Subscription<Vec<crate::services::housekeeping::Low>> {
    Subscription::run(|| forever("low-space", crate::services::housekeeping::low_space))
}
/// The user's failed systemd units, whole after every change.
/// Apps the system closed because memory ran out (`housekeeping::apps_killed`), by name.
pub fn apps_killed() -> Subscription<String> {
    Subscription::run(|| forever("apps killed", crate::services::housekeeping::apps_killed))
}
/// The user's programs that crashed (systemd-coredump's folder).
pub fn apps_crashed() -> Subscription<crate::services::housekeeping::Crash> {
    Subscription::run(|| forever("crashes", crate::services::housekeeping::apps_crashed))
}
pub fn failed_units() -> Subscription<Vec<crate::services::housekeeping::Failed>> {
    Subscription::run(|| forever("failed-units", crate::services::housekeeping::failed_units))
}
/// Whether the running kernel was replaced by a package upgrade (its modules gone).
pub fn restart_needed() -> Subscription<Option<crate::services::upgrade::Kernel>> {
    Subscription::run(|| forever("restart-needed", crate::services::upgrade::restart_needed))
}
/// The desktop entries and icons read again after a package change, the new answers in
/// (`services::stale::rebuilt`).
pub fn desktop_entries() -> Subscription<()> {
    Subscription::run(|| forever("desktop-entries", crate::services::stale::rebuilt))
}

/// Weather for a city, or exact coordinates with the city as the label.
pub fn weather(
    city: Option<&str>,
    lat: Option<f64>,
    lon: Option<f64>,
) -> Subscription<web::Weather> {
    let coords = lat
        .zip(lon)
        .map(|(a, b)| ((a * 1e6) as i64, (b * 1e6) as i64));
    match city {
        Some(c) if !c.trim().is_empty() || coords.is_some() => Subscription::run_with(
            web::Place {
                name: c.to_string(),
                coords,
            },
            |p: &web::Place| {
                let p = p.clone();
                forever("weather", move || web::weather_stream(&p))
            },
        ),
        _ => Subscription::none(),
    }
}

/// Which file in `~/.config/kestrel/` changed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConfigFile {
    Toml,
    Lua,
}

/// Changes to config.toml and init.lua, so edits apply without a restart. The directory is
/// watched (not the files) because editors save by replacing the file.
pub fn config_files() -> Subscription<ConfigFile> {
    Subscription::run(|| forever("config", config_stream))
}

fn config_stream() -> impl futures::Stream<Item = ConfigFile> {
    use futures::{SinkExt, StreamExt};
    crate::services::stream::channel(4, async |mut out| {
        let dir = crate::config::path()
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();
        let _ = std::fs::create_dir_all(&dir);
        let Ok(ino) = inotify::Inotify::init() else {
            return;
        };
        let mask = inotify::WatchMask::CLOSE_WRITE
            | inotify::WatchMask::MOVED_TO
            | inotify::WatchMask::CREATE
            | inotify::WatchMask::DELETE;
        if let Err(e) = ino.watches().add(&dir, mask) {
            log::warn!("config: watching {}: {e}", dir.display());
            return;
        }
        // Plugins: their folder and each plugin's own (a new plugin is watched when it appears).
        let plugins = crate::lua::plugins_dir();
        let mut watches = ino.watches();
        let watch_plugins = |w: &mut inotify::Watches| {
            let _ = w.add(&plugins, mask);
            if let Ok(rd) = std::fs::read_dir(&plugins) {
                for e in rd.flatten().filter(|e| e.path().is_dir()) {
                    let _ = w.add(e.path(), mask);
                }
            }
        };
        watch_plugins(&mut watches);
        let Ok(mut events) = ino.into_event_stream([0u8; 4096]) else {
            return;
        };
        while let Some(Ok(e)) = events.next().await {
            let file = match e.name.as_deref().and_then(|n| n.to_str()) {
                Some("config.toml") => ConfigFile::Toml,
                Some("init.lua") => ConfigFile::Lua,
                Some("plugins") => {
                    watch_plugins(&mut watches);
                    ConfigFile::Lua
                }
                Some(n) if n.ends_with(".lua") || n == "plugin.toml" => ConfigFile::Lua,
                // A plugin folder added or removed.
                Some(_) if e.mask.contains(inotify::EventMask::ISDIR) => {
                    watch_plugins(&mut watches);
                    ConfigFile::Lua
                }
                _ => continue,
            };
            // An editor's save is several events; let it finish, then report once.
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            if out.send(file).await.is_err() {
                return;
            }
        }
    })
}

/// Something in `dir` appeared, went, was renamed or finished being written: once per burst
/// (a copy of many files, an app saving through a temporary file), at most every
/// `FOLDER_QUIET`. Only while asked for (the file picker showing that folder).
pub fn folder(dir: std::path::PathBuf) -> Subscription<()> {
    Subscription::run_with(dir, |d| {
        let d = d.clone();
        forever("folder", move || folder_stream(d.clone()))
    })
}

/// How long a burst of changes in a watched folder is gathered into one.
const FOLDER_QUIET: std::time::Duration = std::time::Duration::from_millis(150);

fn folder_stream(dir: std::path::PathBuf) -> impl futures::Stream<Item = ()> {
    use futures::{SinkExt, StreamExt};
    crate::services::stream::channel(1, async move |mut out| {
        let Ok(ino) = inotify::Inotify::init() else {
            std::future::pending::<()>().await;
            return;
        };
        let mask = inotify::WatchMask::CREATE
            | inotify::WatchMask::DELETE
            | inotify::WatchMask::MOVED_FROM
            | inotify::WatchMask::MOVED_TO
            | inotify::WatchMask::CLOSE_WRITE
            | inotify::WatchMask::DELETE_SELF
            | inotify::WatchMask::MOVE_SELF;
        if ino.watches().add(&dir, mask).is_err() {
            // Not watchable (gone, no permission): nothing will come.
            std::future::pending::<()>().await;
            return;
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 4096]) else {
            std::future::pending::<()>().await;
            return;
        };
        while let Some(Ok(_)) = events.next().await {
            // The rest of the burst, then one change.
            let gather = tokio::time::sleep(FOLDER_QUIET);
            tokio::pin!(gather);
            loop {
                tokio::select! {
                    () = &mut gather => break,
                    e = events.next() => if !matches!(e, Some(Ok(_))) { break },
                }
            }
            if out.send(()).await.is_err() {
                return;
            }
        }
        std::future::pending::<()>().await;
    })
}

/// Drives coming and going (udisks), while something shows them.
pub fn drives() -> Subscription<()> {
    Subscription::run(|| forever("drives", crate::services::disks::changed))
}

pub fn lua() -> Subscription<crate::lua::Event> {
    Subscription::run(|| forever("lua", crate::lua::stream))
}

/// Live levels for the Sound page: output, microphone, and `apps` (their streams' node ids).
pub fn meters(apps: Vec<u32>) -> Subscription<crate::services::meters::Meters> {
    Subscription::run_with(apps, |a: &Vec<u32>| {
        let a = a.clone();
        forever("meters", move || crate::services::meters::stream(a.clone()))
    })
}

pub fn level() -> Subscription<crate::services::level::Bands> {
    Subscription::run(|| forever("level", crate::services::level::stream))
}

/// One message when the wall clock reaches `at` (ms since 1970; then nothing): a timer's end
/// or an alarm, right after a sleep too (`clock::wall_at`).
pub fn wall_at(at: u64) -> Subscription<()> {
    Subscription::run_with(at, |at: &u64| clock::wall_at(*at))
}

/// A message each time a whole second passes counted from `phase` (ms past a wall-clock
/// second): a running timer's or stopwatch's figures change exactly then, and only while this
/// is asked for.
pub fn ticks(phase: u64) -> Subscription<()> {
    use futures::SinkExt;
    Subscription::run_with(phase, |phase: &u64| {
        let phase = *phase;
        crate::services::stream::channel(1, async move |mut out| {
            loop {
                let now = crate::clocks::now_ms();
                let wait = 1000 - (now + 1000 - phase % 1000) % 1000;
                // A couple of ms past it, so the figure read then has already changed.
                tokio::time::sleep(std::time::Duration::from_millis(wait + 2)).await;
                if out.send(()).await.is_err() {
                    return;
                }
            }
        })
    })
}

/// One message at `at` (then nothing): a deadline, instead of polling for it.
pub fn at(at: std::time::Instant) -> Subscription<std::time::Instant> {
    Subscription::run_with(at, |at: &std::time::Instant| {
        let at = *at;
        futures::stream::once(async move {
            tokio::time::sleep_until(at.into()).await;
            at
        })
    })
}

/// The session locked (true) or unlocked, as the compositor says (hyprland-lock-notify-v1, on
/// a Wayland connection of its own: `services::idle_notify`), for the live wallpaper's pause.
/// Sleep, wake and the lid, for the scripts' `session` event (`logind::changes`).
pub fn session_changes() -> Subscription<crate::services::logind::Change> {
    Subscription::run(|| forever("session", crate::services::logind::changes))
}
pub fn locked() -> Subscription<bool> {
    Subscription::run(|| forever("lock-state", lock_state))
}

fn lock_state() -> impl futures::Stream<Item = bool> {
    use futures::SinkExt;
    crate::services::stream::channel(4, async |mut out| {
        let Ok((timers, mut rx)) = crate::services::idle_notify::Timers::connect() else {
            return;
        };
        if !timers.lock_notify {
            // Nothing will say: the frame callbacks stopping is the pause then.
            std::future::pending::<()>().await;
        }
        while let Some(e) = rx.recv().await {
            match e {
                crate::services::idle_notify::Event::Locked(l) => {
                    if out.send(l).await.is_err() {
                        break;
                    }
                }
                crate::services::idle_notify::Event::Closed => break,
                _ => {}
            }
        }
        drop(timers);
    })
}

/// What the live wallpaper's threads tell (`app::live::event_stream`), always listened to (a
/// channel: nothing runs while nothing is sent).
pub fn live_events() -> Subscription<crate::app::live::Msg> {
    Subscription::run(crate::app::live::event_stream)
}

/// A shader wallpaper's file saved (its folder watched, as config.toml's: editors replace
/// files), so it is compiled again.
pub fn shader_saved(path: std::path::PathBuf) -> Subscription<()> {
    Subscription::run_with(path, |p: &std::path::PathBuf| {
        let p = p.clone();
        forever("shader-file", move || shader_stream(p.clone()))
    })
}

fn shader_stream(path: std::path::PathBuf) -> impl futures::Stream<Item = ()> {
    use futures::{SinkExt, StreamExt};
    crate::services::stream::channel(4, async move |mut out| {
        let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
            std::future::pending::<()>().await;
            return;
        };
        let Ok(ino) = inotify::Inotify::init() else {
            return;
        };
        let mask = inotify::WatchMask::CLOSE_WRITE | inotify::WatchMask::MOVED_TO;
        if ino.watches().add(dir, mask).is_err() {
            std::future::pending::<()>().await;
            return;
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 1024]) else {
            return;
        };
        while let Some(Ok(e)) = events.next().await {
            if e.name.as_deref() == Some(name) && out.send(()).await.is_err() {
                break;
            }
        }
    })
}
