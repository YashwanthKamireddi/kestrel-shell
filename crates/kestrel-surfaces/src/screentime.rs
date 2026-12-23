//! Screen time (iOS's and Android's, p3dro's usage page): how long each app was in front, by
//! hour, today and on the days before. Time counts while an app has the focus and someone is
//! there: away (no input for `services::away::AWAY`) stops it and takes the last two minutes
//! back, so a locked or abandoned computer never counts. One small file per day under
//! `~/.local/state/kestrel/screentime/`, written once a minute when it changed.

use std::collections::BTreeMap;
use std::time::Instant;

/// Seconds an app was in front, by hour of the day.
pub type Hours = [u32; 24];

#[derive(Default, serde::Serialize, serde::Deserialize)]
struct File {
    apps: BTreeMap<String, Vec<u32>>,
}

pub struct Tracker {
    day: chrono::NaiveDate,
    apps: BTreeMap<String, Hours>,
    /// The app in front and since when it counts.
    current: Option<(String, Instant)>,
    /// The class last told (counted or not).
    focused: String,
    away: bool,
    dirty: bool,
}

fn dir() -> std::path::PathBuf {
    crate::config::state_dir().join("screentime")
}

fn path(day: chrono::NaiveDate) -> std::path::PathBuf {
    dir().join(format!("{}.json", day.format("%Y-%m-%d")))
}

/// Day `day`'s time by app, read from its file (empty when there is none).
pub fn read(day: chrono::NaiveDate) -> BTreeMap<String, Hours> {
    let Ok(text) = std::fs::read_to_string(path(day)) else {
        return BTreeMap::new();
    };
    let f: File = serde_json::from_str(&text).unwrap_or_default();
    f.apps
        .into_iter()
        .map(|(k, v)| {
            let mut h = [0u32; 24];
            for (i, s) in v.into_iter().take(24).enumerate() {
                h[i] = s;
            }
            (k, h)
        })
        .collect()
}

/// The whole of a day: every app's hours added up.
pub fn total(apps: &BTreeMap<String, Hours>) -> u32 {
    apps.values().flat_map(|h| h.iter()).sum()
}

impl Default for Tracker {
    fn default() -> Self {
        let day = chrono::Local::now().date_naive();
        Tracker {
            apps: read(day),
            day,
            current: None,
            focused: String::new(),
            away: false,
            dirty: false,
        }
    }
}

impl Tracker {
    /// Today's time by app, as counted up to now.
    pub fn today(&self) -> BTreeMap<String, Hours> {
        let mut apps = self.apps.clone();
        if let Some((class, since)) = &self.current {
            let hour = chrono::Timelike::hour(&chrono::Local::now()) as usize;
            apps.entry(class.clone()).or_insert([0; 24])[hour] += since.elapsed().as_secs() as u32;
        }
        apps
    }

    /// Adds the time since the last mark to the app in front, in this hour.
    fn mark(&mut self) {
        if let Some((class, since)) = &mut self.current {
            let secs = since.elapsed().as_secs() as u32;
            if secs > 0 {
                let hour = chrono::Timelike::hour(&chrono::Local::now()) as usize;
                self.apps.entry(class.clone()).or_insert([0; 24])[hour] += secs;
                *since = Instant::now();
                self.dirty = true;
            }
        }
    }

    /// The app in front now (its window class; empty: none).
    pub fn focus(&mut self, class: &str) {
        if class == self.focused {
            return;
        }
        self.mark();
        self.focused = class.to_string();
        self.current =
            (!class.is_empty() && !self.away).then(|| (class.to_string(), Instant::now()));
    }

    /// Away (no input for a while) or back.
    pub fn away(&mut self, away: bool) {
        if away == self.away {
            return;
        }
        if away {
            self.mark();
            // The quiet minutes before it said so were not use.
            if let Some((class, _)) = self.current.take() {
                let hour = chrono::Timelike::hour(&chrono::Local::now()) as usize;
                if let Some(h) = self.apps.get_mut(&class) {
                    h[hour] = h[hour].saturating_sub(crate::services::away::AWAY.as_secs() as u32);
                }
            }
        } else if !self.focused.is_empty() {
            self.current = Some((self.focused.clone(), Instant::now()));
        }
        self.away = away;
    }

    /// Once a minute: counted so far, a new day begun, written when it changed.
    pub fn tick(&mut self) {
        let today = chrono::Local::now().date_naive();
        self.mark();
        if today != self.day {
            self.save();
            self.day = today;
            self.apps.clear();
        }
        self.save();
    }

    fn save(&mut self) {
        if !self.dirty {
            return;
        }
        let f = File {
            apps: self
                .apps
                .iter()
                .map(|(k, v)| (k.clone(), v.to_vec()))
                .collect(),
        };
        let p = path(self.day);
        if let Ok(text) = serde_json::to_vec(&f) {
            // On the disk thread, never the UI's.
            crate::disk::write(move || {
                let _ = std::fs::create_dir_all(dir());
                let _ = crate::services::files::write_atomic(&p, &text);
            });
        }
        self.dirty = false;
    }
}

/// Break reminders (GNOME 48's Digital Wellbeing, DMS's BreakReminderService): after
/// `[screentime] break_after_minutes` of use without a break, one gentle reminder. A pause at
/// least `break_minutes` long is a break (away from the computer, or the computer asleep), and
/// the count starts again. Times are wall-clock seconds, so a laptop asleep (when the
/// monotonic clock stands still) counts as the pause it was.
#[derive(Debug, Default)]
pub struct Breaks {
    /// When this stretch of use began; none until the first minute counted.
    since: Option<u64>,
    /// When the input stopped, while away (`services::away::AWAY` before away was said).
    away_from: Option<u64>,
    /// The last minute's tick: a longer gap than a break is the computer asleep.
    last_tick: Option<u64>,
    /// No reminder before this: one shown (asked again after `SNOOZE` if left unanswered) or
    /// snoozed.
    not_before: u64,
}

/// How long Snooze holds the reminder off (its button says so).
pub const SNOOZE: u64 = 10 * 60;

impl Breaks {
    /// Away (no input for `AWAY`) or back. Back after a pause of at least `brk` seconds: that
    /// was a break, and the count starts again.
    pub fn away(&mut self, away: bool, now: u64, brk: u64) {
        if away {
            let quiet = crate::services::away::AWAY.as_secs();
            self.away_from.get_or_insert(now.saturating_sub(quiet));
        } else if let Some(from) = self.away_from.take()
            && now.saturating_sub(from) >= brk
        {
            self.rested(now);
        }
    }

    /// Once a minute: whether the reminder shows now, after `after` seconds of use (0: off)
    /// with breaks of `brk`. `held`: nothing interrupts now (game mode, a shared screen, a
    /// fullscreen video); it waits until that ends.
    pub fn due(&mut self, now: u64, after: u64, brk: u64, held: bool) -> bool {
        let slept = self
            .last_tick
            .replace(now)
            .is_some_and(|t| now.saturating_sub(t) >= brk);
        if after == 0 {
            self.since = None;
            return false;
        }
        if slept {
            self.rested(now);
        }
        // Away: no use to count (the pause is judged when the person is back).
        if self.away_from.is_some() {
            return false;
        }
        let since = *self.since.get_or_insert(now);
        if held || now < self.not_before || now.saturating_sub(since) < after {
            return false;
        }
        // Shown: asked again after a snooze's time unless answered.
        self.not_before = now + SNOOZE;
        true
    }

    /// Snooze: asked again in `SNOOZE`.
    pub fn snooze(&mut self, now: u64) {
        self.not_before = now + SNOOZE;
    }

    /// Done (the break taken, or about to be): the count starts again now.
    pub fn done(&mut self, now: u64) {
        self.rested(now);
    }

    fn rested(&mut self, now: u64) {
        self.since = Some(now);
        self.not_before = 0;
    }
}

/// Now, in wall-clock seconds (what `Breaks` counts in).
pub fn wall_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn away_stops_counting_and_takes_the_quiet_minutes_back() {
        let mut t = Tracker {
            apps: BTreeMap::new(),
            ..Tracker::default()
        };
        t.focus("kitty");
        let hour = chrono::Timelike::hour(&chrono::Local::now()) as usize;
        t.apps.insert("kitty".into(), {
            let mut h = [0; 24];
            h[hour] = 600;
            h
        });
        t.away(true);
        assert!(t.current.is_none());
        assert_eq!(t.apps["kitty"][hour], 480);
        t.away(false);
        assert!(t.current.is_some());
    }

    const MIN: u64 = 60;

    /// Ticks once a minute from `from` to `to`, returning the minutes (from `from`) at which
    /// the reminder showed.
    fn run(b: &mut Breaks, from: u64, to: u64, held: impl Fn(u64) -> bool) -> Vec<u64> {
        (from..=to)
            .filter(|m| b.due(m * MIN, 50 * MIN, 5 * MIN, held(*m)))
            .map(|m| m - from)
            .collect()
    }

    /// After 50 minutes of use one reminder; unanswered, it comes back after a snooze's time.
    #[test]
    fn reminds_after_continuous_use() {
        let mut b = Breaks::default();
        assert_eq!(run(&mut b, 1000, 1070, |_| false), [50, 60, 70]);
    }

    /// Off (0 minutes): never.
    #[test]
    fn off_never_reminds() {
        let mut b = Breaks::default();
        assert!((0..200).all(|m| !b.due(m * MIN, 0, 5 * MIN, false)));
    }

    /// A pause as long as a break, away from the computer or with it asleep, starts the count
    /// again; a shorter one does not.
    #[test]
    fn a_long_enough_pause_is_a_break() {
        let mut b = Breaks::default();
        assert!(run(&mut b, 0, 40, |_| false).is_empty());
        // Away for 3 minutes (said 2 minutes after the input stopped): not a break.
        b.away(true, 42 * MIN, 5 * MIN);
        b.away(false, 43 * MIN, 5 * MIN);
        assert_eq!(run(&mut b, 44, 50, |_| false), [6]);
        // Away for 7 minutes: a break; 50 more minutes until the next.
        b.away(true, 52 * MIN, 5 * MIN);
        b.away(false, 57 * MIN, 5 * MIN);
        assert_eq!(run(&mut b, 57, 107, |_| false), [50]);
        // Asleep for an hour (no ticks): a break as well.
        let mut b = Breaks::default();
        assert!(run(&mut b, 0, 45, |_| false).is_empty());
        assert!(run(&mut b, 105, 150, |_| false).is_empty());
        assert_eq!(run(&mut b, 151, 155, |_| false), [4]);
    }

    /// Snooze holds it off ten minutes; Done starts the count again.
    #[test]
    fn snooze_and_done() {
        let mut b = Breaks::default();
        assert_eq!(run(&mut b, 0, 50, |_| false), [50]);
        b.snooze(53 * MIN);
        assert_eq!(run(&mut b, 51, 63, |_| false), [12]);
        b.done(63 * MIN);
        assert_eq!(run(&mut b, 64, 113, |_| false), [49]);
    }

    /// Game mode, a shared screen or a fullscreen video hold it until they end; then it shows.
    #[test]
    fn waits_while_held() {
        let mut b = Breaks::default();
        assert_eq!(run(&mut b, 0, 80, |m| m < 75), [75]);
    }
}
