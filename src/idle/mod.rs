//! `kestrel idle`: the idle manager, a process of its own (kestrel-idle.service, docs/IDLE.md),
//! replacing hypridle. What it does after a while without input (config.toml `[idle]`): dim,
//! lock, screens off, suspend; it locks before the computer sleeps and holds the sleep until the
//! lock shows; apps keep the screen on through org.freedesktop.ScreenSaver, Wayland idle
//! inhibitors (the compositor honours them) or logind idle inhibitors; Caffeine is its own.
//!
//! Apart from the shell, as the lock trigger must never die with it: COSMIC runs cosmic-idle as a
//! process of its own, KDE keeps idle in PowerDevil outside plasmashell. The decisions are pure
//! (`machine`); this file feeds them and carries them out:
//! - the compositor: idle timers and lock state (`services::idle_notify`), screens off and on
//!   (Hyprland's `dpms` dispatcher, as hypridle.conf does);
//! - logind (system bus): the session's `Lock` / `Unlock`, `PrepareForSleep`, idle block
//!   inhibitors, the sleep delay lock, `LockedHint`, suspend;
//! - UPower: on battery or not (`services::power`);
//! - the session bus: org.freedesktop.ScreenSaver (`services::screensaver`) and its own
//!   dev.kestrel.Idle (Caffeine, status), which the shell and `kestrel idle status | inhibit` use;
//! - config.toml, watched: a change applies at once.
//!
//! The lock screen runs as a transient unit of its own (kestrel-lock.service), never as this
//! process's child: a restart of this unit kills its children, and a lock screen killed while
//! locked leaves the session locked with nothing to type into.

pub mod machine;

use crate::services::{self, dbus, idle_notify, logind, screensaver};
use futures::StreamExt;
use machine::{Action, Input, Machine, Policy, Source, Times};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use zbus::object_server::SignalEmitter;

/// Exit status when another idle manager holds org.freedesktop.ScreenSaver (hypridle):
/// kestrel-idle.service does not restart on it (`RestartPreventExitStatus=`), so two idle
/// managers never lock and suspend side by side.
const OTHER_MANAGER: i32 = 3;

/// The lock screen's transient unit.
const LOCK_UNIT: &str = "kestrel-lock.service";

/// The dim: this share of the brightness (KDE's 30 %, `dimdisplay.cpp`), reached in `DIM_STEPS`
/// steps `DIM_STEP` apart, so it reads as a warning rather than a cut. Undimming is at once.
const DIM: f32 = 0.3;
const DIM_STEPS: u32 = 12;
const DIM_STEP: std::time::Duration = std::time::Duration::from_millis(50);

/// config.toml's `[idle]` as the machine's policy.
pub fn policy(c: &crate::config::IdleConfig) -> Policy {
    let on = |s: u32| (s > 0).then_some(s);
    let plugged_in = Times {
        lock: on(c.lock),
        screen_off: on(c.screen_off),
        suspend: on(c.suspend),
        dim: on(c.dim),
    };
    let b = &c.on_battery;
    let on_battery = Times {
        lock: b.lock.map_or(plugged_in.lock, on),
        screen_off: b.screen_off.map_or(plugged_in.screen_off, on),
        suspend: b.suspend.map_or(plugged_in.suspend, on),
        dim: b.dim.map_or(plugged_in.dim, on),
    };
    Policy {
        plugged_in,
        on_battery,
        lock_before_sleep: c.lock_before_sleep,
    }
}

/// `kestrel idle [status | inhibit [on|off|toggle]]`.
pub fn main(args: &[String]) -> anyhow::Result<()> {
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?;
    match args.first().map(String::as_str) {
        None => rt.block_on(daemon()),
        Some("status") => rt.block_on(status()),
        Some("inhibit") => rt.block_on(inhibit(args.get(1).map_or("toggle", String::as_str))),
        Some(_) => {
            eprintln!(
                "kestrel idle                          run the idle manager (kestrel-idle.service)"
            );
            eprintln!(
                "kestrel idle status                   what it is doing and what holds idle off"
            );
            eprintln!("kestrel idle inhibit [on|off|toggle]  Caffeine: keep the screen on");
            std::process::exit(2);
        }
    }
}

// --- The CLI ---------------------------------------------------------------------------------------

async fn client() -> anyhow::Result<zbus::Connection> {
    if !services::idle::kestrel_in_charge().await {
        eprintln!("kestrel idle is not running (the idle manager is hypridle, or none)");
        std::process::exit(1);
    }
    Ok(dbus::session().await?)
}

async fn status() -> anyhow::Result<()> {
    let c = client().await?;
    let text: String = dbus::proxy(
        &c,
        services::idle::BUS,
        services::idle::OBJECT,
        services::idle::IFACE,
    )
    .await?
    .call("Status", &())
    .await?;
    print!("{text}");
    Ok(())
}

async fn inhibit(how: &str) -> anyhow::Result<()> {
    use services::idle::{BUS, IFACE, OBJECT};
    let c = client().await?;
    let now: bool = dbus::get(&c, BUS, OBJECT, IFACE, "Caffeine").await?;
    let on = match how {
        "on" => true,
        "off" => false,
        "toggle" => !now,
        other => anyhow::bail!("inhibit {other}: on, off or toggle"),
    };
    services::idle::set_caffeine(on).await?;
    println!("caffeine {}", if on { "on" } else { "off" });
    Ok(())
}

// --- dev.kestrel.Idle ------------------------------------------------------------------------------

/// Where Caffeine is kept across restarts and logins (a file there: on).
fn caffeine_file() -> std::path::PathBuf {
    crate::config::state_dir().join("caffeine")
}

struct Api {
    caffeine: Arc<AtomicBool>,
    tx: tokio::sync::mpsc::UnboundedSender<Input>,
    status: Arc<Mutex<String>>,
}

#[zbus::interface(name = "dev.kestrel.Idle")]
impl Api {
    async fn set_caffeine(&self, on: bool, #[zbus(signal_emitter)] e: SignalEmitter<'_>) {
        if self.caffeine.swap(on, Ordering::Relaxed) == on {
            return;
        }
        let f = caffeine_file();
        let kept = if on {
            f.parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::write(&f, b""))
        } else {
            std::fs::remove_file(&f).or_else(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    Ok(())
                } else {
                    Err(e)
                }
            })
        };
        if let Err(err) = kept {
            log::warn!("caffeine: {}: {err}", f.display());
        }
        log::info!("caffeine {}", if on { "on" } else { "off" });
        let _ = self.tx.send(Input::Inhibited(Source::Caffeine, on));
        let _ = self.caffeine_changed(&e).await;
    }

    #[zbus(property)]
    fn caffeine(&self) -> bool {
        self.caffeine.load(Ordering::Relaxed)
    }

    /// What `kestrel idle status` prints.
    fn status(&self) -> String {
        self.status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone()
    }
}

// --- The process -----------------------------------------------------------------------------------

async fn daemon() -> anyhow::Result<()> {
    // Never two idle managers: hypridle in this session (it would lock and suspend too).
    if !services::session::processes("hypridle").is_empty() {
        log::error!("hypridle is running in this session: stop it first (docs/IDLE.md)");
        std::process::exit(OTHER_MANAGER);
    }
    // The compositor first: nothing works without its timers.
    let (timers, mut wl) = idle_notify::Timers::connect()?;
    if !timers.lock_notify {
        log::warn!(
            "the compositor has no hyprland-lock-notify-v1: sleep waits logind's whole delay before a lock"
        );
    }
    // Locked already (a restart while locked): the protocol said so on connecting.
    let mut locked = false;
    while let Ok(e) = wl.try_recv() {
        match e {
            idle_notify::Event::Locked(l) => locked = l,
            idle_notify::Event::Closed => anyhow::bail!("the compositor closed the connection"),
            _ => {}
        }
    }
    let sys = dbus::connect(dbus::Bus::System).await?;
    let session = logind::session_path(&sys).await?;
    log::info!("session {}", session.as_str());
    let config = crate::config::load().idle;

    // The session bus: both services served, then the names taken (ScreenSaver first: it is
    // the one another idle manager holds). Taking dev.kestrel.Idle is what tells systemd this
    // unit is ready (Type=dbus).
    let (ss_tx, mut ss_rx) = tokio::sync::mpsc::unbounded_channel();
    let shared = screensaver::Shared::new(ss_tx);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let caffeine = caffeine_file().exists();
    let status = Arc::new(Mutex::new(String::new()));
    let ses = dbus::connect(dbus::Bus::Session).await?;
    screensaver::serve(&ses, &shared).await?;
    ses.object_server()
        .at(
            services::idle::OBJECT,
            Api {
                caffeine: Arc::new(AtomicBool::new(caffeine)),
                tx: tx.clone(),
                status: status.clone(),
            },
        )
        .await?;
    for name in [screensaver::NAME, services::idle::BUS] {
        let r = ses
            .request_name_with_flags(name, zbus::fdo::RequestNameFlags::DoNotQueue.into())
            .await;
        if !matches!(r, Ok(zbus::fdo::RequestNameReply::PrimaryOwner)) {
            log::error!(
                "{name} is held by another program (hypridle?): stop it first (docs/IDLE.md)"
            );
            std::process::exit(OTHER_MANAGER);
        }
    }
    log::info!("idle manager running");

    let mut m = Machine::new(policy(&config), false, locked);
    let mut run = Run {
        timers,
        sys: sys.clone(),
        session: session.to_string(),
        ses: ses.clone(),
        shared: shared.clone(),
        sleep: None,
        dim: Dimmer::default(),
    };
    run.act(m.start()).await;
    if caffeine {
        run.act(m.handle(Input::Inhibited(Source::Caffeine, true)))
            .await;
    }
    *status
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = status_text(&m, &shared, &config);

    let owners = {
        let (ses, shared) = (ses.clone(), shared.clone());
        async move { screensaver::follow_owners(&ses, &shared).await }
    };
    let mut owners = std::pin::pin!(owners);
    let mut logind = std::pin::pin!(logind::events(sys.clone(), session.clone()));
    let mut power = std::pin::pin!(services::stream::forever("power", services::power::stream));
    let mut configs = std::pin::pin!(config_changes(config));
    let mut config = config;
    loop {
        let input = tokio::select! {
            e = wl.recv() => match e {
                Some(idle_notify::Event::Idled(id)) => Input::Idled(id),
                Some(idle_notify::Event::Resumed(id)) => Input::Resumed(id),
                Some(idle_notify::Event::Locked(l)) => Input::Locked(l),
                Some(idle_notify::Event::Closed) | None => {
                    anyhow::bail!("the compositor closed the connection");
                }
            },
            e = logind.next() => match e {
                Some(logind::Event::Lock) => Input::LockAsked,
                Some(logind::Event::Unlock) => {
                    // Only a password ends the lock screen (docs/IDLE.md, not done).
                    log::info!("logind asked to unlock; the lock screen ends only with the password");
                    continue;
                }
                Some(logind::Event::PrepareForSleep(s)) => {
                    log::info!("{}", if s { "going to sleep" } else { "woke up" });
                    Input::Sleep(s)
                }
                Some(logind::Event::IdleInhibited(on)) => Input::Inhibited(Source::Logind, on),
                None => anyhow::bail!("logind's connection closed"),
            },
            e = ss_rx.recv() => match e {
                Some(screensaver::Event::Inhibited(on)) => Input::Inhibited(Source::ScreenSaver, on),
                Some(screensaver::Event::Activity) => Input::Activity,
                Some(screensaver::Event::Lock) => {
                    run.ask_lock().await;
                    continue;
                }
                None => anyhow::bail!("the screensaver service stopped"),
            },
            Some(i) = rx.recv() => i,
            Some(p) = power.next() => Input::OnBattery(p.on_battery),
            Some(c) = configs.next() => {
                config = c;
                Input::Policy(policy(&c))
            },
            r = &mut owners => anyhow::bail!("the session bus closed ({r:?})"),
        };
        let actions = m.handle(input);
        run.act(actions).await;
        *status
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = status_text(&m, &shared, &config);
    }
}

/// Carries out the machine's actions.
struct Run {
    timers: idle_notify::Timers,
    sys: zbus::Connection,
    session: String,
    ses: zbus::Connection,
    shared: screensaver::Shared,
    /// logind's sleep delay lock, while held.
    sleep: Option<std::os::fd::OwnedFd>,
    dim: Dimmer,
}

impl Run {
    async fn act(&mut self, actions: Vec<Action>) {
        for a in actions {
            log::debug!("{a:?}");
            match a {
                Action::Arm { id, ms, .. } => self.timers.arm(id, ms),
                Action::Disarm { id, .. } => self.timers.disarm(id),
                Action::Dim => self.dim.dim(),
                Action::Undim => self.dim.undim().await,
                Action::ScreenOff => {
                    log::info!("screens off");
                    services::hyprland::dispatch("hl.dsp.dpms({ action = \"disable\" })".into())
                        .await;
                }
                Action::ScreenOn => {
                    services::hyprland::dispatch("hl.dsp.dpms({ action = \"enable\" })".into())
                        .await;
                }
                Action::AskLock => self.ask_lock().await,
                Action::StartLock => start_lock().await,
                Action::Suspend => {
                    log::info!("suspending");
                    // Not awaited here: logind answers while it waits on the delay locks,
                    // and this loop must be free to see PrepareForSleep and let ours go.
                    tokio::spawn(logind::run(logind::Action::Suspend));
                }
                Action::HoldSleep => match logind::hold_sleep(
                    &self.sys,
                    "kestrel locks the screen before the computer sleeps",
                )
                .await
                {
                    Ok(fd) => self.sleep = Some(fd),
                    Err(e) => log::warn!("sleep delay lock: {e}"),
                },
                Action::ReleaseSleep => self.sleep = None,
                Action::Locked(l) => {
                    log::info!("session {}", if l { "locked" } else { "unlocked" });
                    if let Err(e) = logind::set_locked_hint(&self.sys, &self.session, l).await {
                        log::warn!("locked hint: {e}");
                    }
                    screensaver::set_locked(&self.ses, &self.shared, l).await;
                }
            }
        }
    }

    /// Locks through logind (every lock takes that one path: its `Lock` signal starts the lock
    /// screen); started directly if logind cannot be asked.
    async fn ask_lock(&self) {
        if let Err(e) = logind::lock_session(&self.sys, &self.session).await {
            log::warn!("logind lock: {e}; starting the lock screen directly");
            start_lock().await;
        }
    }
}

/// Starts `kestrel lock` as a transient unit of its own, with this session's display (it
/// refuses a second copy by itself, and systemd refuses the unit while one runs).
async fn start_lock() {
    let exe = std::env::current_exe()
        .ok()
        .map(|p| {
            // After an update the running binary reads "… (deleted)": the new one is there.
            let s = p.to_string_lossy();
            s.strip_suffix(" (deleted)").unwrap_or(&s).to_string()
        })
        .unwrap_or_else(|| "/usr/bin/kestrel".into());
    let env: Vec<String> = [
        "WAYLAND_DISPLAY",
        "HYPRLAND_INSTANCE_SIGNATURE",
        "XDG_RUNTIME_DIR",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}")))
    .collect();
    log::info!("starting the lock screen");
    match services::systemd::run_unit(
        LOCK_UNIT,
        "kestrel lock screen",
        &[&exe, "lock"],
        "no",
        &env,
    )
    .await
    {
        Ok(()) => {}
        Err(e) if services::systemd::unit_exists(&e) => {
            log::info!("the lock screen is already running");
        }
        Err(e) => {
            // The screen must lock: without systemd's help, as this process's child.
            log::error!("{LOCK_UNIT}: {e}; starting the lock screen as a child");
            match tokio::process::Command::new(&exe).arg("lock").spawn() {
                Ok(mut child) => {
                    tokio::spawn(async move {
                        let _ = child.wait().await;
                    });
                }
                Err(e) => log::error!("kestrel lock: {e}"),
            }
        }
    }
}

/// The backlight dimmed before the lock, and put back.
#[derive(Default)]
struct Dimmer {
    /// The brightness before the dim, while dimmed.
    saved: Option<f32>,
    ramp: Option<tokio::task::JoinHandle<()>>,
}

impl Dimmer {
    fn dim(&mut self) {
        if self.saved.is_some() {
            return;
        }
        // No backlight (a desktop's monitor): nothing to dim.
        let Some(from) = services::power::brightness() else {
            return;
        };
        self.saved = Some(from);
        let to = from * DIM;
        self.ramp = Some(tokio::spawn(async move {
            for i in 1..=DIM_STEPS {
                let v = from + (to - from) * i as f32 / DIM_STEPS as f32;
                services::power::set_brightness(v).await;
                tokio::time::sleep(DIM_STEP).await;
            }
        }));
    }

    async fn undim(&mut self) {
        if let Some(r) = self.ramp.take() {
            r.abort();
        }
        if let Some(b) = self.saved.take() {
            services::power::set_brightness(b).await;
        }
    }
}

/// config.toml's `[idle]` each time it changes (the folder watched: editors replace files).
fn config_changes(
    first: crate::config::IdleConfig,
) -> impl futures::Stream<Item = crate::config::IdleConfig> {
    use futures::SinkExt;
    services::stream::channel(4, async move |mut out| {
        let Some(dir) = crate::config::path()
            .parent()
            .map(std::path::Path::to_path_buf)
        else {
            return;
        };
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
            std::future::pending::<()>().await;
        }
        let Ok(mut events) = ino.into_event_stream([0u8; 4096]) else {
            return;
        };
        let mut last = first;
        while let Some(Ok(e)) = events.next().await {
            if e.name.as_deref().and_then(|n| n.to_str()) != Some("config.toml") {
                continue;
            }
            // An editor's save is several events; let it finish.
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            match crate::config::read() {
                Ok(c) if c.idle != last => {
                    last = c.idle;
                    log::info!("[idle] changed");
                    if out.send(last).await.is_err() {
                        return;
                    }
                }
                Ok(_) => {}
                // The running settings stay (the shell reports the mistake).
                Err(e) => log::warn!("{e}"),
            }
        }
    })
}

// --- For Settings (in the shell) ---------------------------------------------------------------
//
// Settings' idle rows and "Lock when the laptop sleeps" change whichever idle manager runs:
// config.toml's `[idle]` for kestrel idle (it applies a change at once), hypridle.conf for
// hypridle (`services::idle`, then hypridle started again). Restarting hypridle while kestrel
// idle runs would put two idle managers side by side.

/// Settings' idle times (plugged in; `[idle.on_battery]` is set in the file): each step's
/// seconds, None when off. `ours`: kestrel idle is in charge.
pub fn settings_times(ours: bool) -> Vec<(services::idle::Step, Option<u64>)> {
    use services::idle::Step;
    if !ours {
        return services::idle::read();
    }
    let c = crate::config::load().idle;
    let on = |s: u32| (s > 0).then_some(u64::from(s));
    vec![
        (Step::Lock, on(c.lock)),
        (Step::ScreenOff, on(c.screen_off)),
        (Step::Suspend, on(c.suspend)),
    ]
}

/// Whether the session locks before sleep, as the idle manager in charge has it.
pub fn settings_lock_on_sleep(ours: bool) -> Option<bool> {
    if ours {
        Some(crate::config::load().idle.lock_before_sleep)
    } else {
        services::idle::lock_on_sleep()
    }
}

/// Sets one idle time (seconds) in the idle manager in charge.
pub async fn settings_set_time(step: services::idle::Step, secs: u64) -> Result<(), String> {
    use services::idle::Step;
    if services::idle::kestrel_in_charge().await {
        let key = match step {
            Step::Lock => "lock",
            Step::ScreenOff => "screen_off",
            Step::Suspend => "suspend",
        };
        let v = i64::try_from(secs).unwrap_or(i64::MAX);
        return crate::disk::change(move || {
            crate::config::set(&["idle"], key, toml_edit::value(v));
            Ok(())
        })
        .await;
    }
    hypridle_change(move || services::idle::set(step, secs)).await
}

/// Locks before sleep, or not, in the idle manager in charge.
pub async fn settings_set_lock_on_sleep(on: bool) -> Result<(), String> {
    if services::idle::kestrel_in_charge().await {
        return crate::disk::change(move || {
            crate::config::set(&["idle"], "lock_before_sleep", toml_edit::value(on));
            Ok(())
        })
        .await;
    }
    hypridle_change(move || services::idle::set_lock_on_sleep(on)).await
}

/// A change to hypridle.conf, by the disk writer (two made quickly are read and written in
/// turn), then hypridle started again to read it when the file changed.
async fn hypridle_change(
    job: impl FnOnce() -> Result<bool, String> + Send + 'static,
) -> Result<(), String> {
    if crate::disk::change(job).await? {
        services::idle::restart().await;
    }
    Ok(())
}

/// "30 min", "1 h 30 min".
fn minutes(secs: u32) -> String {
    let m = secs / 60;
    match (m / 60, m % 60, secs % 60) {
        (0, 0, s) => format!("{s} s"),
        (0, m, _) => format!("{m} min"),
        (h, 0, _) => format!("{h} h"),
        (h, m, _) => format!("{h} h {m} min"),
    }
}

/// What `kestrel idle status` prints.
fn status_text(
    m: &Machine,
    shared: &screensaver::Shared,
    config: &crate::config::IdleConfig,
) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    let yes = |b: bool| if b { "yes" } else { "no" };
    let _ = writeln!(s, "locked:            {}", yes(m.locked()));
    let _ = writeln!(
        s,
        "power:             {}",
        if m.on_battery() {
            "on battery"
        } else {
            "plugged in"
        }
    );
    let armed: Vec<String> = m
        .armed()
        .map(|(step, secs)| format!("{} at {}", step.name(), minutes(secs)))
        .collect();
    let _ = writeln!(
        s,
        "when idle:         {}",
        if armed.is_empty() {
            "nothing (held off)".into()
        } else {
            armed.join(", ")
        }
    );
    let _ = writeln!(s, "lock before sleep: {}", yes(config.lock_before_sleep));
    if m.dimmed() {
        let _ = writeln!(s, "screen:            dimmed");
    }
    if m.screen_off() {
        let _ = writeln!(s, "screens:           off");
    }
    let mut held: Vec<String> = Vec::new();
    for src in m.inhibited() {
        match src {
            Source::Caffeine => held.push("Caffeine".into()),
            Source::Logind => held.push("a logind idle inhibitor (systemd-inhibit --list)".into()),
            Source::ScreenSaver => {
                let t = shared
                    .table
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                held.extend(t.list().iter().map(|i| {
                    if i.reason.is_empty() {
                        i.app.clone()
                    } else {
                        format!("{} ({})", i.app, i.reason)
                    }
                }));
            }
        }
    }
    if !held.is_empty() {
        let _ = writeln!(s, "held off by:       {}", held.join(", "));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{IdleConfig, IdleOnBattery};

    #[test]
    fn the_defaults_are_his_hypridle_times() {
        let p = policy(&IdleConfig::default());
        assert_eq!(p.plugged_in.lock, Some(1800));
        assert_eq!(p.plugged_in.screen_off, Some(2700));
        assert_eq!(p.plugged_in.suspend, Some(5400));
        assert_eq!(p.plugged_in.dim, None);
        assert_eq!(p.on_battery, p.plugged_in);
        assert!(p.lock_before_sleep);
    }

    #[test]
    fn battery_times_replace_only_what_they_set_and_zero_is_never() {
        let c = IdleConfig {
            suspend: 0,
            on_battery: IdleOnBattery {
                lock: Some(600),
                screen_off: Some(0),
                ..IdleOnBattery::default()
            },
            ..IdleConfig::default()
        };
        let p = policy(&c);
        assert_eq!(p.plugged_in.suspend, None);
        assert_eq!(p.on_battery.lock, Some(600));
        assert_eq!(p.on_battery.screen_off, None);
        assert_eq!(p.on_battery.suspend, None);
    }

    #[test]
    fn the_idle_table_parses() {
        let c: crate::config::Config = toml::from_str(
            "[idle]\nlock = 900\ndim = 30\nlock_before_sleep = false\n[idle.on_battery]\nlock = 300\n",
        )
        .unwrap();
        assert_eq!(c.idle.lock, 900);
        assert_eq!(c.idle.screen_off, 2700);
        assert_eq!(c.idle.dim, 30);
        assert!(!c.idle.lock_before_sleep);
        assert_eq!(c.idle.on_battery.lock, Some(300));
    }

    #[test]
    fn times_read_short() {
        assert_eq!(minutes(1800), "30 min");
        assert_eq!(minutes(5400), "1 h 30 min");
        assert_eq!(minutes(3600), "1 h");
        assert_eq!(minutes(20), "20 s");
    }
}
