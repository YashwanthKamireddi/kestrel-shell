//! Settings › power: its page.

use super::*;

/// "30 min", "1 hour", "1 h 30 min".
pub(super) fn idle_time(secs: u64) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, m) => format!("{m} min"),
        (1, 0) => "1 hour".into(),
        (h, 0) => format!("{h} hours"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// The page on kestrel's own core.
pub(super) fn power_core(st: &State, cx: &Cx<'_>) -> Vec<crate::ui::core::View> {
    use super::kit::{choice_text, dropdown_text, group, row_of, segments, value_row};
    use crate::services::idle::Step;
    use crate::services::power::Profile;
    use crate::ui::core::label;
    let s = cx.scheme;
    let mut out = Vec::new();
    // With a battery, the mode in use is the row of the source the laptop is on (`by_source`).
    if let Some(p) = cx.power.profile.filter(|_| !cx.power.has_battery) {
        out.extend(group(
            s,
            None,
            vec![row_of(
                s,
                "Power mode",
                None,
                segments(
                    s,
                    &[Profile::PowerSaver, Profile::Balanced, Profile::Performance]
                        .map(|q| (q.label(), q == p, Message::Profile(q))),
                ),
            )],
        ));
    }
    if cx.power.has_battery {
        out.extend(by_source(st, cx));
        let mut rows = vec![value_row(
            s,
            "Charge",
            format!(
                "{:.0}%{}",
                cx.power.percent,
                if cx.power.full {
                    " · Full"
                } else if cx.power.charging {
                    " · Charging"
                } else if cx.power.held {
                    " · Charging on hold"
                } else {
                    ""
                }
            ),
        )];
        if let Some(h) = &st.health {
            rows.push(value_row(s, "Health", format!("{}% of new", h.percent)));
            if let Some(c) = h.cycles {
                rows.push(value_row(s, "Charge cycles", c.to_string()));
            }
        }
        if let Some((offered, now)) = &st.charging {
            let opts: Vec<(&str, bool, Message)> = offered
                .iter()
                .map(|c| (kept(c.label()), c == now, Message::Charging(*c)))
                .collect();
            rows.push(row_of(s, "Charging", None, segments(s, &opts)));
        }
        if let Some(l) = &st.low {
            let action = l.action.clone();
            let warn: Vec<(&str, bool, Message)> = [10u32, 15, 20, 25, 30]
                .into_iter()
                .map(|p| {
                    (
                        kept(format!("{p}%")),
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
            let suspend = matches!(l.action.as_str(), "Suspend" | "Sleep");
            let poweroff = l.action == "PowerOff";
            let mut ends = vec![
                (
                    "Power off",
                    poweroff,
                    Message::LowSet(l.warn_at, "PowerOff".into()),
                ),
                (
                    "Suspend",
                    suspend,
                    Message::LowSet(l.warn_at, "Suspend".into()),
                ),
            ];
            if !suspend && !poweroff {
                ends.push((kept(l.action.clone()), true, Message::DisplayTick));
            }
            rows.push(row_of(
                s,
                kept(format!("When it reaches {}%", l.action_at)),
                None,
                segments(s, &ends),
            ));
        }
        out.extend(group(s, Some("Battery"), rows));
    }
    const TIMES: [u64; 9] = [60, 120, 300, 600, 900, 1800, 2700, 3600, 5400];
    let mut rows = Vec::new();
    for (step, secs) in &st.idle {
        let Some(secs) = secs else { continue };
        let name = match step {
            Step::Lock => "Lock after",
            Step::ScreenOff => "Turn screen off after",
            Step::Suspend => "Suspend after",
        };
        let open = st.idle_open == Some(*step);
        rows.push(row_of(
            s,
            name,
            None,
            dropdown_text(
                s,
                idle_time(*secs),
                open,
                Message::IdleOpen((!open).then_some(*step)),
            ),
        ));
        if open {
            let mut times: Vec<u64> = TIMES.to_vec();
            if !times.contains(secs) {
                times.push(*secs);
                times.sort_unstable();
            }
            for t in times {
                rows.push(Some(
                    choice_text(s, idle_time(t), t == *secs, Message::Idle(*step, t))
                        .key(format!("{name}-{t}")),
                ));
            }
        }
    }
    out.extend(group(s, Some("When idle"), rows));
    if let Some(l) = st.lid {
        use crate::services::power::Action as A;
        let pick = |now: A,
                    choices: &[(&'static str, A)],
                    put: fn(&mut crate::services::power::Lid, A)| {
            let opts: Vec<(&str, bool, Message)> = choices
                .iter()
                .map(|(name, a)| {
                    let mut next = l;
                    put(&mut next, *a);
                    (*name, now == *a, Message::LidSet(next))
                })
                .collect();
            segments(s, &opts)
        };
        let lid_choices = [
            ("Suspend", A::Suspend),
            ("Lock", A::Lock),
            ("Nothing", A::Nothing),
        ];
        let key_choices = [
            ("Suspend", A::Suspend),
            ("Power off", A::PowerOff),
            ("Nothing", A::Nothing),
        ];
        out.extend(group(
            s,
            Some("Lid and power button"),
            vec![
                row_of(
                    s,
                    "Lid closed on battery",
                    None,
                    pick(l.battery, &lid_choices, |x, a| x.battery = a),
                ),
                row_of(
                    s,
                    "Lid closed while plugged in",
                    None,
                    pick(l.charging, &lid_choices, |x, a| x.charging = a),
                ),
                row_of(
                    s,
                    "Lid closed with a display connected",
                    None,
                    pick(l.docked, &lid_choices, |x, a| x.docked = a),
                ),
                row_of(
                    s,
                    "Power button",
                    None,
                    pick(l.power_key, &key_choices, |x, a| x.power_key = a),
                ),
            ],
        ));
    }
    if let Some(e) = &st.error {
        out.push(label(e.clone(), text::SMALL, s.bad));
    }
    out
}

/// Power by source (`[power]`, `app::power_source`): what plugging in and unplugging set. The
/// source the laptop is on shows what is in use now (a change there is kept for it when it is
/// left); the other shows what it will get.
fn by_source(st: &State, cx: &Cx<'_>) -> Option<crate::ui::core::View> {
    use super::kit::{group, row_of, segments, slider_row, switch};
    use crate::services::power::Profile;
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
            rows.push(row_of(
                s,
                mode_name,
                None,
                segments(
                    s,
                    &[Profile::PowerSaver, Profile::Balanced, Profile::Performance]
                        .map(|q| (q.label(), q == mode, Message::SourceProfile(battery, q))),
                ),
            ));
        }
    }
    let follows = cfg.plugged_in_brightness.is_some() || cfg.on_battery_brightness.is_some();
    rows.push(row_of(
        s,
        "Brightness by power source",
        Some("Each keeps the brightness last used on it"),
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
                    format!("{:.0}%", v * 100.0),
                    move |t| Message::SourceLight(battery, t, false),
                    Some(Message::SourceLight(battery, v, true)),
                ),
            ));
        }
    }
    if cx.power.profile.is_some() {
        let mut opts: Vec<(&str, bool, Message)> = [0u32, 10, 20, 30, 40]
            .into_iter()
            .map(|p| {
                (
                    if p == 0 {
                        "Never"
                    } else {
                        kept(format!("{p}%"))
                    },
                    cfg.saver_at == p,
                    Message::SaverAt(p),
                )
            })
            .collect();
        if ![0, 10, 20, 30, 40].contains(&cfg.saver_at) {
            opts.push((
                kept(format!("{}%", cfg.saver_at.min(100))),
                true,
                Message::SaverAt(cfg.saver_at),
            ));
        }
        rows.push(row_of(
            s,
            "Power saver on battery at",
            Some("Off again when plugged in"),
            segments(s, &opts),
        ));
    }
    group(s, Some("Plugged in and on battery"), rows)
}
