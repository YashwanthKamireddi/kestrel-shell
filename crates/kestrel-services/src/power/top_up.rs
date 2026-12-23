//! One top-up to 100 % over the charge limit, until the charger is next unplugged.

use super::*;

// --- One top-up to 100% ------------------------------------------------------------------------
//
// A charge limit stays chosen; a top-up lifts it once (Omarchy's "one-time top-up to 100% for
// when you travel", manual 09-the-top-bar.md; TLP's `fullcharge`): the battery charges as the
// firmware's Standard mode does, to full, and the limit comes back by itself at the next
// unplug, read from UPower (`read`), even after a restart or a reboot. The thresholds to go back
// to are kept in `$XDG_STATE_HOME/kestrel/top-up` ("75 80"), written before the switch, so a
// crash between the two never loses the limit.

fn top_up_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_STATE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))?;
    Some(base.join("kestrel/top-up"))
}

/// The limit a top-up goes back to (start, end), while one is on.
pub(super) fn topping_up() -> Option<(u8, u8)> {
    let text = std::fs::read_to_string(top_up_path()?).ok()?;
    let mut it = text.split_whitespace().map(str::parse::<u8>);
    match (it.next(), it.next()) {
        (Some(Ok(start)), Some(Ok(end))) if start < end => Some((start, end)),
        _ => None,
    }
}

pub(super) fn forget_top_up() -> Result<(), String> {
    let path = top_up_path().ok_or("no home folder")?;
    match std::fs::remove_file(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(format!("the top-up was not ended ({e})")),
    }
}

/// Charges to 100% once (on), until the charger is next unplugged; or back to the limit now
/// (off). Only over a charge limit in force. Blocking (sysfs).
pub fn top_up(on: bool) -> Result<(), String> {
    charge_changed();
    if !on {
        return end_top_up();
    }
    let dir = battery_dir().ok_or("no battery")?;
    // The limit to go back to, kept first; already kept (asked again, or a crash came between
    // keeping it and the switch below), it stays.
    let fresh = topping_up().is_none();
    if fresh {
        match charging() {
            Some((_, Charging::Limit80 | Charging::Custom(_))) => {}
            Some(_) => return Err("no charge limit is set".into()),
            None => return Err("this laptop’s charging can’t be changed".into()),
        }
        let num = |f: &str| -> Result<u8, String> {
            std::fs::read_to_string(dir.join(f))
                .map_err(|e| format!("{f}: {e}"))?
                .trim()
                .parse()
                .map_err(|e| format!("{f}: {e}"))
        };
        let (start, end) = (
            num("charge_control_start_threshold")?,
            num("charge_control_end_threshold")?,
        );
        let path = top_up_path().ok_or("no home folder")?;
        crate::files::write_atomic(&path, format!("{start} {end}\n").as_bytes())
            .map_err(|e| format!("the limit to go back to was not kept ({e})"))?;
    }
    // Always written, so the kept limit alone never stands for a top-up that is not in force.
    if let Err(e) = std::fs::write(dir.join("charge_types"), "Standard") {
        if fresh {
            let _ = forget_top_up();
        }
        return Err(format!("charge_types: {e}"));
    }
    Ok(())
}

/// The top-up over: the thresholds it kept written back (in the order that keeps start below
/// end at every step), then the limit's mode. Nothing when there is none. Blocking.
pub(super) fn end_top_up() -> Result<(), String> {
    let Some((start, end)) = topping_up() else {
        return Ok(());
    };
    let dir = battery_dir().ok_or("no battery")?;
    let write = |f: &str, v: u8| {
        std::fs::write(dir.join(f), v.to_string()).map_err(|e| format!("{f}: {e}"))
    };
    let types = std::fs::read_to_string(dir.join("charge_types")).unwrap_or_default();
    // Another mode chosen since (in the firmware's setup): that one stays.
    if types.contains("[Standard]") {
        let end_now = std::fs::read_to_string(dir.join("charge_control_end_threshold"))
            .ok()
            .and_then(|t| t.trim().parse::<u8>().ok())
            .unwrap_or(100);
        if start < end_now {
            write("charge_control_start_threshold", start)?;
            write("charge_control_end_threshold", end)?;
        } else {
            write("charge_control_end_threshold", end)?;
            write("charge_control_start_threshold", start)?;
        }
        std::fs::write(dir.join("charge_types"), "Custom")
            .map_err(|e| format!("charge_types: {e}"))?;
    }
    forget_top_up()
}

/// The charge limit and the top-up as last read (`limit_now`), and whether the machine was on
/// battery then. Reading them is a firmware call on this kind of laptop (Dell's
/// `charge_types`: 8.75 ms, its threshold 2.9 ms, against 0.3 ms for `capacity`, measured
/// 2026-12-18), and UPower changes come 20-30 times a minute while charging: read on every one,
/// they were most of the shell's idle CPU (rig perf: `charging` and `limit_now` 48 % of its
/// samples at rest). They change only when written: by kestrel (`set_charging`, `top_up`, the
/// top-up's end, each forgetting this) or around a plug or unplug; so they are read again only
/// then.
static CHARGE: std::sync::Mutex<Option<(LimitNow, bool)>> = std::sync::Mutex::new(None);

/// The charge limit (percent) and whether a top-up to 100 % is in force.
type LimitNow = (Option<u8>, bool);

/// What was read of the charge is stale (kestrel wrote it).
pub(super) fn charge_changed() {
    if let Ok(mut c) = CHARGE.lock() {
        *c = None;
    }
}

/// The charge limit and the top-up (`limit_now`), read again only when kestrel wrote them or
/// the charger was plugged or unplugged since the last read (`CHARGE`). Blocking (sysfs).
pub(super) fn limit_kept(on_battery: bool) -> (Option<u8>, bool) {
    if let Ok(c) = CHARGE.lock()
        && let Some((now, was)) = *c
        && was == on_battery
    {
        return now;
    }
    let now = limit_now();
    if let Ok(mut c) = CHARGE.lock() {
        *c = Some((now, on_battery));
    }
    now
}

/// The charge limit and the top-up as they are now: (limit, topping up). Blocking (sysfs).
fn limit_now() -> (Option<u8>, bool) {
    let limit = match charging() {
        Some((_, Charging::Limit80)) => Some(80),
        Some((_, Charging::Custom(n))) => Some(n),
        _ => None,
    };
    // Topping up only while the firmware charges to full: the kept limit alone is not one.
    let standard = battery_dir()
        .and_then(|d| std::fs::read_to_string(d.join("charge_types")).ok())
        .is_some_and(|t| t.contains("[Standard]"));
    (limit, standard && topping_up().is_some())
}
