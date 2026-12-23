//! Night light and caffeine.
//!
//! Night light and dimming of external screens are one tint of the compositor's colour matrix,
//! held by `kestrel tint` (src/tint.rs, `services::ctm`) while either is in use, as a user
//! service of its own (`kestrel-tint.service`): Hyprland puts identity back when the client
//! holding the matrix goes, so it must outlive shell restarts and crashes; systemd starts it
//! again if it fails, with the values it was first started with, and the shell tells it the
//! current ones as it comes back (`follow_tint`). Changes reach it on the session bus
//! (`dev.kestrel.Tint`); it is stopped when neither is in use.
//! Caffeine: held by `kestrel idle` (`services::idle`, its bus API), and only by it.

use futures::StreamExt;
use std::sync::Mutex;

const UNIT: &str = "kestrel-tint.service";

/// `kestrel tint`'s name, object and interface on the session bus.
pub const TINT_BUS: &str = "dev.kestrel.Tint";
pub const TINT_OBJECT: &str = "/dev/kestrel/Tint";
pub const TINT_IFACE: &str = "dev.kestrel.Tint";
/// `kestrel tint`'s exit status when it can't hold the colour matrix (another program holds
/// it, or the compositor has none): not restarted.
pub const TINT_CANT: i32 = 3;

/// The screen's tint: night light's warmth (None while off) and the dimming of screens that
/// have no backlight kestrel can set (an external monitor), in percent of full. Both are one
/// colour matrix, held by `kestrel tint` while either is in use.
struct Tint {
    night: Option<u32>,
    gamma: u32,
}

static TINT: Mutex<Tint> = Mutex::new(Tint {
    night: None,
    gamma: 100,
});

/// Dimming never goes below this, so the screen can't be made unreadably dark.
pub const MIN_GAMMA: u32 = 30;

/// The running kestrel's own program (systemd runs a path; after an update the running binary
/// reads "… (deleted)" and the new one is at the same path). An error when it can't be known:
/// the installed path in its place ran another build's tint (a dev build ran the installed one).
fn exe() -> zbus::Result<String> {
    let p = std::env::current_exe()
        .map_err(|e| zbus::Error::Failure(format!("kestrel's own program is unknown ({e})")))?;
    let s = p.to_string_lossy();
    Ok(s.strip_suffix(" (deleted)").unwrap_or(&s).to_string())
}

/// Tells the tint the values (`kelvin` 0: no warmth), starting it first when it is not
/// running. Started, it is ready once it owns its bus name (`Type=dbus`), which is awaited
/// here as an event, so the next change finds it.
async fn tint(kelvin: u32, gamma: u32) -> zbus::Result<()> {
    let c = crate::dbus::session().await?;
    let set = async || {
        crate::dbus::proxy(&c, TINT_BUS, TINT_OBJECT, TINT_IFACE)
            .await?
            .call::<_, _, ()>("Set", &(kelvin, gamma))
            .await
    };
    let bus = zbus::fdo::DBusProxy::new(&c).await?;
    // Listening before the start, so a tint that comes up in between is not missed.
    let mut came = bus
        .receive_name_owner_changed_with_args(&[(0, TINT_BUS)])
        .await?;
    if bus
        .name_has_owner(zbus::names::BusName::try_from(TINT_BUS)?)
        .await?
    {
        return set().await;
    }
    let exe = exe()?;
    let (k, g) = (kelvin.to_string(), gamma.to_string());
    // On this shell's compositor (the user manager's WAYLAND_DISPLAY may be another one's).
    let env: Vec<String> = ["WAYLAND_DISPLAY", "HYPRLAND_INSTANCE_SIGNATURE"]
        .into_iter()
        .filter_map(|k| std::env::var(k).ok().map(|v| format!("{k}={v}")))
        .collect();
    let started = crate::systemd::run_bus_service(
        UNIT,
        "Screen tint for kestrel",
        &[&exe, "tint", &k, &g],
        TINT_BUS,
        TINT_CANT,
        &env,
    )
    .await;
    // Already there without its name (starting, or waiting to be restarted): it may hold
    // older values, so it is told once it is up.
    let ours = match started {
        Ok(()) => true,
        Err(e) if crate::systemd::unit_exists(&e) => false,
        Err(e) => return Err(e),
    };
    let up = async {
        while let Some(ch) = came.next().await {
            if ch.args().is_ok_and(|a| a.new_owner().is_some()) {
                return true;
            }
        }
        false
    };
    let up = tokio::time::timeout(std::time::Duration::from_secs(2), up)
        .await
        .unwrap_or(false);
    if !up {
        return Err(zbus::Error::Failure(format!(
            "it did not start (journalctl --user -u {UNIT})"
        )));
    }
    if !ours {
        set().await?;
    }
    Ok(())
}

/// Makes the tint match the values as they are now: started, told, or stopped. One change at
/// a time, each with the newest values (a slider sends many). Ok, or why not (logged).
async fn apply() -> Result<(), String> {
    follow_tint();
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
    let _one = ONE.lock().await;
    let (night, gamma) = {
        let t = TINT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        (t.night, t.gamma)
    };
    let r = if night.is_none() && gamma >= 100 {
        // Hyprland puts identity back when the tint's connection ends.
        crate::systemd::stop_user_unit(UNIT).await
    } else {
        tint(night.unwrap_or(0), gamma).await
    };
    r.map_err(|e| {
        log::error!("screen tint: {e}");
        match e {
            zbus::Error::Failure(m) => m,
            e => e.to_string(),
        }
    })
}

/// Sets the tint's values with `change`, then makes the screen match. When it can't, the values
/// go back to what they were (unless a newer change came meanwhile), so what is reported
/// (`night_light`, `dim_level`) is what the screen shows, and the reason is returned: before,
/// night light read "on" while another program held the colour matrix and nothing was tinted.
async fn change_tint(change: impl FnOnce(&mut Tint) -> bool) -> Result<(), String> {
    let (before, after) = {
        let mut t = TINT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let before = (t.night, t.gamma);
        if !change(&mut t) {
            return Ok(());
        }
        (before, (t.night, t.gamma))
    };
    let r = apply().await;
    if r.is_err() {
        let mut t = TINT
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if (t.night, t.gamma) == after {
            (t.night, t.gamma) = before;
        }
    }
    r
}

/// From the first change on, for the shell's life: whenever a tint takes its bus name, it is
/// told the values as they are now (`apply`). systemd starts a failed tint again with the
/// values it was first started with (its ExecStart), which may be long out of date; and one
/// started by anyone else is put right (or stopped, when neither is in use) the same way.
fn follow_tint() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        tokio::spawn(async {
            let r = async {
                let c = crate::dbus::session().await?;
                let bus = zbus::fdo::DBusProxy::new(&c).await?;
                let mut came = bus
                    .receive_name_owner_changed_with_args(&[(0, TINT_BUS)])
                    .await?;
                while let Some(ch) = came.next().await {
                    if ch.args().is_ok_and(|a| a.new_owner().is_some()) {
                        // A failure is logged by `apply`; the next restart tries again.
                        let _ = apply().await;
                    }
                }
                zbus::Result::Ok(())
            }
            .await;
            if let Err(e) = r {
                log::warn!("screen tint: its restarts are not followed: {e}");
            }
        });
    });
}

/// Whether night light is on.
pub fn night_light() -> bool {
    TINT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .night
        .is_some()
}

/// Turns night light on at `kelvin`, or off: Ok, or why not (it stays as it was).
pub async fn set_night_light(on: bool, kelvin: u32) -> Result<(), String> {
    change_tint(|t| {
        t.night = on.then_some(kelvin);
        true
    })
    .await
}

/// Changes night light's warmth at once (while it is on): Ok, or why not.
pub async fn set_temperature(kelvin: u32) -> Result<(), String> {
    change_tint(|t| {
        if t.night.is_none() {
            return false;
        }
        t.night = Some(kelvin);
        true
    })
    .await
}

/// Software dimming, 0 to 1 (for screens without a settable backlight).
pub fn dim_level() -> f32 {
    TINT.lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .gamma as f32
        / 100.0
}

/// Sets software dimming: Ok, or why not (it stays as it was).
pub async fn set_dim(level: f32) -> Result<(), String> {
    let gamma = ((level.clamp(0.0, 1.0) * 100.0).round() as u32).max(MIN_GAMMA);
    change_tint(|t| {
        if t.gamma == gamma {
            return false;
        }
        t.gamma = gamma;
        true
    })
    .await
}

/// Caffeine on or off, held by `kestrel idle` (it outlives shell restarts and keeps it across
/// logins). Not running, or not answering, is an error, logged and returned for the shell to
/// say: nothing else holds Caffeine.
pub async fn set_caffeine(on: bool) -> Result<(), String> {
    crate::idle::set_caffeine(on).await.map_err(|e| {
        let why = if crate::dbus::absent(&e) {
            "kestrel idle is not running".to_string()
        } else {
            format!("kestrel idle did not answer: {e}")
        };
        log::error!("caffeine {}: {why}", if on { "on" } else { "off" });
        why
    })
}
