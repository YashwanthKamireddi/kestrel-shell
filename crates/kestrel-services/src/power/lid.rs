//! Sleep, the lid and the power button: logind's keys, read and written.

use super::*;

// --- Sleep, the lid and the power button -----------------------------------------------------
//
// What sleep is, and what closing the lid and pressing the power button do, as logind and
// systemd-sleep decide it. Read from logind itself (so the system's own drop-ins show as they
// are) and from sleep.conf (the hibernate delay, which logind does not publish). A change goes
// into two drop-ins in one pkexec, each late in its order so it wins over the others:
// /etc/systemd/logind.conf.d/50-kestrel-power.conf (the lid, the power button, and
// `SleepOperation`: what logind's `Sleep` and its "sleep" action do) and
// /etc/systemd/sleep.conf.d/50-kestrel.conf (`HibernateDelaySec`). Then logind is reloaded
// (never restarted: a restart ends sessions); systemd-sleep reads sleep.conf each time the
// machine sleeps.

const LOGIND: &str = "org.freedesktop.login1";
const LOGIND_PATH: &str = "/org/freedesktop/login1";
const LOGIND_MANAGER: &str = "org.freedesktop.login1.Manager";

/// What an event does: one of logind's actions kestrel offers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Action {
    /// logind's "sleep": the machine's sleep as `Sleep` sets it (suspend, then hibernate,
    /// where chosen), the one the power menu and the idle suspend use too.
    #[default]
    Sleep,
    /// logind's "suspend": suspend alone, whatever sleep is set to (logind's own default for
    /// the lid). The same as `Sleep` while sleep only suspends.
    Suspend,
    Hibernate,
    Lock,
    PowerOff,
    Nothing,
    /// One of logind's other actions ("hybrid-sleep", "reboot", …): shown and kept as it is.
    /// Read as Suspend, saving any power setting wrote "suspend" over it (QA 2026-12-05).
    Other(&'static str),
}

impl Action {
    fn from_logind(s: &str) -> Self {
        match s {
            "sleep" => Self::Sleep,
            "suspend" => Self::Suspend,
            "hibernate" => Self::Hibernate,
            "lock" => Self::Lock,
            "poweroff" => Self::PowerOff,
            "ignore" => Self::Nothing,
            // logind.conf(5)'s other actions, by name; an unknown one is kept as it is too.
            "halt" => Self::Other("halt"),
            "reboot" => Self::Other("reboot"),
            "kexec" => Self::Other("kexec"),
            "hybrid-sleep" => Self::Other("hybrid-sleep"),
            "suspend-then-hibernate" => Self::Other("suspend-then-hibernate"),
            "factory-reset" => Self::Other("factory-reset"),
            "secure-attention-key" => Self::Other("secure-attention-key"),
            other => Self::Other(Box::leak(other.to_string().into_boxed_str())),
        }
    }
    fn logind(self) -> &'static str {
        match self {
            Self::Sleep => "sleep",
            Self::Suspend => "suspend",
            Self::Hibernate => "hibernate",
            Self::Lock => "lock",
            Self::PowerOff => "poweroff",
            Self::Nothing => "ignore",
            Self::Other(s) => s,
        }
    }
}

/// logind's sleep operations (logind.conf(5) `SleepOperation`), in the fixed order its `Sleep`
/// tries them, whatever order they are written in.
const SLEEP_OPS: [&str; 4] = [
    "suspend-then-hibernate",
    "hybrid-sleep",
    "suspend",
    "hibernate",
];

/// How long sleep lasts before the machine hibernates: systemd-sleep's `HibernateDelaySec`,
/// exactly as set (never rounded, so a value set by hand is shown and kept as it is).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Delay {
    /// Set nowhere: systemd's own (on a battery, once the battery runs low; without one,
    /// 2 h: systemd-sleep.conf(5)).
    #[default]
    Unset,
    /// "infinity": no timer, so on a battery it hibernates once the battery runs low. What
    /// kestrel writes for that choice: an empty value is a parse error in systemd 262
    /// (`config_parse_sec` → `parse_time` gives -EINVAL and the line is skipped), so only
    /// "infinity" overrides a value set in another file.
    Infinity,
    /// This many seconds.
    Secs(u64),
}

impl Delay {
    /// As sleep.conf writes it.
    fn conf(self) -> Option<String> {
        match self {
            Delay::Unset => None,
            Delay::Infinity => Some("infinity".into()),
            Delay::Secs(s) if s % 3600 == 0 => Some(format!("{}h", s / 3600)),
            Delay::Secs(s) if s % 60 == 0 => Some(format!("{}min", s / 60)),
            Delay::Secs(s) => Some(format!("{s}s")),
        }
    }
}

/// What sleep does, and what the machine can do.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Sleep {
    /// logind's `SleepOperation`: which of `SLEEP_OPS` it may use (bit i: `SLEEP_OPS[i]`);
    /// None when logind did not say (sleep's row is then not offered, nor written).
    ops: Option<u8>,
    /// How long it sleeps before hibernating, as chosen; and as read, so sleep.conf is written
    /// only when this is what changed.
    pub hibernate_after: Delay,
    read_after: Delay,
    /// logind's `CanHibernate`, `CanSuspendThenHibernate`, `CanHybridSleep` (a swap big
    /// enough, `resume=` set), each read on its own (a failed one is "can't").
    pub can_hibernate: bool,
    pub can_then_hibernate: bool,
    pub can_hybrid: bool,
}

impl Sleep {
    fn has(&self, i: usize) -> bool {
        self.ops.is_some_and(|o| o & (1 << i) != 0)
    }

    /// Whether logind said what sleep is (`SleepOperation`).
    pub fn known(&self) -> bool {
        self.ops.is_some()
    }

    /// Whether sleep suspends, then hibernates: the first operation logind can do is that one.
    pub fn then_hibernate(&self) -> bool {
        self.has(0) && self.can_then_hibernate
    }

    /// Whether sleep is the hybrid sleep (suspended and written to disk at once), set
    /// elsewhere: shown as it is.
    pub fn hybrid(&self) -> bool {
        !self.then_hibernate() && self.has(1) && self.can_hybrid
    }

    /// Sleep suspends, then hibernates (or only suspends); its other operations are kept.
    pub fn with_then_hibernate(mut self, on: bool) -> Self {
        if let Some(ops) = &mut self.ops {
            if on {
                *ops |= 1;
            } else {
                *ops &= !1;
                // Never left with nothing logind can do.
                if *ops & 0b1100 == 0 {
                    *ops |= 0b0100;
                }
            }
        }
        self
    }

    fn operations(&self) -> Option<String> {
        self.ops?;
        Some(
            SLEEP_OPS
                .iter()
                .enumerate()
                .filter(|(i, _)| self.has(*i))
                .map(|(_, op)| *op)
                .collect::<Vec<_>>()
                .join(" "),
        )
    }
}

/// The lid on battery, on AC, with an external display; the power button; and what sleep is.
/// Each read on its own: one logind did not give is None, its row not offered and its key not
/// written.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Lid {
    pub battery: Option<Action>,
    pub charging: Option<Action>,
    pub docked: Option<Action>,
    pub power_key: Option<Action>,
    pub sleep: Sleep,
    /// logind's keys as read, so its drop-in is written only when one of them changed.
    read: Option<LogindKeys>,
}

/// The four actions and `SleepOperation`, as logind's drop-in holds them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct LogindKeys([Option<Action>; 4], Option<u8>);

/// The actions and sleep as logind and systemd-sleep have them now; None only without the
/// system bus.
pub async fn lid() -> Option<Lid> {
    let c = dbus::system().await.ok()?;
    let get = |k: &'static str| {
        let c = c.clone();
        async move {
            dbus::get::<String>(&c, LOGIND, LOGIND_PATH, LOGIND_MANAGER, k)
                .await
                .map(|s| Action::from_logind(&s))
                .map_err(|e| log::error!("logind {k}: {e}"))
                .ok()
        }
    };
    let can = |m: &'static str| {
        let c = c.clone();
        async move {
            let answer: zbus::Result<String> = async {
                dbus::proxy(&c, LOGIND, LOGIND_PATH, LOGIND_MANAGER)
                    .await?
                    .call(m, &())
                    .await
            }
            .await;
            answer
                .map(|a| crate::logind::can(&a))
                .map_err(|e| log::error!("logind {m}: {e}"))
                .unwrap_or(false)
        }
    };
    let ops = dbus::get::<Vec<String>>(&c, LOGIND, LOGIND_PATH, LOGIND_MANAGER, "SleepOperation")
        .await
        .map_err(|e| log::error!("logind SleepOperation: {e}"))
        .ok()
        .map(|ops| {
            SLEEP_OPS
                .iter()
                .enumerate()
                .filter(|(_, op)| ops.iter().any(|o| o == *op))
                .fold(0, |m, (i, _)| m | (1 << i))
        });
    let after = hibernate_delay();
    let mut l = Lid {
        battery: get("HandleLidSwitch").await,
        charging: get("HandleLidSwitchExternalPower").await,
        docked: get("HandleLidSwitchDocked").await,
        power_key: get("HandlePowerKey").await,
        sleep: Sleep {
            ops,
            hibernate_after: after,
            read_after: after,
            can_hibernate: can("CanHibernate").await,
            can_then_hibernate: can("CanSuspendThenHibernate").await,
            can_hybrid: can("CanHybridSleep").await,
        },
        read: None,
    };
    l.read = Some(l.logind_keys());
    Some(l)
}

/// `HibernateDelaySec` as systemd-sleep reads it: sleep.conf (the first found of /etc, /run,
/// /usr/local/lib and /usr/lib), then every sleep.conf.d's drop-ins in file-name order (one in
/// /etc hiding one of the same name further down); the last value that parses wins, as in
/// systemd's `config_parse_standard_file_with_dropins` (one that does not parse, an empty one
/// too, is skipped).
fn hibernate_delay() -> Delay {
    const DIRS: [&str; 4] = [
        "/etc/systemd",
        "/run/systemd",
        "/usr/local/lib/systemd",
        "/usr/lib/systemd",
    ];
    let main = DIRS
        .iter()
        .map(|d| std::path::Path::new(d).join("sleep.conf"))
        .find(|p| p.exists());
    let mut drop_ins = std::collections::BTreeMap::new();
    for d in DIRS.iter().rev() {
        let Ok(rd) = std::fs::read_dir(std::path::Path::new(d).join("sleep.conf.d")) else {
            continue;
        };
        for e in rd.flatten() {
            if e.path().extension().is_some_and(|x| x == "conf") {
                drop_ins.insert(e.file_name(), e.path());
            }
        }
    }
    let mut value = Delay::Unset;
    for f in main.into_iter().chain(drop_ins.into_values()) {
        let Ok(text) = std::fs::read_to_string(f) else {
            continue;
        };
        if let Some(v) = delay_in(&text) {
            value = v;
        }
    }
    value
}

/// The last `HibernateDelaySec` in one file's `[Sleep]` that parses (spaces round "=" allowed,
/// comments skipped).
fn delay_in(text: &str) -> Option<Delay> {
    let mut in_sleep = false;
    let mut value = None;
    for l in text.lines().map(str::trim) {
        if l.starts_with('#') || l.starts_with(';') {
            continue;
        }
        if l.starts_with('[') {
            in_sleep = l == "[Sleep]";
        } else if in_sleep
            && let Some((k, v)) = l.split_once('=')
            && k.trim() == "HibernateDelaySec"
            && let Some(d) = span(v)
        {
            value = Some(d);
        }
    }
    value
}

/// A systemd time span (systemd.time(7): "2h", "90min", "30s", "1h 30min", "7200" in seconds,
/// "infinity"); None for nothing or what does not read as one (systemd skips such a line).
fn span(s: &str) -> Option<Delay> {
    let rest = s.trim();
    if rest == "infinity" {
        return Some(Delay::Infinity);
    }
    span_secs(rest).map(Delay::Secs)
}

/// `span`'s seconds, for a finite span.
fn span_secs(s: &str) -> Option<u64> {
    let mut rest = s.trim();
    if rest.is_empty() {
        return None;
    }
    let mut total = 0.0;
    while !rest.is_empty() {
        let n_end = rest
            .find(|c: char| !(c.is_ascii_digit() || c == '.'))
            .unwrap_or(rest.len());
        let n: f64 = rest[..n_end].parse().ok()?;
        rest = rest[n_end..].trim_start();
        let u_end = rest
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(rest.len());
        let unit: f64 = match &rest[..u_end] {
            "" | "s" | "sec" | "second" | "seconds" => 1.0,
            "ms" | "msec" => 1e-3,
            "us" | "usec" | "µs" => 1e-6,
            "m" | "min" | "minute" | "minutes" => 60.0,
            "h" | "hr" | "hour" | "hours" => 3600.0,
            "d" | "day" | "days" => 86400.0,
            "w" | "week" | "weeks" => 604_800.0,
            "M" | "month" | "months" => 2_629_800.0,
            "y" | "year" | "years" => 31_557_600.0,
            _ => return None,
        };
        total += n * unit;
        rest = rest[u_end..].trim_start();
    }
    Some(total.round() as u64)
}

/// The logind drop-in kestrel writes for `l`: the keys logind gave (one it did not is left
/// out, never guessed).
pub fn lid_conf(l: &Lid) -> String {
    let mut out =
        "# Written by kestrel (Settings > Power). Loaded after the other drop-ins, so it \
                   wins.\n[Login]\n"
            .to_string();
    for (key, a) in [
        ("HandleLidSwitch", l.battery),
        ("HandleLidSwitchExternalPower", l.charging),
        ("HandleLidSwitchDocked", l.docked),
        ("HandlePowerKey", l.power_key),
    ] {
        if let Some(a) = a {
            out.push_str(&format!("{key}={}\n", a.logind()));
        }
    }
    if let Some(ops) = l.sleep.operations() {
        out.push_str(&format!("SleepOperation={ops}\n"));
    }
    out
}

/// The sleep.conf drop-in kestrel writes for `s`: the delay before hibernating as chosen
/// ("infinity" for the battery running low; none when unset).
pub fn sleep_conf(s: &Sleep) -> String {
    let mut out = "# Written by kestrel (Settings > Power). Loaded after the other drop-ins, so \
                   it wins.\n[Sleep]\n"
        .to_string();
    if let Some(v) = s.hibernate_after.conf() {
        out.push_str(&format!("HibernateDelaySec={v}\n"));
    }
    out
}

/// Writes the drop-ins given as its arguments ($1 logind's, $2 sleep.conf's; an empty one is
/// not written), each atomically (a hidden temporary in its own folder, which neither reads,
/// then renamed over it), then reloads logind. Exit 2: not written; 3: written, the reload
/// failed. The files' words come as arguments, never inside the script.
const WRITE_DROP_INS: &str = r#"
put() {
    mkdir -p "$1" && t=$(mktemp "$1/.50-kestrel.XXXXXX") || return 1
    if printf '%s' "$3" > "$t" && chmod 644 "$t" && mv -f "$t" "$1/$2"; then return 0; fi
    rm -f "$t"; return 1
}
if [ -n "$1" ]; then put /etc/systemd/logind.conf.d 50-kestrel-power.conf "$1" || exit 2; fi
if [ -n "$2" ]; then put /etc/systemd/sleep.conf.d 50-kestrel.conf "$2" || exit 2; fi
if [ -n "$1" ]; then systemctl reload systemd-logind || exit 3; fi
"#;

/// Saves what changed in `l` since it was read (asks for the administrator password once):
/// logind's drop-in when a lid, power button or sleep choice changed, then logind reloaded;
/// sleep.conf's when the delay did. Nothing else is written over.
pub async fn set_lid(l: Lid) -> Result<(), String> {
    // An empty argument: that drop-in is not written.
    let logind = if l.logind_changed() {
        lid_conf(&l)
    } else {
        String::new()
    };
    let sleep = if l.sleep.hibernate_after != l.sleep.read_after {
        sleep_conf(&l.sleep)
    } else {
        String::new()
    };
    if logind.is_empty() && sleep.is_empty() {
        return Ok(());
    }
    let out = tokio::process::Command::new("pkexec")
        .args(["/bin/sh", "-c", WRITE_DROP_INS, "kestrel", &logind, &sleep])
        .output()
        .await
        .map_err(|e| format!("The sleep settings were not changed: pkexec: {e}"))?;
    let why = String::from_utf8_lossy(&out.stderr)
        .lines()
        .rev()
        .find(|l| !l.trim().is_empty())
        .map(str::trim)
        .map(str::to_string);
    match out.status.code() {
        Some(0) => Ok(()),
        Some(3) => Err(format!(
            "Saved, but logind didn’t reload: {}",
            why.unwrap_or_else(|| "systemctl gave no reason".into())
        )),
        // pkexec's own: the password was not given, or not allowed.
        Some(126 | 127) => {
            Err("The sleep settings were not changed: the password was not given".into())
        }
        _ => Err(format!(
            "The sleep settings were not changed: {}",
            why.unwrap_or_else(|| "the files could not be written".into())
        )),
    }
}

impl Lid {
    /// Whether any of logind's keys differ from what was read.
    fn logind_changed(&self) -> bool {
        self.read != Some(self.logind_keys())
    }

    fn logind_keys(&self) -> LogindKeys {
        LogindKeys(
            [self.battery, self.charging, self.docked, self.power_key],
            self.sleep.ops,
        )
    }
}

#[cfg(test)]
mod lid_tests {
    use super::*;

    #[test]
    fn writes_the_drop_ins() {
        let l = Lid {
            battery: Some(Action::Sleep),
            charging: Some(Action::Nothing),
            docked: None,
            power_key: Some(Action::PowerOff),
            sleep: Sleep {
                ops: Some(0b1101),
                hibernate_after: Delay::Secs(7200),
                ..Sleep::default()
            },
            read: None,
        };
        let c = lid_conf(&l);
        assert!(c.contains("HandleLidSwitch=sleep\n"));
        assert!(c.contains("HandleLidSwitchExternalPower=ignore\n"));
        assert!(!c.contains("HandleLidSwitchDocked"));
        assert!(c.contains("HandlePowerKey=poweroff\n"));
        assert!(c.contains("SleepOperation=suspend-then-hibernate suspend hibernate\n"));
        let only = lid_conf(&Lid {
            sleep: l.sleep.with_then_hibernate(false),
            ..l
        });
        assert!(only.contains("SleepOperation=suspend hibernate\n"));
        assert!(sleep_conf(&l.sleep).contains("[Sleep]\nHibernateDelaySec=2h\n"));
        let low = Sleep {
            hibernate_after: Delay::Infinity,
            ..l.sleep
        };
        assert!(sleep_conf(&low).contains("HibernateDelaySec=infinity\n"));
    }

    #[test]
    fn reads_the_delay_as_systemd_does() {
        let d = |t: &str| delay_in(&format!("[Sleep]\n{t}\n"));
        assert_eq!(d("HibernateDelaySec=2h"), Some(Delay::Secs(7200)));
        assert_eq!(d("HibernateDelaySec = 90min"), Some(Delay::Secs(5400)));
        assert_eq!(d("HibernateDelaySec=1h 30min"), Some(Delay::Secs(5400)));
        assert_eq!(d("HibernateDelaySec=30s"), Some(Delay::Secs(30)));
        assert_eq!(d("HibernateDelaySec=7200"), Some(Delay::Secs(7200)));
        assert_eq!(d("HibernateDelaySec=infinity"), Some(Delay::Infinity));
        // Skipped, as systemd skips a line it can't parse.
        assert_eq!(d("HibernateDelaySec="), None);
        assert_eq!(d("HibernateDelaySec=2 fortnights"), None);
        assert_eq!(d("#HibernateDelaySec=2h"), None);
        assert_eq!(delay_in("[Login]\nHibernateDelaySec=2h\n"), None);
        // Written back as it was read, never rounded.
        assert_eq!(Delay::Secs(5430).conf().as_deref(), Some("5430s"));
        assert_eq!(Delay::Secs(5400).conf().as_deref(), Some("90min"));
    }
}
