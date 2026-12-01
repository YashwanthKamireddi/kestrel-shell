//! Readings from the system turned into what the shell shows: time and units, colours
//! (recolour), night light and quiet hours schedules, privacy history, audio changes, DDC.

use super::*;

/// How long a level set here stands over the sound server's readings: past the last of the
/// steps it is still answering, short enough that a change made elsewhere shows at once after.
const LEVEL_SETTLE: Duration = Duration::from_millis(400);

/// How long the in-use indicator stays after the last use ends.
const PRIVACY_HOLD: Duration = Duration::from_millis(1500);

impl App {
    /// The external monitor whose brightness the slider and keys set: the focused one, when it
    /// answers DDC/CI and the laptop screen is off.
    pub fn ddc_target(&self) -> Option<u32> {
        if self.outputs.iter().any(|o| o.name.starts_with("eDP")) {
            return None;
        }
        self.ddc
            .iter()
            .find(|d| d.connector == self.hypr.focused_monitor)
            .or(self.ddc.first())
            .map(|d| d.bus)
    }

    /// The time as the user wants it read ("14:05" or "2:05 PM").
    pub fn time_text(&self) -> String {
        match self.config.clock.format {
            config::ClockFormat::H24 if self.config.clock.seconds => {
                self.now.format("%H:%M:%S").to_string()
            }
            config::ClockFormat::H12 if self.config.clock.seconds => {
                self.now.format("%-I:%M:%S %p").to_string()
            }
            config::ClockFormat::H24 => self.now.format("%H:%M").to_string(),
            config::ClockFormat::H12 => self.now.format("%-I:%M %p").to_string(),
        }
    }

    /// A temperature (kept in °C) in the user's units, "21°".
    pub fn temp(&self, celsius: f32) -> String {
        self.config.weather_units.show(celsius)
    }

    /// What `bus` last reported as its artwork.
    pub(crate) fn pending_art(&self, bus: &str) -> Option<Option<String>> {
        self.reported_art.get(bus).cloned()
    }

    /// After every change: the in-use capsule follows what is in use (fading out when nothing
    /// is), and apps that stop using the camera or microphone are remembered for 10 minutes.
    /// `before`: the camera's, the microphone's and the screen's apps before the update.
    pub(crate) fn track_privacy(&mut self, before: &[Vec<String>; 3]) {
        let now = crate::modules::privacy::glyphs(self);
        // In use: shown now, with what is in use. Not any more: it stays `PRIVACY_HOLD` more
        // (`expire` takes it away), so a moment's use never blinks it in and out, as Android
        // keeps its indicator.
        if now.is_empty() {
            if self.privacy_on && self.privacy_hold.is_none() {
                self.privacy_hold = Some(Instant::now() + PRIVACY_HOLD);
            }
        } else {
            self.privacy_on = true;
            self.privacy_hold = None;
            self.privacy_glyphs = now;
        }
        let ended = |before: &[String], after: &[String], i: Icon, recent: &mut Vec<_>| {
            for a in before.iter().filter(|a| !after.contains(a)) {
                recent.retain(|(d, n, _): &(Icon, String, Instant)| !(*d == i && n == a));
                recent.insert(0, (i, a.clone(), Instant::now()));
            }
        };
        let now = [
            (self.camera_apps.clone(), Icon::Video),
            (self.audio.recording.clone(), Icon::Mic),
            (self.screen_apps.clone(), Icon::ScreenShare),
        ];
        for (was, (is, i)) in before.iter().zip(&now) {
            ended(was, is, *i, &mut self.privacy_recent);
        }
        // In use again: no longer "recent".
        self.privacy_recent.retain(|(d, n, t)| {
            t.elapsed() < Duration::from_secs(600)
                && !now.iter().any(|(is, i)| d == i && is.contains(n))
        });
        self.privacy_recent.truncate(8);
    }

    /// Apps that follow the desktop (GTK 4, Qt 6, Chromium, Firefox) read this through the
    /// portal: dark, kestrel's accent while it themes apps, and `[motion] reduce`.
    pub(crate) fn tell_appearance(&self) {
        let a = self.scheme.accent;
        services::portal::set_appearance(services::portal::Appearance {
            accent: self.config.theme_apps.then_some((
                f64::from(a.r),
                f64::from(a.g),
                f64::from(a.b),
            )),
            reduced_motion: self.config.motion.reduce,
            ..Default::default()
        });
    }

    /// The colours again (the accent chosen in Settings changed): worked out off the UI thread
    /// (Material's theme builder is the slow part), then applied by `Message::Recoloured`.
    pub fn recolour(&self) -> Task<Message> {
        let (seed, accent) = (self.seed, self.config.accent.clone());
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || colours(seed, accent.as_deref()))
                    .await
                    .ok()
            },
            Message::Recoloured,
        )
    }

    /// Puts colours worked out by `colours` in place: the shell's, the prompt process's (kept
    /// in state), the portal's, and the apps' when kestrel themes them.
    pub fn apply_colours(&mut self, used: Seed, scheme: Scheme) -> Task<Message> {
        self.scheme = scheme;
        // Kept for the prompt process, so its window has the shell's colours.
        crate::state::update(|s| {
            s.look = crate::state::Look {
                hue: used.hue,
                chroma: used.chroma,
                coverage: used.coverage,
                source: used.source,
            };
        });
        self.tell_appearance();
        // The apps' theme by its own actor: one apply at a time, the newest request next.
        crate::apptheme::request(crate::apptheme::Request {
            scheme,
            wallpaper: self
                .config
                .wallpaper
                .as_deref()
                .map(|p| config::expand(p).to_string_lossy().into_owned()),
            icons: self.config.look.icons.clone(),
            themed: self.config.theme_apps,
            frosted: self.config.material == config::Material::Frosted,
        });
        Task::none()
    }

    /// The night light schedule: on from sunset to sunrise (today's times from the weather).
    /// Night light by the sun (if scheduled): the change to make, if any.
    pub fn night_schedule(&mut self) -> Task<Message> {
        if !self.config.night_light_schedule {
            self.night_auto = None;
            return Task::none();
        }
        let Some(w) = &self.weather else {
            return Task::none();
        };
        let parse = |t: &str| chrono::NaiveTime::parse_from_str(t, "%H:%M").ok();
        let (Some(rise), Some(set)) = (parse(&w.sunrise), parse(&w.sunset)) else {
            return Task::none();
        };
        let now = self.now.time();
        let want = now >= set || now < rise;
        if self.night_auto != Some(want) {
            self.night_auto = Some(want);
            if self.night_light != want {
                self.night_light = want;
                crate::state::update(|s| s.toggles.night_light = want);
                let k = self.config.night_light_temperature;
                return Task::future(services::toggles::set_night_light(want, k)).discard();
            }
        }
        Task::none()
    }

    /// Quiet hours: do not disturb from `quiet_from` to `quiet_to` (across midnight too).
    pub fn quiet_schedule(&mut self) {
        let parse = |t: &Option<String>| {
            t.as_deref()
                .and_then(|t| chrono::NaiveTime::parse_from_str(t, "%H:%M").ok())
        };
        let (Some(from), Some(to)) = (parse(&self.config.quiet_from), parse(&self.config.quiet_to))
        else {
            self.quiet_auto = None;
            return;
        };
        let now = self.now.time();
        let want = if from <= to {
            now >= from && now < to
        } else {
            now >= from || now < to
        };
        if self.quiet_auto != Some(want) {
            self.quiet_auto = Some(want);
            if self.dnd != want {
                self.dnd = want;
                crate::state::update(|s| s.toggles.dnd = want);
            }
        }
    }

    pub(crate) fn audio_changed(&mut self, mut s: audio::State) {
        // A level just set here stands over the server's older readings until it settles
        // (`App::level_set`): the server answers each step of a drag in turn.
        if let Some((name, v, at)) = self.level_set.clone() {
            if at.elapsed() < LEVEL_SETTLE {
                for d in s.sinks.iter_mut().chain(s.sources.iter_mut()) {
                    if d.name == name {
                        d.volume = v;
                    }
                }
            } else {
                self.level_set = None;
            }
        }
        // Switching a Bluetooth card's mode removes its output and makes a new one: for a
        // moment the speaker is the only output, and the page drew exactly that (the device
        // list, the modes, balance and volume all jumping to the speaker's and back, under the user's
        // pointer). While the switch the user asked for is under way, the card's output and the new
        // mode stay shown; everything else updates. Done once the card's output is back and in
        // use, or after 4 s whatever happened.
        if let Some((card, mode, at)) = self.mode_switch.clone() {
            let back = s
                .sinks
                .iter()
                .any(|d| d.card == Some(card) && d.name == s.default_sink);
            if back || at.elapsed() > Duration::from_secs(4) {
                self.mode_switch = None;
            } else {
                s.sinks.clone_from(&self.audio.sinks);
                s.default_sink.clone_from(&self.audio.default_sink);
                if let Some(k) = s.cards.iter_mut().find(|k| k.index == card) {
                    k.active = mode;
                }
                self.audio = s;
                return;
            }
        }
        // Where sound goes, in the journal as it changes: with the Bluetooth lines, how long a
        // pair of headphones takes from connecting to playing.
        if s.default_sink != self.audio.default_sink {
            log::info!("sound: plays on {}", s.default_sink);
        }
        for d in &s.sinks {
            if !self.audio.sinks.iter().any(|o| o.name == d.name) {
                log::info!("sound: output {} appeared", d.name);
            }
        }
        for d in &self.audio.sinks {
            if !s.sinks.iter().any(|o| o.name == d.name) {
                log::info!("sound: output {} gone", d.name);
            }
        }
        // Sound moved to another output (headphones connected, a screen plugged in): the pop-up
        // says where it plays now. Not on the first reading, and not while a panel is open
        // (switched there, it already shows).
        let moved_to = (!self.audio.default_sink.is_empty()
            && s.default_sink != self.audio.default_sink
            && !self.panel.as_ref().is_some_and(|p| p.open))
        .then(|| s.sink().cloned())
        .flatten();
        let old = self.audio.sink().map(|d| (d.volume, d.muted));
        let new = s.sink().map(|d| (d.volume, d.muted));
        let same_device = self.audio.default_sink == s.default_sink;
        self.audio = s;
        if let Some(d) = moved_to {
            let icon = if d.headphones {
                Icon::Headphones
            } else {
                Icon::Speaker
            };
            let name = panels::control::sound::device_name(&d.description).to_string();
            self.show_event(PopUp::Output, icon, name, "Sound output".into());
        }
        if same_device
            && old.is_some()
            && let (Some(o), Some(n)) = (old, new)
            && ((o.0 - n.0).abs() > 0.004 || o.1 != n.1)
        {
            let d = self.audio.sink().cloned();
            let v = if n.1 { 0.0 } else { n.0 };
            // The real level (above 100 % with boost); the bar fills to its end at most.
            // Where it plays, so the level is known to be the headphones' or the speakers'.
            let of = d
                .as_ref()
                .map(|d| panels::control::sound::device_name(&d.description).to_string());
            self.show_volume(
                PopUp::Levels,
                panels::control::volume_icon(d.as_ref()),
                v,
                of,
            );
        }
    }
}

/// The shell's colours from the wallpaper's seed, or from the accent chosen in Settings (a
/// chosen colour counts as a wallpaper made of it: Material builds the accent): the seed used
/// and the scheme. Pure and slow-ish (Material's theme builder): call it off the UI thread.
pub(crate) fn colours(seed: Seed, accent: Option<&str>) -> (Seed, Scheme) {
    let used = match accent.and_then(|h| u32::from_str_radix(h.trim_start_matches('#'), 16).ok()) {
        Some(rgb) => Seed {
            source: Some(rgb),
            chroma: 0.2,
            coverage: 1.0,
            ..seed
        },
        None => seed,
    };
    (used, Scheme::dark(used))
}
