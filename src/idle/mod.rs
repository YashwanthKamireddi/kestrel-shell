//! `kestrel idle`: the idle manager, a process of its own (kestrel-idle.service, docs/IDLE.md),
//! and the only one. What it does after a while without input (config.toml `[idle]`): dim,
//! lock, screens off, suspend; it locks before the computer sleeps and holds the sleep until the
//! lock shows; apps keep the screen on through org.freedesktop.ScreenSaver, Wayland idle
//! inhibitors (the compositor honours them) or logind idle inhibitors; Caffeine is its own.
//!
//! Apart from the shell, as the lock trigger must never die with it: COSMIC runs cosmic-idle as a
//! process of its own, KDE keeps idle in PowerDevil outside plasmashell. The decisions are pure
//! (`machine`); this file feeds them and carries them out:
//! - the compositor: idle timers and lock state (`services::idle_notify`), screens off and on
//!   (Hyprland's `dpms` dispatcher);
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

/// Exit status when another idle manager runs or holds org.freedesktop.ScreenSaver:
/// kestrel-idle.service does not restart on it (`RestartPreventExitStatus=`), so two idle
/// managers never lock and suspend side by side.
const OTHER_MANAGER: i32 = 3;

/// The lock screen's transient unit.
const LOCK_UNIT: &str = "kestrel-lock.service";

/// The dim: this share of the brightness (KDE's 30 %, `dimdisplay.cpp`), set at once, as
/// undimming is: no transitions of any kind (an order 2026-12-14; it was ramped down in 12
/// steps over 0.6 s).
const DIM: f32 = 0.3;

/// How long a brightness call to logind may take before it is given up (it is logged).
const BRIGHTNESS_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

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

async fn status() -> anyhow::Result<()> {
    let c = dbus::session().await?;
    let text: String = dbus::proxy(
        &c,
        services::idle::BUS,
        services::idle::OBJECT,
        services::idle::IFACE,
    )
    .await?
    .call("Status", &())
    .await
    .map_err(not_running)?;
    print!("{text}");
    Ok(())
}

async fn inhibit(how: &str) -> anyhow::Result<()> {
    use services::idle::{BUS, IFACE, OBJECT};
    let c = dbus::session().await?;
    let now: bool = dbus::get(&c, BUS, OBJECT, IFACE, "Caffeine")
        .await
        .map_err(not_running)?;
    let on = match how {
        "on" => true,
        "off" => false,
        "toggle" => !now,
        other => anyhow::bail!("inhibit {other}: on, off or toggle"),
    };
    services::idle::set_caffeine(on)
        .await
        .map_err(not_running)?;
    println!("caffeine {}", if on { "on" } else { "off" });
    Ok(())
}

/// A failed call to kestrel idle, said plainly when it is because it is not running.
fn not_running(e: zbus::Error) -> anyhow::Error {
    if dbus::absent(&e) {
        anyhow::anyhow!("kestrel idle is not running (systemctl --user start kestrel-idle)")
    } else {
        anyhow::anyhow!("kestrel idle did not answer: {e}")
    }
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
    shared: screensaver::Shared,
    sys: zbus::Connection,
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

    /// Who keeps the screen on now, (app, why): apps through org.freedesktop.ScreenSaver, then
    /// programs holding a logind idle block inhibitor (asked of logind now: it signals only
    /// when the kinds blocked change, not each inhibitor). Caffeine is not listed (its switch
    /// says it). For Caffeine's page, as KDE's battery applet lists what blocks sleep.
    async fn holders(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .shared
            .table
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .list()
            .iter()
            .map(|i| (i.app.clone(), i.reason.clone()))
            .collect();
        out.extend(logind::idle_blockers(&self.sys).await);
        out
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
    // Never two idle managers: a hypridle running in this session would lock and suspend too.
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
                shared: shared.clone(),
                sys: sys.clone(),
            },
        )
        .await?;
    for name in [screensaver::NAME, services::idle::BUS] {
        let r = ses
            .request_name_with_flags(name, zbus::fdo::RequestNameFlags::DoNotQueue.into())
            .await;
        if !matches!(r, Ok(zbus::fdo::RequestNameReply::PrimaryOwner)) {
            log::error!("{name} is held by another program: stop it first (docs/IDLE.md)");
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
    // systemd's watchdog (kestrel-idle.service), pinged from this loop: a loop stuck in an
    // action stops it, and systemd starts the idle manager again.
    let mut beat = crate::watchdog::ticks();
    loop {
        let input = tokio::select! {
            () = crate::watchdog::beat(&mut beat) => {
                crate::watchdog::notify("WATCHDOG=1");
                continue;
            }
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
            // The watch failing or ending ends the daemon (systemd starts it again, watching
            // afresh): before, it stopped following quietly, and Settings' idle times were
            // written but never applied until a restart (QA 2026-12-05).
            c = configs.next() => match c {
                Some(Ok(c)) => {
                    config = c;
                    Input::Policy(policy(&c))
                }
                Some(Err(e)) => anyhow::bail!("config.toml is no longer followed: {e}"),
                None => anyhow::bail!("config.toml is no longer followed: its watch ended"),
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
                    // A refusal is logged by `dispatch`: the idle manager has no screen of its
                    // own to say it on, and the next idle or wake asks again.
                    let _ = services::compositor::run(services::compositor::Action::Screens(false))
                        .await;
                }
                Action::ScreenOn => {
                    let _ = services::compositor::run(services::compositor::Action::Screens(true))
                        .await;
                }
                Action::AskLock => self.ask_lock().await,
                Action::StartLock => start_lock().await,
                Action::Suspend => {
                    log::info!("suspending");
                    // Not awaited here: logind answers while it waits on the delay locks,
                    // and this loop must be free to see PrepareForSleep and let ours go.
                    // A refusal is said, as the lock's failures are (never only logged).
                    tokio::spawn(async {
                        if let Err(why) = logind::run(logind::Action::Suspend).await {
                            services::notifications::tell("kestrel", "Didn’t sleep", &why).await;
                        }
                    });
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
    /// screen). The screen is never left unlocked (a call, 2026-12-05): logind not answering
    /// is an error said in a notification, and the lock screen is started all the same.
    async fn ask_lock(&self) {
        if let Err(e) = logind::lock_session(&self.sys, &self.session).await {
            let why = format!("logind did not take the lock ({e}); locked directly");
            log::error!("{why}");
            services::notifications::tell("kestrel", "Locking went wrong", &why).await;
            start_lock().await;
        }
    }
}

/// Starts `kestrel lock` as a transient unit of its own, with this session's display (it
/// refuses a second copy by itself, and systemd refuses the unit while one runs).
async fn start_lock() {
    // The standby lock screen, prepared, locks at once (`lock::wake_standby`); a lock screen
    // of its own only when none answers in time.
    let woke = tokio::task::spawn_blocking(|| crate::lock::wake_standby(crate::lock::WAKE_WITHIN))
        .await
        .unwrap_or(false);
    if woke {
        log::info!("locked by the standby lock screen");
        return;
    }
    // The standby did not answer: an error, said, and the lock screen started fresh as a unit
    // of its own, so the screen is never left unlocked (a call, 2026-12-05).
    let why = "the prepared lock screen did not answer; a new one was started".to_string();
    log::error!("{why}");
    services::notifications::tell("kestrel", "Locking went wrong", &why).await;
    let exe = match std::env::current_exe() {
        // After an update the running binary reads "… (deleted)": the new one is there.
        Ok(p) => {
            let s = p.to_string_lossy();
            s.strip_suffix(" (deleted)").unwrap_or(&s).to_string()
        }
        Err(e) => {
            let why = format!("kestrel's own path is unknown ({e}): the lock screen can't start");
            log::error!("{why}");
            services::notifications::tell("kestrel", "The screen did not lock", &why).await;
            return;
        }
    };
    let env: Vec<String> = [
        "WAYLAND_DISPLAY",
        "HYPRLAND_INSTANCE_SIGNATURE",
        "XDG_RUNTIME_DIR",
    ]
    .into_iter()
    .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}")))
    .collect();
    log::info!("starting the lock screen");
    match services::systemd::run_watched_unit(
        LOCK_UNIT,
        "kestrel lock screen",
        &[&exe, "lock"],
        &env,
    )
    .await
    {
        Ok(()) => {}
        Err(e) if services::systemd::unit_exists(&e) => {
            log::info!("the lock screen is already running");
        }
        Err(e) => {
            let why = format!("systemd refused the lock screen ({LOCK_UNIT}: {e})");
            log::error!("{why}");
            services::notifications::tell("kestrel", "The screen did not lock", &why).await;
        }
    }
}

/// The backlight dimmed before the lock, and put back.
#[derive(Default)]
struct Dimmer {
    /// The brightness before the dim, while dimmed.
    saved: Option<f32>,
    /// The dim's call to logind, on its own task: the loop never waits on it (a slow or stuck
    /// bus would hold the lock timer behind it, as the awaited call did after the ramp went).
    call: Option<tokio::task::JoinHandle<()>>,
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
        self.call = Some(tokio::spawn(set_within(from * DIM)));
    }

    async fn undim(&mut self) {
        // A dim still under way never lands after the brightness is put back.
        if let Some(c) = self.call.take() {
            c.abort();
        }
        if let Some(b) = self.saved.take() {
            set_within(b).await;
        }
    }
}

/// The backlight set through logind, given up after `BRIGHTNESS_WAIT`. A failure is logged by
/// `set_brightness`: the idle manager has no screen of its own to say it on.
async fn set_within(v: f32) {
    if tokio::time::timeout(BRIGHTNESS_WAIT, services::power::set_brightness(v))
        .await
        .is_err()
    {
        log::warn!("brightness: logind did not answer within {BRIGHTNESS_WAIT:?}");
    }
}

/// config.toml's `[idle]` each time it changes (the folder watched: editors replace files), or
/// why it can no longer be followed (the last item then).
fn config_changes(
    first: crate::config::IdleConfig,
) -> impl futures::Stream<Item = Result<crate::config::IdleConfig, String>> {
    use futures::SinkExt;
    services::stream::channel(4, async move |mut out| {
        let watched = async {
            let path = crate::config::path();
            let dir = path
                .parent()
                .map(std::path::Path::to_path_buf)
                .ok_or_else(|| format!("{} has no folder", path.display()))?;
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            let ino = inotify::Inotify::init().map_err(|e| format!("inotify: {e}"))?;
            let mask = inotify::WatchMask::CLOSE_WRITE
                | inotify::WatchMask::MOVED_TO
                | inotify::WatchMask::CREATE
                | inotify::WatchMask::DELETE;
            ino.watches()
                .add(&dir, mask)
                .map_err(|e| format!("watching {}: {e}", dir.display()))?;
            ino.into_event_stream([0u8; 4096])
                .map_err(|e| format!("inotify: {e}"))
        };
        let mut events = match watched.await {
            Ok(events) => events,
            Err(e) => {
                let _ = out.send(Err(e)).await;
                return;
            }
        };
        let mut last = first;
        loop {
            let e = match events.next().await {
                Some(Ok(e)) => e,
                Some(Err(e)) => {
                    let _ = out.send(Err(format!("inotify: {e}"))).await;
                    return;
                }
                None => {
                    let _ = out.send(Err("inotify's events ended".into())).await;
                    return;
                }
            };
            if e.name.as_deref().and_then(|n| n.to_str()) != Some("config.toml") {
                continue;
            }
            // An editor's save is several events; let it finish.
            tokio::time::sleep(std::time::Duration::from_millis(120)).await;
            match crate::config::read() {
                Ok(r) => {
                    for m in &r.mistakes {
                        log::warn!("{m}; that key keeps its last good value");
                    }
                    if r.config.idle != last {
                        last = r.config.idle;
                        log::info!("[idle] changed");
                        if out.send(Ok(last)).await.is_err() {
                            return;
                        }
                    }
                }
                // The running settings stay (the shell reports the mistake).
                Err(e) => log::warn!("{e}"),
            }
        }
    })
}

// Settings' idle rows and "Lock when the laptop sleeps" are generated from config.toml's
// `[idle]` (panels/settings/schema.rs); kestrel idle watches the file and applies a change at once.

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
    fn the_defaults_lock_at_30_screens_off_at_45_suspend_at_90() {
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
