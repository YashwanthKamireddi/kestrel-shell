//! Low battery: UPower's warning level and what it does at the critical one.

use super::*;

// --- Low battery -----------------------------------------------------------------------------
//
// UPower decides when the battery is low and critical and what happens when it is nearly empty
// (/etc/UPower/UPower.conf). kestrel warns at its levels; a choice made in Settings goes into
// /etc/UPower/UPower.conf.d/50-kestrel.conf (pkexec), then UPower is restarted (harmless: it
// only reads batteries).

/// The low-battery policy: warn at this percent, and what happens when nearly empty.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LowBattery {
    pub warn_at: u32,
    pub action_at: u32,
    /// UPower's word for the end action as it will be taken ("PowerOff", "Hibernate",
    /// "HybridSleep", "Suspend"/"Sleep").
    pub action: String,
}

fn upower_conf_value(key: &str) -> Option<String> {
    // The main file, then drop-ins in name order: the last one wins, as UPower reads them.
    let mut files = vec![std::path::PathBuf::from("/etc/UPower/UPower.conf")];
    if let Ok(rd) = std::fs::read_dir("/etc/UPower/UPower.conf.d") {
        let mut more: Vec<_> = rd
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "conf"))
            .collect();
        more.sort();
        files.extend(more);
    }
    let mut value = None;
    for f in files {
        if let Ok(t) = std::fs::read_to_string(f) {
            for l in t.lines() {
                if let Some(v) = l.trim().strip_prefix(&format!("{key}=")) {
                    value = Some(v.trim().to_string());
                }
            }
        }
    }
    value
}

/// The policy as UPower has it now.
pub async fn low_battery() -> Option<LowBattery> {
    let c = dbus::system().await.ok()?;
    let action: String = dbus::proxy(&c, UPOWER, "/org/freedesktop/UPower", UPOWER)
        .await
        .ok()?
        .call("GetCriticalAction", &())
        .await
        .ok()?;
    let num = |k: &str, d: u32| {
        upower_conf_value(k)
            .and_then(|v| v.parse::<f32>().ok())
            .map_or(d, |f| f.round() as u32)
    };
    Some(LowBattery {
        warn_at: num("PercentageLow", 20),
        action_at: num("PercentageAction", 2),
        action,
    })
}

/// UPower's word for an end action, as its CriticalPowerAction takes it: one of its fixed
/// words, so nothing typed reaches the shell. Before, every word but "Suspend" was written as
/// "PowerOff": a new warning level wrote PowerOff over the user's Hibernate.
fn critical_action(action: &str) -> &'static str {
    match action {
        "Suspend" | "Sleep" => "Suspend",
        "Hibernate" => "Hibernate",
        "HybridSleep" => "HybridSleep",
        "Ignore" => "Ignore",
        _ => "PowerOff",
    }
}

/// The end actions UPower calls risky and takes only with `AllowRiskyCriticalPowerAction`
/// (upower 1.91.5, src/up-config.c `up_config_init` and src/linux/up-backend.c
/// `up_backend_get_critical_action`: "Suspend" and "Ignore"; without it UPower falls back to
/// HybridSleep, Hibernate, then PowerOff).
const RISKY_ACTIONS: [&str; 2] = ["Suspend", "Ignore"];

/// Saves the warning level and the end action ("PowerOff", "Hibernate", "HybridSleep",
/// "Suspend" or "Ignore"; the risky ones with UPower's allowance), asking once.
pub async fn set_low_battery(warn_at: u32, action: &str) -> Result<(), String> {
    let action = critical_action(action);
    let warn_at = warn_at.clamp(10, 50);
    // Critical stays UPower's 5%, below the warning (UPower requires low > critical > action).
    let critical = 5.min(warn_at - 1);
    let conf = format!(
        "# Written by kestrel (Settings > Power).\n[UPower]\nPercentageLow={warn_at}.0\nPercentageCritical={critical}.0\nCriticalPowerAction={action}\nAllowRiskyCriticalPowerAction={}\n",
        RISKY_ACTIONS.contains(&action)
    );
    let out = tokio::process::Command::new("pkexec")
        .args(["/bin/sh", "-c", WRITE_UPOWER, "kestrel", &conf])
        .output()
        .await
        .map_err(|e| format!("The low battery settings were not changed: pkexec: {e}"))?;
    let why = String::from_utf8_lossy(&out.stderr)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .map(str::to_string);
    match out.status.code() {
        Some(0) => Ok(()),
        Some(3) => Err(format!(
            "Saved, but UPower didn’t restart: {}",
            why.unwrap_or_else(|| "systemctl gave no reason".into())
        )),
        Some(126 | 127) => {
            Err("The low battery settings were not changed: the password was not given".into())
        }
        _ => Err(format!(
            "The low battery settings were not changed: {}",
            why.unwrap_or_else(|| "the file could not be written".into())
        )),
    }
}

/// Writes UPower's drop-in from its argument ($1) atomically, as `WRITE_DROP_INS` writes
/// logind's (a hidden temporary in the same folder, which UPower does not read since it does
/// not end in .conf, renamed over it), then restarts UPower. Exit 2: not written; 3: written,
/// the restart failed. The file's words come as an argument, never inside the script.
const WRITE_UPOWER: &str = r#"
d=/etc/UPower/UPower.conf.d
mkdir -p "$d" && t=$(mktemp "$d/.50-kestrel.XXXXXX") || exit 2
if printf '%s' "$1" > "$t" && chmod 644 "$t" && mv -f "$t" "$d/50-kestrel.conf"; then :; else rm -f "$t"; exit 2; fi
systemctl restart upower || exit 3
"#;
