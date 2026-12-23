//! Power by source (Settings › Power, `[power]`): plugged in and on battery each set their own
//! power mode and, if chosen, brightness when the laptop changes to them, and power saver turns
//! on by itself at a chosen charge.
//!
//! Only a change acts, never a state: the source changing, or the charge crossing the line
//! (KDE PowerDevil and Windows' rule), so a mode chosen by hand afterwards is never flipped
//! back. What was in use on the source being left is kept for it (Windows keeps brightness per
//! source in its plan the same way), so a manual change while on battery is what the battery
//! gets the next time. Power saver turned on by the charge is not kept as the battery's choice.

use super::*;
use crate::config::PowerConfig;
use power::Profile;

/// What one power reading asks for.
#[derive(Debug, Default)]
pub(crate) struct Plan {
    /// Kept in `[power]` for the source just left: (key, value).
    pub remember: Vec<(&'static str, toml_edit::Item)>,
    pub profile: Option<Profile>,
    /// 0 to 1.
    pub brightness: Option<f32>,
    /// Power saver is now on by itself (true), or no longer (false).
    pub saver_by_itself: Option<bool>,
}

/// What `now` asks for after `before`. `by_itself`: power saver was turned on by the charge;
/// `live_brightness`: the screen's brightness now (0 to 1), if it has a backlight.
pub(crate) fn plan(
    before: &power::State,
    now: &power::State,
    cfg: &PowerConfig,
    by_itself: bool,
    live_brightness: Option<f32>,
) -> Plan {
    let mut p = Plan::default();
    // The first reading (the shell starting) and machines without a battery: nothing changes.
    if !before.has_battery || !now.has_battery {
        return p;
    }
    let saver_at = cfg.saver_at.min(100);
    let charge = now.percent.round() as u32;
    if before.on_battery != now.on_battery {
        let left = before.on_battery;
        let (mode_key, light_key) = PowerConfig::keys(left);
        if let Some(had) = before.profile
            && !(left && by_itself && had == Profile::PowerSaver)
            && had != cfg.profile(left)
        {
            p.remember.push((mode_key, toml_edit::value(had.as_str())));
        }
        if let (Some(kept), Some(b)) = (cfg.brightness(left), live_brightness) {
            let pct = (b * 100.0).round().clamp(1.0, 100.0) as u32;
            if pct != kept {
                p.remember
                    .push((light_key, toml_edit::value(i64::from(pct))));
            }
        }
        let to = now.on_battery;
        if now.profile.is_some() {
            p.profile = Some(cfg.profile(to));
        }
        p.brightness = cfg.brightness(to).map(|v| v.clamp(1, 100) as f32 / 100.0);
        let low = to && saver_at > 0 && charge <= saver_at;
        if low && now.profile.is_some() {
            p.profile = Some(Profile::PowerSaver);
        }
        p.saver_by_itself = Some(low);
        return p;
    }
    // On battery, the charge crossing the line: power saver, once.
    let crossed = now.on_battery
        && saver_at > 0
        && before.percent.round() as u32 > saver_at
        && charge <= saver_at;
    if crossed && now.profile.is_some_and(|m| m != Profile::PowerSaver) {
        p.profile = Some(Profile::PowerSaver);
        p.saver_by_itself = Some(true);
    } else if by_itself && now.profile.is_some_and(|m| m != Profile::PowerSaver) {
        // Another mode chosen since (here or elsewhere): it is the user's choice now.
        p.saver_by_itself = Some(false);
    }
    p
}

impl App {
    /// Carries out what the power reading now in `self.power` asks after `before` (`plan`).
    pub(crate) fn power_by_source(&mut self, before: &power::State) -> Task<Message> {
        let by_itself = crate::state::get(|s| s.power.saver_by_itself);
        let changed_source = before.has_battery && before.on_battery != self.power.on_battery;
        // Read only when it is needed (a source change with brightness kept per source).
        let live = if changed_source && self.config.power.brightness(before.on_battery).is_some() {
            power::brightness()
        } else {
            None
        };
        let p = plan(before, &self.power, &self.config.power, by_itself, live);
        if let Some(on) = p.saver_by_itself
            && on != by_itself
        {
            crate::state::update(|s| s.power.saver_by_itself = on);
        }
        let mut tasks = Vec::new();
        if let Some(m) = p.profile
            && self.power.profile != Some(m)
        {
            // Shown as asked at once; the daemon's next report is the truth again.
            self.power.profile = Some(m);
            tasks.push(Task::perform(power::set_profile(m), |r| {
                crate::app::route::failed("Power mode not changed", r)
            }));
        }
        if let Some(b) = p.brightness
            && power::brightness().is_some()
        {
            self.brightness = Some(b);
            tasks.push(Task::perform(power::set_brightness(b), |r| {
                crate::app::route::failed("Brightness not changed", r)
            }));
        }
        if !p.remember.is_empty() {
            let edits = p
                .remember
                .into_iter()
                .map(|(k, v)| config::Edit::new(&["power"], k, v))
                .collect();
            tasks.push(self.change(Change::Settings(edits)));
        }
        Task::batch(tasks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn nothing(p: &Plan) -> bool {
        p.remember.is_empty()
            && p.profile.is_none()
            && p.brightness.is_none()
            && p.saver_by_itself.is_none()
    }

    fn st(battery: bool, percent: f32, profile: Profile) -> power::State {
        power::State {
            has_battery: true,
            on_battery: battery,
            percent,
            profile: Some(profile),
            ..Default::default()
        }
    }

    #[test]
    fn the_defaults_are_the_old_rule() {
        let cfg = PowerConfig::default();
        let unplug = plan(
            &st(false, 80.0, Profile::Performance),
            &st(true, 80.0, Profile::Performance),
            &cfg,
            false,
            Some(0.5),
        );
        assert_eq!(unplug.profile, Some(Profile::Balanced));
        assert_eq!(
            unplug.brightness, None,
            "brightness is left alone by default"
        );
        assert!(unplug.remember.is_empty());
        let plug = plan(
            &st(true, 80.0, Profile::Balanced),
            &st(false, 80.0, Profile::Balanced),
            &cfg,
            false,
            None,
        );
        assert_eq!(plug.profile, Some(Profile::Performance));
    }

    #[test]
    fn nothing_happens_at_start_or_without_a_source_change() {
        let cfg = PowerConfig::default();
        let first = plan(
            &power::State::default(),
            &st(true, 50.0, Profile::Performance),
            &cfg,
            false,
            None,
        );
        assert!(nothing(&first));
        // A manual change on the same source is never fought.
        let same = plan(
            &st(true, 50.0, Profile::Balanced),
            &st(true, 49.0, Profile::Performance),
            &cfg,
            false,
            None,
        );
        assert!(nothing(&same));
    }

    #[test]
    fn a_manual_change_is_kept_for_its_source() {
        let cfg = PowerConfig {
            on_battery_brightness: Some(40),
            plugged_in_brightness: Some(90),
            ..PowerConfig::default()
        };
        // On battery the user chose power saver and 25 %: plugging in keeps both for the battery.
        let p = plan(
            &st(true, 60.0, Profile::PowerSaver),
            &st(false, 60.0, Profile::PowerSaver),
            &cfg,
            false,
            Some(0.25),
        );
        let keys: Vec<&str> = p.remember.iter().map(|(k, _)| *k).collect();
        assert_eq!(keys, ["on_battery", "on_battery_brightness"]);
        assert_eq!(p.remember[0].1.as_str(), Some("power-saver"));
        assert_eq!(p.remember[1].1.as_integer(), Some(25));
        assert_eq!(p.profile, Some(Profile::Performance));
        assert_eq!(p.brightness, Some(0.9));
    }

    #[test]
    fn power_saver_turns_on_once_at_the_charge_and_is_not_kept() {
        let cfg = PowerConfig {
            saver_at: 20,
            ..PowerConfig::default()
        };
        let cross = plan(
            &st(true, 21.0, Profile::Balanced),
            &st(true, 20.0, Profile::Balanced),
            &cfg,
            false,
            None,
        );
        assert_eq!(cross.profile, Some(Profile::PowerSaver));
        assert_eq!(cross.saver_by_itself, Some(true));
        // Below the line already: no second time (the user may have turned it off).
        let below = plan(
            &st(true, 19.0, Profile::Balanced),
            &st(true, 18.0, Profile::Balanced),
            &cfg,
            false,
            None,
        );
        assert_eq!(below.profile, None);
        // The charger: the plugged-in mode back, power saver not kept for the battery.
        let plug = plan(
            &st(true, 18.0, Profile::PowerSaver),
            &st(false, 18.0, Profile::PowerSaver),
            &cfg,
            true,
            None,
        );
        assert!(plug.remember.is_empty());
        assert_eq!(plug.profile, Some(Profile::Performance));
        assert_eq!(plug.saver_by_itself, Some(false));
        // Unplugged when already low: power saver at once.
        let unplug = plan(
            &st(false, 15.0, Profile::Performance),
            &st(true, 15.0, Profile::Performance),
            &cfg,
            false,
            None,
        );
        assert_eq!(unplug.profile, Some(Profile::PowerSaver));
        assert_eq!(unplug.saver_by_itself, Some(true));
    }
}
