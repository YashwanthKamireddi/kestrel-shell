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
        // The focused monitor's own, or none (its picture is dimmed then): never another
        // monitor's (QA 2026-12-05).
        self.ddc
            .iter()
            .find(|d| d.connector == self.hypr.focused_monitor)
            .map(|d| d.bus)
    }

    /// What `bus` last reported as its artwork.
    pub(crate) fn pending_art(&self, bus: &str) -> Option<Option<String>> {
        self.reported_art.get(bus).cloned()
    }

    /// After every change: the in-use capsule follows what is in use (gone a moment after
    /// nothing is), and apps that stop using the camera or microphone are remembered for 10 minutes.
    /// `before`: the camera's, the microphone's and the screen's apps before the update.
    pub(crate) fn track_privacy(&mut self, before: &[Vec<String>; 3]) {
        let now = crate::modules::privacy::glyphs(&crate::app::cx::bar(self));
        // In use: shown now, with what is in use. Not any more: it stays `PRIVACY_HOLD` more
        // (`expire` takes it away), so a moment's use never blinks it in and out, as Android
        // keeps its indicator.
        if now.is_empty() {
            if self.privacy.on && self.privacy.hold.is_none() {
                self.privacy.hold = Some(Instant::now() + PRIVACY_HOLD);
            }
        } else {
            self.privacy.on = true;
            self.privacy.hold = None;
            self.privacy.glyphs = now;
        }
        let ended = |before: &[String], after: &[String], i: Icon, recent: &mut Vec<_>| {
            for a in before.iter().filter(|a| !after.contains(a)) {
                recent.retain(|(d, n, _): &(Icon, String, Instant)| !(*d == i && n == a));
                recent.insert(0, (i, a.clone(), Instant::now()));
            }
        };
        let now = [
            (self.privacy.camera.clone(), Icon::Video),
            (self.audio.recording.clone(), Icon::Mic),
            (self.privacy.screen.clone(), Icon::ScreenShare),
        ];
        for (was, (is, i)) in before.iter().zip(&now) {
            ended(was, is, *i, &mut self.privacy.recent);
        }
        // In use again: no longer "recent".
        self.privacy.recent.retain(|(d, n, t)| {
            t.elapsed() < Duration::from_secs(600)
                && !now.iter().any(|(is, i)| d == i && is.contains(n))
        });
        self.privacy.recent.truncate(8);
        self.tell_muted_mic(&before[1]);
    }

    /// An app began recording from a muted microphone: a notice says it hears nothing, with
    /// Unmute (ChromeOS's privacy hub tells of an app starting on a muted microphone; KDE's
    /// muted-microphone reminder, once per muted spell). Not for an app already recording when
    /// the microphone was muted: muting in a call is the user's own doing. The notice goes once none
    /// hears nothing (unmuted, or the apps stopped), and each app is told once until the
    /// microphone is on again.
    fn tell_muted_mic(&mut self, recording_before: &[String]) {
        let deaf: Vec<String> = self
            .audio
            .hearing_nothing()
            .into_iter()
            .map(str::to_string)
            .collect();
        if self.audio.source().is_none_or(|m| !m.muted) && deaf.is_empty() {
            self.privacy.muted_told.clear();
        }
        // The first picture (kestrel started again, PipeWire back): what records already is
        // only noted, a call muted on purpose is not told after every restart.
        let known = std::mem::replace(&mut self.privacy.mics_known, !self.audio.sources.is_empty());
        if !known {
            self.privacy.muted_told.extend(deaf);
            return;
        }
        if deaf.is_empty() {
            if let Some(id) = self.privacy.muted_notice.take() {
                self.notify(services::notifications::Event::Closed(id));
            }
            return;
        }
        let new: Vec<String> = deaf
            .iter()
            .filter(|a| !recording_before.contains(a) && !self.privacy.muted_told.contains(a))
            .cloned()
            .collect();
        if new.is_empty() {
            return;
        }
        self.privacy.muted_told.extend(new);
        let body = format!(
            "{} {} using it and {} nothing.",
            and_list(&deaf),
            if deaf.len() == 1 { "is" } else { "are" },
            if deaf.len() == 1 { "hears" } else { "hear" },
        );
        self.privacy.muted_notice = self.say(Said::MicMuted(Notice {
            icon: Some(Icon::MicOff),
            actions: vec![("kestrel-mic-on".into(), "Unmute".into())],
            replaces: self.privacy.muted_notice,
            ..Notice::new("Microphone is muted", body)
        }));
    }

    /// Apps that follow the desktop (GTK 4, Qt 6, Chromium, Firefox) read this through the
    /// portal: dark, and kestrel's accent while it themes apps.
    pub(crate) fn tell_appearance(&self) {
        let a = self.scheme.accent;
        services::portal::set_appearance(services::portal::Appearance {
            accent: self.config.theme_apps.then_some((
                f64::from(a.r),
                f64::from(a.g),
                f64::from(a.b),
            )),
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
        // The shell's frost over this wallpaper (`theme::material`): every surface's from the
        // next sync (the strips' and the bar's hashes take the colour).
        let tint = crate::theme::material::frost_tint(&scheme, self.backdrop);
        crate::theme::material::set_tint(tint);
        log::info!("frost: the shell's tint {tint:.2} over the wallpaper");
        // Kept for the prompt process, so its window has the shell's colours and frost.
        crate::state::update(|s| {
            s.look = crate::state::Look {
                hue: used.hue,
                chroma: used.chroma,
                coverage: used.coverage,
                source: used.source,
                tint: Some(tint),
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
            self.switches.night_auto = None;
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
        if self.switches.night_auto != Some(want) {
            self.switches.night_auto = Some(want);
            if self.switches.night_light != want {
                self.switches.night_light = want;
                crate::state::update(|s| s.toggles.night_light = want);
                let k = self.config.night_light_temperature;
                return Task::perform(services::toggles::set_night_light(want, k), move |r| {
                    Message::TintDone(
                        if want {
                            "Night light not on"
                        } else {
                            "Night light not off"
                        },
                        r,
                    )
                });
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
            self.switches.quiet_auto = None;
            return;
        };
        let now = self.now.time();
        let want = if from <= to {
            now >= from && now < to
        } else {
            now >= from || now < to
        };
        if self.switches.quiet_auto != Some(want) {
            self.switches.quiet_auto = Some(want);
            if self.switches.dnd != want {
                self.switches.dnd = want;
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
        // Nothing here pops up: the volume and the microphone are said in the island for the user's
        // keys and the bar's wheel (`Said::Volume`, `Said::Mic`), read from this state
        // as it is drawn; a change made anywhere else (an app, a headset plugged into the same
        // output, the sound server putting a level back, the Desk) shows where it lives
        // (DESIGN-v2 §12 rule 3).
        self.audio = s;
    }
}

/// The shell's colours from the wallpaper's seed, or from the accent chosen in Settings (a
/// chosen colour counts as a wallpaper made of it: Material builds the accent): the seed used
/// and the scheme. Pure and slow-ish (Material's theme builder): call it off the UI thread.
pub(crate) fn colours(seed: Seed, accent: Option<&str>) -> (Seed, Scheme) {
    // "wallpaper:N": the wallpaper's Nth colour (it follows the wallpaper; past its choices,
    // the wallpaper's own); else a colour, "#rrggbb".
    let chosen = accent.and_then(|a| match a.strip_prefix("wallpaper:") {
        Some(n) => n
            .parse::<usize>()
            .ok()
            .and_then(|n| seed.choices().get(n).copied()),
        None => u32::from_str_radix(a.trim_start_matches('#'), 16).ok(),
    });
    let used = match chosen {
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

/// Names as a sentence lists them: "Zoom", "Zoom and Discord", "Zoom, OBS and Discord".
fn and_list(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}
