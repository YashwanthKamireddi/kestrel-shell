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

/// "3 h 12 min", "45 min", "under a minute".
pub fn spoken(secs: u32) -> String {
    let m = secs / 60;
    match (m / 60, m % 60) {
        (0, 0) => "under a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn says_times_as_people_do() {
        assert_eq!(spoken(30), "under a minute");
        assert_eq!(spoken(45 * 60), "45 min");
        assert_eq!(spoken(3 * 3600 + 12 * 60), "3 h 12 min");
    }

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
}
