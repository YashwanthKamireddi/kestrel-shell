//! Battery (UPower) and power mode (power-profiles-daemon) on the system bus, and screen
//! brightness (sysfs to read, logind to write — no root, no helper).

use super::dbus;
use futures::{SinkExt, Stream, StreamExt};
use std::collections::HashMap;
use std::path::PathBuf;
use zbus::Connection;
use zbus::zvariant::OwnedValue;

mod lid;
mod light;
mod low;
mod top_up;
pub use lid::*;
pub use light::*;
pub use low::*;
pub use top_up::*;

const UPOWER: &str = "org.freedesktop.UPower";
const DISPLAY: &str = "/org/freedesktop/UPower/devices/DisplayDevice";
const DEVICE: &str = "org.freedesktop.UPower.Device";
const PPD: &str = "org.freedesktop.UPower.PowerProfiles";
const PPD_PATH: &str = "/org/freedesktop/UPower/PowerProfiles";

/// A power-profiles-daemon profile; in config.toml by the daemon's own name ("power-saver").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Profile {
    PowerSaver,
    #[default]
    Balanced,
    Performance,
}

impl Profile {
    fn from_str(s: &str) -> Self {
        match s {
            "power-saver" => Self::PowerSaver,
            "performance" => Self::Performance,
            _ => Self::Balanced,
        }
    }
    /// The daemon's name for it (config.toml's too).
    pub fn as_str(self) -> &'static str {
        match self {
            Self::PowerSaver => "power-saver",
            Self::Balanced => "balanced",
            Self::Performance => "performance",
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::PowerSaver => "Power saver",
            Self::Balanced => "Balanced",
            Self::Performance => "Performance",
        }
    }
    pub fn next(self) -> Self {
        match self {
            Self::PowerSaver => Self::Balanced,
            Self::Balanced => Self::Performance,
            Self::Performance => Self::PowerSaver,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub has_battery: bool,
    /// Running on battery (no charger).
    pub on_battery: bool,
    pub percent: f32,
    pub charging: bool,
    /// Plugged in and deliberately not charging (UPower's "pending charge": a charge limit or
    /// adaptive charging holding it). Not charging: no pulse, the bolt stays still.
    pub held: bool,
    pub full: bool,
    /// Seconds until empty (discharging) or full (charging); 0 when unknown.
    pub time_left: i64,
    pub profile: Option<Profile>,
    /// UPower's warning level for the battery: 1 none, 3 low, 4 critical, 5 action (it is
    /// about to act); from its own thresholds.
    pub warning: u32,
    /// The charge limit in force (stop at this percent), while topping up the one it goes
    /// back to; None without one, or where kestrel can't change charging.
    pub limit: Option<u8>,
    /// Charging to 100% once, over the limit, until the charger is next unplugged (`top_up`).
    pub top_up: bool,
    /// The last sleep on battery since the shell started (`Slept`), if any.
    pub slept: Option<Slept>,
}

/// One sleep on battery: when it ended, how long it lasted, the charge it cost and what woke
/// the machine meanwhile (Windows' SleepStudy: a session's drain and its "top offenders").
#[derive(Clone, Debug, PartialEq)]
pub struct Slept {
    /// When the machine woke.
    pub woke: std::time::SystemTime,
    pub asleep: std::time::Duration,
    /// The charge lost, in percent of a full battery.
    pub lost: f32,
    /// What signalled wake-up events meanwhile, the most first (`/sys/class/wakeup`: each
    /// source's `event_count` before and after), with how many; None where it can't be read.
    pub wakes: Option<Vec<(String, u64)>>,
}

impl Slept {
    /// The drain in percent an hour.
    pub fn per_hour(&self) -> f32 {
        let h = self.asleep.as_secs_f32() / 3600.0;
        if h > 0.0 { self.lost / h } else { 0.0 }
    }

    /// Whether it drained enough to be told on waking: SleepStudy's red line, 1 % an hour.
    pub fn heavy(&self) -> bool {
        self.per_hour() >= HEAVY_PER_HOUR
    }
}

/// SleepStudy colours a sleep red from 1 % an hour (yellow from 0.33 %).
pub const HEAVY_PER_HOUR: f32 = 1.0;

/// A sleep shorter than this is not measured: the battery's own reading moves in steps, and a
/// few minutes' sleep reads as a rate it never had.
const SLEEP_MEASURED_FROM: std::time::Duration = std::time::Duration::from_secs(10 * 60);

/// The battery's charge as the kernel has it now, with what each wake-up source has signalled.
/// Read from the kernel rather than UPower: UPower polls the battery, and its first value after
/// a resume can be the one from before the sleep (which read as no drain); the kernel's battery
/// driver reads the firmware again on resume and on each read.
struct Charge {
    at: std::time::SystemTime,
    /// Energy (µWh) or charge (µAh) now and when full, in the same unit.
    now: f64,
    full: f64,
    discharging: bool,
    wakes: Option<HashMap<String, u64>>,
}

/// `Charge` now; None without a battery or its figures. Blocking (sysfs).
fn charge() -> Option<Charge> {
    let dir = battery_dir()?;
    let num = |f: &str| -> Option<f64> {
        std::fs::read_to_string(dir.join(f))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let (now, full) = match (num("energy_now"), num("energy_full")) {
        (Some(n), Some(f)) => (n, f),
        _ => (num("charge_now")?, num("charge_full")?),
    };
    if full <= 0.0 {
        return None;
    }
    let status = std::fs::read_to_string(dir.join("status")).unwrap_or_default();
    Some(Charge {
        at: std::time::SystemTime::now(),
        now,
        full,
        discharging: status.trim() == "Discharging",
        wakes: wake_counts(),
    })
}

/// Each wake-up source's events so far, by its name (`/sys/class/wakeup/*/name`,
/// `event_count`); None when the folder can't be read.
fn wake_counts() -> Option<HashMap<String, u64>> {
    let mut all = HashMap::new();
    for e in std::fs::read_dir("/sys/class/wakeup").ok()?.flatten() {
        let p = e.path();
        let read = |f: &str| std::fs::read_to_string(p.join(f)).ok();
        let (Some(name), Some(n)) = (read("name"), read("event_count")) else {
            continue;
        };
        if let Ok(n) = n.trim().parse::<u64>() {
            *all.entry(name.trim().to_string()).or_insert(0) += n;
        }
    }
    Some(all)
}

/// A wake-up source's name in words where it is a known device (the ACPI ids of the lid, the
/// buttons, the charger, the battery, the embedded controller), else as the kernel names it.
fn wake_name(name: &str) -> String {
    let known = [
        ("PNP0C0D", "The lid"),
        ("PNP0C0C", "The power button"),
        ("PNP0C0E", "The sleep button"),
        ("ACPI0003", "The charger"),
        ("PNP0C0A", "The battery"),
        ("PNP0C09", "The embedded controller"),
        ("alarmtimer", "A timer"),
        ("rtc", "The clock"),
    ];
    known
        .iter()
        .find(|(id, _)| name.starts_with(id))
        .map_or_else(|| name.to_string(), |(_, words)| (*words).to_string())
}

/// The sleep between `before` and `after`: only one begun on battery, long enough to measure
/// (`SLEEP_MEASURED_FROM`), and not charged meanwhile.
fn slept(before: &Charge, after: &Charge) -> Option<Slept> {
    let asleep = after.at.duration_since(before.at).ok()?;
    if !before.discharging || asleep < SLEEP_MEASURED_FROM || after.now > before.now {
        return None;
    }
    let lost = ((before.now - after.now) / after.full * 100.0) as f32;
    let wakes = before
        .wakes
        .as_ref()
        .zip(after.wakes.as_ref())
        .map(|(b, a)| {
            let mut v: Vec<(String, u64)> = a
                .iter()
                .filter_map(|(name, n)| {
                    let more = n.saturating_sub(b.get(name).copied().unwrap_or(0));
                    (more > 0).then(|| (wake_name(name), more))
                })
                .collect();
            v.sort_by(|x, y| y.1.cmp(&x.1).then_with(|| x.0.cmp(&y.0)));
            v.truncate(WAKES_SHOWN);
            v
        });
    Some(Slept {
        woke: after.at,
        asleep,
        lost,
        wakes,
    })
}

/// The wake-up sources told, the most active first (SleepStudy lists five).
const WAKES_SHOWN: usize = 5;

/// Follows the machine's sleeps (`logind::sleeps`): the charge read before each (under the
/// delay lock) and after it, the sleep kept in `last`, and `told` sent so the state is read
/// again with it.
async fn follow_sleeps(
    c: Connection,
    last: std::sync::Arc<std::sync::Mutex<Option<Slept>>>,
    mut told: futures::channel::mpsc::Sender<()>,
) {
    let blocking = async || tokio::task::spawn_blocking(charge).await.ok().flatten();
    let mut sleeps = std::pin::pin!(crate::logind::sleeps(c, "Reading the battery before sleep"));
    let mut before: Option<Charge> = None;
    while let Some(e) = sleeps.next().await {
        match e {
            crate::logind::Sleep::Going(hold) => {
                before = blocking().await;
                // The reading taken: the machine may sleep.
                drop(hold);
            }
            crate::logind::Sleep::Woke => {
                let (Some(b), Some(a)) = (before.take(), blocking().await) else {
                    continue;
                };
                let Some(s) = slept(&b, &a) else { continue };
                log::info!(
                    "power: lost {:.1} % in {} min asleep ({:.2} % an hour)",
                    s.lost,
                    s.asleep.as_secs() / 60,
                    s.per_hour()
                );
                *last
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = Some(s);
                // Never waits on the state's reader: this loop must be free for the next
                // sleep's reading, under its lock (a read already asked for takes this one).
                let _ = told.try_send(());
            }
        }
    }
}

/// How worn the battery is: what it holds now as a share of when new, and charge cycles.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Health {
    pub percent: u8,
    pub cycles: Option<u32>,
}

/// The battery's health from the kernel (charge_full / charge_full_design, or the energy
/// pair); None without a battery.
pub fn health() -> Option<Health> {
    let dir = std::fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery"))?;
    let num = |f: &str| -> Option<f64> {
        std::fs::read_to_string(dir.join(f))
            .ok()?
            .trim()
            .parse()
            .ok()
    };
    let (now, design) = match (num("charge_full"), num("charge_full_design")) {
        (Some(n), Some(d)) => (n, d),
        _ => (num("energy_full")?, num("energy_full_design")?),
    };
    if design <= 0.0 {
        return None;
    }
    Some(Health {
        percent: (now / design * 100.0).round().clamp(0.0, 100.0) as u8,
        cycles: num("cycle_count").map(|c| c as u32).filter(|c| *c > 0),
    })
}

/// How the battery charges (the firmware's own modes, where the laptop has them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Charging {
    /// Up to full, the usual way.
    Standard,
    /// The firmware learns the routine and keeps the battery lower when on the charger.
    Adaptive,
    /// Charges as fast as it can (Dell ExpressCharge): handy, wears the battery more.
    Fast,
    /// For a laptop that stays on the charger (Dell "Primarily AC use").
    Trickle,
    /// Stops at 80% (charges again below 75%): the battery wears much slower.
    Limit80,
    /// Custom limits set elsewhere (the firmware setup): stops at this percent. Shown as it
    /// is, never passed off as 80%.
    Custom(u8),
}

impl Charging {
    pub fn label(self) -> String {
        match self {
            Self::Standard => "Standard".into(),
            Self::Adaptive => "Adaptive".into(),
            Self::Fast => "Fast".into(),
            Self::Trickle => "Mostly plugged in".into(),
            Self::Limit80 => "Stop at 80%".into(),
            Self::Custom(n) => format!("Stop at {n}%"),
        }
    }
}

fn battery_dir() -> Option<std::path::PathBuf> {
    std::fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| std::fs::read_to_string(p.join("type")).is_ok_and(|t| t.trim() == "Battery"))
}

/// The charging modes this battery offers, and the one in use (None when the laptop has no
/// such control, or it cannot be written: kestrel's udev rule makes it writable).
pub fn charging() -> Option<(Vec<Charging>, Charging)> {
    let dir = battery_dir()?;
    let types = std::fs::read_to_string(dir.join("charge_types")).ok()?;
    let writable = std::fs::OpenOptions::new()
        .write(true)
        .open(dir.join("charge_types"))
        .is_ok();
    if !writable {
        return None;
    }
    let has = |m: &str| {
        types
            .split_whitespace()
            .any(|t| t.trim_matches(['[', ']']) == m)
    };
    let mut offered = vec![Charging::Standard];
    if has("Adaptive") {
        offered.push(Charging::Adaptive);
    }
    if has("Fast") {
        offered.push(Charging::Fast);
    }
    if has("Trickle") {
        offered.push(Charging::Trickle);
    }
    let custom = has("Custom") && dir.join("charge_control_end_threshold").exists();
    if custom {
        offered.push(Charging::Limit80);
    }
    let mut now = types
        .split_whitespace()
        .find(|t| t.starts_with('['))
        .map(|t| t.trim_matches(['[', ']']))
        .unwrap_or("Standard");
    // Topping up: the limit it goes back to is the one in use (its thresholds stay written).
    if now == "Standard" && topping_up().is_some() {
        now = "Custom";
    }
    let current = match now {
        "Adaptive" => Charging::Adaptive,
        "Fast" => Charging::Fast,
        "Trickle" => Charging::Trickle,
        "Custom" => {
            let end = topping_up()
                .map(|(_, end)| end)
                .or_else(|| {
                    std::fs::read_to_string(dir.join("charge_control_end_threshold"))
                        .ok()
                        .and_then(|t| t.trim().parse::<u8>().ok())
                })
                .unwrap_or(80);
            if end == 80 {
                Charging::Limit80
            } else {
                Charging::Custom(end)
            }
        }
        _ => Charging::Standard,
    };
    // Limits set elsewhere stay shown (and chosen) beside the others.
    if let Charging::Custom(_) = current {
        offered.push(current);
    }
    Some((offered, current))
}

/// Sets the charging mode. For "Stop at 80%" the limits are written first (75 to start,
/// 80 to stop; the end before the start, so start < end holds at every step), then the mode.
pub fn set_charging(c: Charging) -> Result<(), String> {
    charge_changed();
    let dir = battery_dir().ok_or("no battery")?;
    let write = |f: &str, v: &str| std::fs::write(dir.join(f), v).map_err(|e| format!("{f}: {e}"));
    // A mode chosen ends a top-up: it is the user's choice from now on.
    if topping_up().is_some() {
        forget_top_up()?;
    }
    match c {
        Charging::Standard => write("charge_types", "Standard"),
        Charging::Adaptive => write("charge_types", "Adaptive"),
        Charging::Fast => write("charge_types", "Fast"),
        Charging::Trickle => write("charge_types", "Trickle"),
        // Choosing the limits already in place: only the mode.
        Charging::Custom(_) => write("charge_types", "Custom"),
        Charging::Limit80 => {
            write("charge_control_end_threshold", "80")?;
            write("charge_control_start_threshold", "75")?;
            write("charge_types", "Custom")
        }
    }
}

/// The battery (UPower's display device, all its properties in one call), the charger and
/// the power mode. An error when UPower did not answer; no power mode without
/// power-profiles-daemon.
async fn read(c: &Connection, slept: &std::sync::Mutex<Option<Slept>>) -> zbus::Result<State> {
    fn prop<T: TryFrom<OwnedValue>>(m: &HashMap<String, OwnedValue>, k: &str) -> Option<T> {
        m.get(k).and_then(|v| T::try_from(v.clone()).ok())
    }
    let d = dbus::get_all(c, UPOWER, DISPLAY, DEVICE).await?;
    let on_battery: bool =
        dbus::get(c, UPOWER, "/org/freedesktop/UPower", UPOWER, "OnBattery").await?;
    // No power mode only when power-profiles-daemon is not on the bus; any other failure fails
    // the read (`dbus::follow` keeps what is shown): one slow answer hid the power mode button
    // until the next change.
    let profile = match dbus::get::<String>(c, PPD, PPD_PATH, PPD, "ActiveProfile").await {
        Ok(s) => Some(Profile::from_str(&s)),
        Err(e) if dbus::absent(&e) => None,
        Err(e) => return Err(e),
    };
    let state: u32 = prop(&d, "State").unwrap_or(0);
    // 1 charging; 5 pending charge (held below full by a limit), which is not charging.
    let charging = state == 1;
    // The charger unplugged: a top-up is over, the limit back (the next unplug after it was
    // asked for, however long the shell or the machine was off meanwhile).
    let (limit, top_up) = tokio::task::spawn_blocking(move || {
        if on_battery && topping_up().is_some() {
            // Said once while it keeps failing (every UPower change on battery tries again),
            // again after it worked.
            static TOLD: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            charge_changed();
            match end_top_up() {
                Ok(()) => TOLD.store(false, std::sync::atomic::Ordering::Relaxed),
                Err(e) => {
                    if !TOLD.swap(true, std::sync::atomic::Ordering::Relaxed) {
                        log::error!(
                            "power: the charge limit did not come back after the top-up: {e}"
                        );
                    }
                }
            }
        }
        limit_kept(on_battery)
    })
    .await
    .unwrap_or_default();
    Ok(State {
        has_battery: prop(&d, "IsPresent").unwrap_or(false),
        on_battery,
        percent: prop::<f64>(&d, "Percentage").unwrap_or(0.0) as f32,
        charging,
        held: state == 5,
        full: state == 4,
        time_left: prop(
            &d,
            if charging {
                "TimeToFull"
            } else {
                "TimeToEmpty"
            },
        )
        .unwrap_or(0),
        profile,
        warning: prop(&d, "WarningLevel").unwrap_or(1),
        limit,
        top_up,
        slept: slept
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone(),
    })
}

/// Sets the power mode: Ok, or why not (logged), for the shell to say.
pub async fn set_profile(p: Profile) -> Result<(), String> {
    let r = async {
        let c = dbus::system().await?;
        dbus::set(&c, PPD, PPD_PATH, PPD, "ActiveProfile", p.as_str()).await
    }
    .await;
    r.map_err(|e| {
        log::error!("power profile {}: {e}", p.as_str());
        if dbus::absent(&e) {
            "power-profiles-daemon is not running".to_string()
        } else {
            e.to_string()
        }
    })
}

/// The service's state stream: a snapshot on start and after every change (`dbus::follow`:
/// no battery while UPower is not on the bus, the last state kept through a passing failure).
/// Before, every property that failed to read became its default, so a UPower restart (Settings'
/// low battery change restarts it) or a slow answer read as "on the charger" for a moment.
pub fn stream() -> impl Stream<Item = State> {
    crate::stream::channel(4, async |mut out| {
        // Each early end says why (health showed only "ended before its first reading").
        let changes = async {
            let c = dbus::connect(dbus::Bus::System).await?;
            let a = dbus::changes(&c, UPOWER).await?;
            let b = dbus::changes(&c, PPD).await?;
            zbus::Result::Ok((c, futures::stream::select(a, b)))
        };
        let (c, changes) = match changes.await {
            Ok(v) => v,
            Err(e) => {
                log::error!("power: UPower's changes can't be followed ({e})");
                return;
            }
        };
        // The last sleep on battery (`follow_sleeps`), read with every state; a new one reads
        // the state again.
        let last = std::sync::Arc::new(std::sync::Mutex::new(None));
        let (told, slept_now) = futures::channel::mpsc::channel(1);
        let sleeps = follow_sleeps(c.clone(), last.clone(), told);
        let mut changes = futures::stream::select(changes, slept_now);
        let follow = dbus::follow("power", &mut changes, || read(&c, &last), &mut out);
        // The state's stream ends with its connection; the sleeps' only with it.
        futures::pin_mut!(sleeps, follow);
        futures::future::select(follow, sleeps).await;
    })
}
