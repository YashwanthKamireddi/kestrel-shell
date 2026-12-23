//! Settings › Power, in two named groups: Battery (what plugging in and unplugging set, the
//! battery's limits) and When idle (the idle times, the lock before sleep, what sleep is, and
//! what the lid and the power button do). Preferences only: the charge, the power mode in use
//! and the battery's wear are the Desk's Power page's (DESIGN-SYSTEM §9 rule 7, §11).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::services::power::{Action as A, Charging, Delay, Lid, Profile};
use crate::ui::core::View;
use crate::ui::fmt;

/// The page: Battery (with a battery), When idle.
pub(super) fn power_core(st: &State, cx: &Cx<'_>) -> Vec<View> {
    use super::kit::group;
    let s = cx.scheme;
    let mut out = Vec::new();
    if cx.power.has_battery {
        let mut rows = by_source(st, cx);
        rows.extend(battery(st, s));
        out.extend(group(s, Some("Battery"), rows));
    }
    let mut idle = super::schema::rows(st, cx, super::IDLE);
    if cx.power.has_battery {
        idle.extend(super::schema::rows(st, cx, super::IDLE_BATTERY));
    }
    if let Some(l) = st.lid {
        idle.push(sleep(cx, l));
        idle.extend(lid(cx, l));
    }
    out.extend(group(s, Some("When idle"), idle));
    out
}

/// Power by source (`[power]`, `app::power_source`): what plugging in and unplugging set. The
/// source the laptop is on shows what is in use now (a change there is kept for it when it is
/// left); the other shows what it will get.
fn by_source(st: &State, cx: &Cx<'_>) -> Vec<Option<View>> {
    use super::kit::{row_of, segments, slider_row, switch};
    let s = cx.scheme;
    let cfg = &cx.config.power;
    let on_battery = cx.power.on_battery;
    let mut rows = Vec::new();
    for (battery, mode_name) in [
        (false, "Power mode while plugged in"),
        (true, "Power mode on battery"),
    ] {
        let mode = if battery == on_battery {
            cx.power.profile
        } else {
            Some(cfg.profile(battery))
        };
        if let Some(mode) = mode.filter(|_| cx.power.profile.is_some()) {
            // The source it is on sets the mode now (kept for it by `app::power_source`).
            let to = |q| {
                if battery == on_battery {
                    Message::Profile(q)
                } else {
                    Message::SourceProfile(battery, q)
                }
            };
            rows.push(row_of(
                s,
                mode_name,
                None,
                segments(
                    s,
                    &[Profile::PowerSaver, Profile::Balanced, Profile::Performance]
                        .map(|q| (q.label(), q == mode, to(q))),
                ),
            ));
        }
    }
    let follows = cfg.plugged_in_brightness.is_some() || cfg.on_battery_brightness.is_some();
    rows.push(row_of(
        s,
        "Brightness by power source",
        None,
        switch(s, follows, "source-lights", Message::SourceLights(!follows)),
    ));
    if follows {
        for (battery, name) in [
            (false, "Brightness while plugged in"),
            (true, "Brightness on battery"),
        ] {
            let kept = cfg.brightness(battery).unwrap_or(100).clamp(1, 100) as f32 / 100.0;
            let v = match (battery == on_battery, cx.light, st.source_light) {
                (true, crate::panels::cx::Light::Backlight(v), _) => v,
                (false, _, Some((b, v))) if b == battery => v,
                _ => kept,
            };
            rows.push(row_of(
                s,
                name,
                None,
                slider_row(
                    s,
                    v,
                    fmt::level(v).as_str().to_string(),
                    move |t| Message::SourceLight(battery, t, false),
                    Some(Message::SourceLight(battery, v, true)),
                ),
            ));
        }
    }
    if cx.power.profile.is_some() {
        rows.extend(super::schema::rows(st, cx, super::SAVER));
    }
    rows
}

/// A charging mode in words, its limit written as every percentage is.
fn charging_words(c: Charging) -> String {
    match c {
        Charging::Limit80 => format!("Stop at {}", fmt::percent(80.0).as_str()),
        Charging::Custom(n) => format!("Stop at {}", fmt::percent(f32::from(n)).as_str()),
        c => c.label(),
    }
}

/// The battery: how it charges, when it warns, what happens when it is nearly empty (UPower).
fn battery(st: &State, s: Scheme) -> Vec<Option<View>> {
    use super::kit::{row_of, segments};
    let mut rows = Vec::new();
    if let Some((offered, now)) = &st.charging {
        let opts: Vec<(&str, bool, Message)> = offered
            .iter()
            .map(|c| (kept(charging_words(*c)), c == now, Message::Charging(*c)))
            .collect();
        rows.push(row_of(s, "Charging", None, segments(s, &opts)));
    }
    if let Some(l) = &st.low {
        let action = l.action.clone();
        let warn: Vec<(&str, bool, Message)> = [10u32, 15, 20, 25, 30]
            .into_iter()
            .map(|p| {
                (
                    kept(fmt::percent(p as f32).as_str().to_string()),
                    l.warn_at == p,
                    Message::LowSet(p, action.clone()),
                )
            })
            .collect();
        rows.push(row_of(
            s,
            "Warn when battery is at",
            None,
            segments(s, &warn),
        ));
        // UPower's end actions, Hibernate where the machine can (or where it is set already).
        let now = match l.action.as_str() {
            "Sleep" => "Suspend",
            a => a,
        };
        let can_hibernate = st.lid.is_some_and(|l| l.sleep.can_hibernate);
        // In the power menu's words (`power::Action::label`): "Power off" and "Suspend" here
        // beside its "Shut down" and "Sleep" (CONSISTENCY-2026-12-16 C2).
        use crate::panels::power::Action as Menu;
        let mut ends: Vec<(&str, &str)> = vec![(Menu::ShutDown.label(), "PowerOff")];
        if can_hibernate || now == "Hibernate" {
            ends.push(("Hibernate", "Hibernate"));
        }
        ends.push((Menu::Sleep.label(), "Suspend"));
        if now == "HybridSleep" {
            ends.push(("Hybrid sleep", "HybridSleep"));
        }
        let mut opts: Vec<(&str, bool, Message)> = ends
            .iter()
            .map(|(name, a)| (*name, now == *a, Message::LowSet(l.warn_at, (*a).into())))
            .collect();
        if !ends.iter().any(|(_, a)| *a == now) {
            opts.push((
                kept(now.to_string()),
                true,
                Message::LowSet(l.warn_at, now.into()),
            ));
        }
        rows.push(row_of(
            s,
            kept(format!(
                "When it reaches {}",
                fmt::percent(l.action_at as f32).as_str()
            )),
            None,
            segments(s, &opts),
        ));
    }
    rows
}

/// The times sleep may last before the machine hibernates (`HibernateDelaySec`), in seconds.
const HIBERNATE_AFTER: [u64; 4] = [3600, 7200, 10_800, 21_600];
/// systemd's own delay without a battery when none is set (systemd-sleep.conf(5)).
const DEFAULT_AFTER_NO_BATTERY: u64 = 7200;

/// What sleep is (logind's `SleepOperation`, systemd-sleep's `HibernateDelaySec`): suspend
/// alone, or suspend, then hibernate after a while (or once the battery runs low). Only where
/// logind said what sleep is and the machine can suspend, then hibernate. A delay set by hand
/// is shown as it is (its own segment) and only a press writes another.
fn sleep(cx: &Cx<'_>, l: Lid) -> Option<View> {
    use super::kit::{row_of, segments};
    let s = cx.scheme;
    let sl = l.sleep;
    if !sl.known() || !sl.can_then_hibernate {
        return None;
    }
    let set = |on: bool, after: Delay| {
        let mut next = l;
        next.sleep = sl.with_then_hibernate(on);
        next.sleep.hibernate_after = after;
        Message::LidSet(next)
    };
    // In effect: with a battery and no delay, once the battery runs low (None); without a
    // battery and none set, systemd's 2 h.
    let effective = match sl.hibernate_after {
        Delay::Secs(secs) => Some(secs),
        Delay::Unset if !cx.power.has_battery => Some(DEFAULT_AFTER_NO_BATTERY),
        _ => None,
    };
    let on = sl.then_hibernate();
    let mut opts: Vec<(&str, bool, Message)> = vec![("Never", !on, set(false, sl.hibernate_after))];
    let mut times = HIBERNATE_AFTER.to_vec();
    if let Some(t) = effective.filter(|t| !times.contains(t)) {
        times.push(t);
        times.sort_unstable();
    }
    for t in times {
        let words = fmt::span(std::time::Duration::from_secs(t));
        // The one in effect keeps what is set (nothing written over it).
        let after = if effective == Some(t) {
            sl.hibernate_after
        } else {
            Delay::Secs(t)
        };
        opts.push((
            kept(words.as_str().to_string()),
            on && effective == Some(t),
            set(true, after),
        ));
    }
    if cx.power.has_battery {
        let after = if effective.is_none() {
            sl.hibernate_after
        } else {
            Delay::Infinity
        };
        opts.push(("Low battery", on && effective.is_none(), set(true, after)));
    }
    row_of(s, "Hibernate after sleeping", None, segments(s, &opts))
}

/// An action in words, for one set elsewhere that is none of the choices.
fn action_words(a: A) -> &'static str {
    match a {
        A::Sleep => "Sleep",
        A::Suspend => "Suspend only",
        A::Hibernate => "Hibernate",
        A::Lock => "Lock",
        A::PowerOff => crate::panels::power::Action::ShutDown.label(),
        A::Nothing => "Nothing",
        A::Other("hybrid-sleep") => "Hybrid sleep",
        A::Other("suspend-then-hibernate") => "Suspend, then hibernate",
        A::Other("reboot") => "Restart",
        A::Other("halt") => "Halt",
        A::Other("factory-reset") => "Factory reset",
        A::Other(other) => other,
    }
}

/// What closing the lid and pressing the power button do (logind). "Sleep" is the machine's
/// sleep (logind's "sleep", as Sleep above sets it); Hibernate where the machine can. A key
/// logind did not give has no row.
fn lid(cx: &Cx<'_>, l: Lid) -> Vec<Option<View>> {
    use super::kit::{row_of, segments};
    let s = cx.scheme;
    let hibernate = l.sleep.can_hibernate;
    // logind's plain "suspend" is the same sleep while sleep only suspends; else it is shown
    // as what it is, and a press of Suspend makes it the machine's sleep.
    let plain_is_sleep = !l.sleep.then_hibernate() && !l.sleep.hybrid();
    let row = |name: &str, now: Option<A>, choices: &[(&'static str, A)], put: fn(&mut Lid, A)| {
        let now = now?;
        let chosen = |a: A| now == a || (now == A::Suspend && a == A::Sleep && plain_is_sleep);
        let mut choices: Vec<(&'static str, A)> = choices
            .iter()
            .copied()
            .filter(|(_, a)| *a != A::Hibernate || hibernate)
            .collect();
        if !choices.iter().any(|(_, a)| chosen(*a)) {
            let words = match now {
                A::Suspend => "Suspend only",
                a => action_words(a),
            };
            choices.push((words, now));
        }
        let opts: Vec<(&str, bool, Message)> = choices
            .iter()
            .map(|(name, a)| {
                let mut next = l;
                put(&mut next, *a);
                (*name, chosen(*a), Message::LidSet(next))
            })
            .collect();
        row_of(s, name, None, segments(s, &opts))
    };
    let lid_choices = [
        ("Sleep", A::Sleep),
        ("Hibernate", A::Hibernate),
        ("Lock", A::Lock),
        ("Nothing", A::Nothing),
    ];
    let key_choices = [
        ("Sleep", A::Sleep),
        ("Hibernate", A::Hibernate),
        (crate::panels::power::Action::ShutDown.label(), A::PowerOff),
        ("Nothing", A::Nothing),
    ];
    vec![
        row("Lid closed on battery", l.battery, &lid_choices, |x, a| {
            x.battery = Some(a)
        }),
        row(
            "Lid closed while plugged in",
            l.charging,
            &lid_choices,
            |x, a| x.charging = Some(a),
        ),
        row(
            "Lid closed with a display connected",
            l.docked,
            &lid_choices,
            |x, a| x.docked = Some(a),
        ),
        row("Power button", l.power_key, &key_choices, |x, a| {
            x.power_key = Some(a)
        }),
    ]
}
