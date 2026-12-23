//! A timer, a stopwatch, alarms and a focus session, as Desk › Now (their home) and the
//! island's ring show them: one timer, one stopwatch and one focus session at a time, a few
//! alarms. Everything is kept as
//! wall-clock times (milliseconds since 1970) in state.toml's `[clocks]`, so a restarted shell
//! and a machine woken from sleep both read the right time left; the end is one wake at its
//! time (`services::clock::wall_at`), never a poll. Pure: parsing and arithmetic, no UI.

use serde::{Deserialize, Serialize};

/// At most this many alarms (a new one past it takes the latest one's place).
pub const MAX_ALARMS: usize = 5;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Clocks {
    pub timer: Option<Timer>,
    pub stopwatch: Option<Stopwatch>,
    /// Soonest first.
    pub alarms: Vec<Alarm>,
    /// A focus session (`kestrel focus 50m`, docs/research/PRODUCTIVITY-2026-12-14.md gap 10).
    pub focus: Option<Focus>,
}

/// A focus session: one countdown that, until `end`, holds the notifications as Do not disturb
/// does (an agent's "needs you" still comes through) and hides the bar's badges. Its own end,
/// apart from Do not disturb's: a Do not disturb set before it is never touched, so it stays as
/// it was. It ends with the break card.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Focus {
    /// How long it was set for.
    pub total: u64,
    /// When it ends, while running.
    pub end: u64,
    /// What is left, while paused (a break taken in it: nothing is held meanwhile).
    pub paused: Option<u64>,
}

impl Focus {
    pub fn left(&self, now: u64) -> u64 {
        self.paused.unwrap_or_else(|| self.end.saturating_sub(now))
    }
}

/// A countdown: running towards `end`, or paused with `left` to go.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Timer {
    /// How long it was set for.
    pub total: u64,
    /// When it ends, while running.
    pub end: u64,
    /// What is left, while paused.
    pub paused: Option<u64>,
}

/// A count up: from `start` while running (moved on by each pause), or stopped at `paused`.
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Stopwatch {
    pub start: u64,
    pub paused: Option<u64>,
    /// The time shown at each lap, in order.
    pub laps: Vec<u64>,
}

/// An alarm at a time of day: when it rings (the next time the clock shows it).
#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(default)]
pub struct Alarm {
    pub at: u64,
}

/// One of the four.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Timer,
    Stopwatch,
    Alarm,
    Focus,
}

/// What can be asked of them (the launcher, the card's buttons, `kestrel timer …`).
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    /// A timer for this many milliseconds.
    Timer(u64),
    Stopwatch,
    /// An alarm at this time of day (hour, minute).
    Alarm(u32, u32),
    /// A focus session for this many milliseconds.
    Focus(u64),
    Pause(Which),
    Resume(Which),
    Cancel(Which),
    /// The alarm set for this time (ms since 1970), whichever of them it is (Desk › Now ends
    /// each by its own button).
    CancelAlarm(u64),
    Lap,
}

/// The wall clock now, in milliseconds since 1970.
pub fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Timer {
    pub fn left(&self, now: u64) -> u64 {
        self.paused.unwrap_or_else(|| self.end.saturating_sub(now))
    }
}

impl Stopwatch {
    pub fn elapsed(&self, now: u64) -> u64 {
        self.paused
            .unwrap_or_else(|| now.saturating_sub(self.start))
    }
}

impl Clocks {
    /// Whether `w` is there now (an alarm: any).
    pub fn has(&self, w: Which) -> bool {
        match w {
            Which::Timer => self.timer.is_some(),
            Which::Stopwatch => self.stopwatch.is_some(),
            Which::Alarm => !self.alarms.is_empty(),
            Which::Focus => self.focus.is_some(),
        }
    }

    /// A focus session is under way (and not paused).
    pub fn focusing(&self) -> bool {
        self.focus.as_ref().is_some_and(|f| f.paused.is_none())
    }

    /// The soonest wall-clock time something rings: the running timer's end, the first alarm,
    /// the focus session's end.
    pub fn next_due(&self) -> Option<u64> {
        let timer = self
            .timer
            .as_ref()
            .filter(|t| t.paused.is_none())
            .map(|t| t.end);
        timer
            .into_iter()
            .chain(self.alarms.first().map(|a| a.at))
            .chain(
                self.focus
                    .as_ref()
                    .filter(|f| f.paused.is_none())
                    .map(|f| f.end),
            )
            .min()
    }

    /// What counts by the second now (the island's figures change each second only then):
    /// the phase of each count's seconds, in ms (the timer's and the focus session's ends, the
    /// stopwatch's start), each once, so every count's figures change exactly as its whole
    /// second passes (one phase for all made the others' figures up to a second late).
    pub fn ticking(&self) -> Vec<u64> {
        let timer = self
            .timer
            .as_ref()
            .filter(|t| t.paused.is_none())
            .map(|t| t.end % 1000);
        let watch = self
            .stopwatch
            .as_ref()
            .filter(|w| w.paused.is_none())
            .map(|w| w.start % 1000);
        let focus = self
            .focus
            .as_ref()
            .filter(|f| f.paused.is_none())
            .map(|f| f.end % 1000);
        let mut v: Vec<u64> = [timer, focus, watch].into_iter().flatten().collect();
        v.sort_unstable();
        v.dedup();
        v
    }

    /// Does `ask` at `now`; `local` turns an alarm's time of day into when it next rings.
    /// Returns whether anything changed.
    pub fn apply(&mut self, ask: &Ask, now: u64, local: impl Fn(u32, u32) -> Option<u64>) -> bool {
        let before = self.clone();
        match ask {
            Ask::Timer(ms) => {
                self.timer = Some(Timer {
                    total: *ms,
                    end: now + ms,
                    paused: None,
                });
            }
            Ask::Focus(ms) => {
                self.focus = Some(Focus {
                    total: *ms,
                    end: now + ms,
                    paused: None,
                });
            }
            Ask::Stopwatch => {
                self.stopwatch = Some(Stopwatch {
                    start: now,
                    ..Stopwatch::default()
                });
            }
            Ask::Alarm(h, m) => {
                if let Some(at) = local(*h, *m)
                    && !self.alarms.iter().any(|a| a.at == at)
                {
                    self.alarms.push(Alarm { at });
                    self.alarms.sort_by_key(|a| a.at);
                    self.alarms.truncate(MAX_ALARMS);
                }
            }
            Ask::Pause(Which::Timer) => {
                if let Some(t) = &mut self.timer
                    && t.paused.is_none()
                {
                    t.paused = Some(t.end.saturating_sub(now));
                }
            }
            Ask::Resume(Which::Timer) => {
                if let Some(t) = &mut self.timer
                    && let Some(left) = t.paused.take()
                {
                    t.end = now + left;
                }
            }
            Ask::Pause(Which::Stopwatch) => {
                if let Some(w) = &mut self.stopwatch
                    && w.paused.is_none()
                {
                    w.paused = Some(now.saturating_sub(w.start));
                }
            }
            Ask::Resume(Which::Stopwatch) => {
                if let Some(w) = &mut self.stopwatch
                    && let Some(e) = w.paused.take()
                {
                    w.start = now.saturating_sub(e);
                }
            }
            Ask::Lap => {
                if let Some(w) = &mut self.stopwatch {
                    let e = w.elapsed(now);
                    w.laps.push(e);
                }
            }
            Ask::Cancel(Which::Timer) => self.timer = None,
            Ask::Cancel(Which::Stopwatch) => self.stopwatch = None,
            Ask::Cancel(Which::Focus) => self.focus = None,
            // The next alarm (`alarm cancel`).
            Ask::Cancel(Which::Alarm) => {
                if !self.alarms.is_empty() {
                    self.alarms.remove(0);
                }
            }
            Ask::CancelAlarm(at) => self.alarms.retain(|a| a.at != *at),
            // A focus session paused is a break: nothing is held until it goes on.
            Ask::Pause(Which::Focus) => {
                if let Some(f) = &mut self.focus
                    && f.paused.is_none()
                {
                    f.paused = Some(f.end.saturating_sub(now));
                }
            }
            Ask::Resume(Which::Focus) => {
                if let Some(f) = &mut self.focus
                    && let Some(left) = f.paused.take()
                {
                    f.end = now + left;
                }
            }
            Ask::Pause(Which::Alarm) | Ask::Resume(Which::Alarm) => {}
        }
        *self != before
    }

    /// Takes what is due at `now` away and says what it was.
    pub fn take_due(&mut self, now: u64) -> Due {
        let timer = match &self.timer {
            Some(t) if t.paused.is_none() && t.end <= now => self.timer.take().map(|t| t.total),
            _ => None,
        };
        let (due, later): (Vec<Alarm>, Vec<Alarm>) =
            self.alarms.drain(..).partition(|a| a.at <= now);
        self.alarms = later;
        let focus = match &self.focus {
            Some(f) if f.paused.is_none() && f.end <= now => self.focus.take().map(|f| f.total),
            _ => None,
        };
        Due {
            timer,
            alarms: due.into_iter().map(|a| a.at).collect(),
            focus,
        }
    }
}

/// What fell due (`Clocks::take_due`).
#[derive(Debug, Default, PartialEq)]
pub struct Due {
    /// The timer, with how long it was set for.
    pub timer: Option<u64>,
    /// The alarms, with when each was.
    pub alarms: Vec<u64>,
    /// The focus session, with how long it was set for.
    pub focus: Option<u64>,
}

impl Due {
    pub fn is_empty(&self) -> bool {
        self.timer.is_none() && self.alarms.is_empty() && self.focus.is_none()
    }
}

/// What was typed, read as a request: "timer 25m", "timer 1h30", "timer 90s", "timer 10"
/// (minutes), "stopwatch", "alarm 7:30", "alarm 7", "alarm 6:45pm", "alarm 19:05",
/// "focus 50m"; also "timer pause", "timer cancel", "stopwatch lap", "focus stop"… None when it
/// is none of these.
pub fn parse(q: &str) -> Option<Ask> {
    let q = q.trim().to_lowercase();
    let mut words = q.splitn(2, char::is_whitespace);
    let head = words.next()?;
    let rest = words.next().map_or("", str::trim);
    let which = match head {
        "timer" => Which::Timer,
        "stopwatch" => Which::Stopwatch,
        "alarm" => Which::Alarm,
        // A focus session's "stop" ends it; "pause" is a break in it.
        "focus" => {
            return match rest {
                "stop" | "end" | "cancel" | "off" => Some(Ask::Cancel(Which::Focus)),
                "pause" => Some(Ask::Pause(Which::Focus)),
                "resume" | "continue" => Some(Ask::Resume(Which::Focus)),
                _ => duration(rest).map(Ask::Focus),
            };
        }
        _ => return None,
    };
    // "stop" ends, as it ends a focus session; "pause" pauses (one meaning per word, A9).
    match rest {
        "pause" => return Some(Ask::Pause(which)),
        "resume" | "continue" => return Some(Ask::Resume(which)),
        "stop" | "end" | "cancel" | "reset" | "off" => return Some(Ask::Cancel(which)),
        "lap" if which == Which::Stopwatch => return Some(Ask::Lap),
        _ => {}
    }
    match which {
        Which::Timer => duration(rest).map(Ask::Timer),
        Which::Stopwatch => rest.is_empty().then_some(Ask::Stopwatch),
        Which::Alarm => time_of_day(rest).map(|(h, m)| Ask::Alarm(h, m)),
        Which::Focus => None,
    }
}

/// `a` as a line `parse` reads back (what the Command surface keeps to repeat it), for the asks
/// that start something.
pub fn line(a: &Ask) -> Option<String> {
    let len = |ms: u64| {
        if ms.is_multiple_of(60_000) {
            format!("{}m", ms / 60_000)
        } else {
            format!("{}s", ms / 1000)
        }
    };
    Some(match a {
        Ask::Timer(ms) => format!("timer {}", len(*ms)),
        Ask::Focus(ms) => format!("focus {}", len(*ms)),
        Ask::Alarm(h, m) => format!("alarm {h}:{m:02}"),
        Ask::Stopwatch => "stopwatch".into(),
        _ => return None,
    })
}

/// "25m", "1h30", "1h 30m", "90s", "2m30s", "1.5h", "10" (minutes): milliseconds, at least a
/// second and less than a day.
pub fn duration(s: &str) -> Option<u64> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    if s.is_empty() {
        return None;
    }
    let mut total = 0.0_f64;
    let mut num = String::new();
    // The unit a bare number at the end is in: minutes, or the one below the last unit
    // ("1h30" is 1 h 30 min, "2m30" 2 min 30 s).
    let mut next = 60.0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c.is_ascii_digit() || c == '.' {
            num.push(c);
            continue;
        }
        let mut unit = c.to_string();
        while let Some(&n) = chars.peek()
            && n.is_ascii_alphabetic()
        {
            unit.push(n);
            chars.next();
        }
        let secs = match unit.as_str() {
            "h" | "hr" | "hrs" | "hour" | "hours" => 3600.0,
            "m" | "min" | "mins" | "minute" | "minutes" => 60.0,
            "s" | "sec" | "secs" | "second" | "seconds" => 1.0,
            _ => return None,
        };
        let v: f64 = num.parse().ok()?;
        num.clear();
        total += v * secs;
        next = if secs > 60.0 { 60.0 } else { 1.0 };
    }
    if !num.is_empty() {
        total += num.parse::<f64>().ok()? * next;
    }
    let ms = (total * 1000.0).round() as u64;
    (1000..24 * 3600 * 1000).contains(&ms).then_some(ms)
}

/// "7:30", "07:30", "7.30", "7", "19:05", "6:45pm", "7am", "7 pm": the hour and minute.
pub fn time_of_day(s: &str) -> Option<(u32, u32)> {
    let s: String = s.chars().filter(|c| !c.is_whitespace()).collect();
    let (s, half) = if let Some(t) = s.strip_suffix("am") {
        (t, Some(false))
    } else if let Some(t) = s.strip_suffix("pm") {
        (t, Some(true))
    } else {
        (s.as_str(), None)
    };
    let (h, m) = match s.split_once([':', '.']) {
        Some((h, m)) if m.len() == 2 => (h.parse::<u32>().ok()?, m.parse::<u32>().ok()?),
        Some(_) => return None,
        None => (s.parse::<u32>().ok()?, 0),
    };
    if m > 59 {
        return None;
    }
    let h = match half {
        Some(pm) if (1..=12).contains(&h) => h % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if h < 24 => h,
        None => return None,
    };
    Some((h, m))
}

/// When the local clock next shows `h:m` after `now` (today, or else tomorrow), in ms.
pub fn next_at(h: u32, m: u32, now: u64) -> Option<u64> {
    use chrono::{Local, TimeZone};
    let now_t = Local.timestamp_millis_opt(now as i64).single()?;
    let today = now_t.date_naive().and_hms_opt(h, m, 0)?;
    let mut day = today;
    loop {
        // A time skipped by a clock change that day: the next day's.
        if let Some(t) = Local.from_local_datetime(&day).earliest()
            && t.timestamp_millis() as u64 > now
        {
            return Some(t.timestamp_millis() as u64);
        }
        day = day.checked_add_days(chrono::Days::new(1))?;
        if day > today + chrono::Days::new(2) {
            return None;
        }
    }
}

/// What is left on a countdown as shown (`ui::fmt::running` writes it): whole seconds rounded
/// up, so it reads 0:00 only at its end (25:00 for the first second of a 25 minute timer).
pub fn left_shown(ms: u64) -> std::time::Duration {
    std::time::Duration::from_millis(ms.div_ceil(1000) * 1000)
}

/// Now, in whole seconds since 1970.
pub fn unix_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn durations_are_read_as_people_type_them() {
        let min = 60_000;
        assert_eq!(duration("25m"), Some(25 * min));
        assert_eq!(duration("25"), Some(25 * min));
        assert_eq!(duration("1h30"), Some(90 * min));
        assert_eq!(duration("1h 30m"), Some(90 * min));
        assert_eq!(duration("1.5h"), Some(90 * min));
        assert_eq!(duration("90s"), Some(90_000));
        assert_eq!(duration("2m30"), Some(150_000));
        assert_eq!(duration("5 min"), Some(5 * min));
        assert_eq!(duration(""), None);
        assert_eq!(duration("abc"), None);
        assert_eq!(duration("0"), None);
        assert_eq!(duration("25x"), None);
        assert_eq!(duration("30h"), None, "a day or more is no timer");
    }

    #[test]
    fn times_of_day_in_either_clock() {
        assert_eq!(time_of_day("7:30"), Some((7, 30)));
        assert_eq!(time_of_day("07.05"), Some((7, 5)));
        assert_eq!(time_of_day("19:05"), Some((19, 5)));
        assert_eq!(time_of_day("7"), Some((7, 0)));
        assert_eq!(time_of_day("6:45pm"), Some((18, 45)));
        assert_eq!(time_of_day("12am"), Some((0, 0)));
        assert_eq!(time_of_day("12 pm"), Some((12, 0)));
        assert_eq!(time_of_day("13pm"), None);
        assert_eq!(time_of_day("24:00"), None);
        assert_eq!(time_of_day("7:5"), None);
        assert_eq!(time_of_day(""), None);
    }

    #[test]
    fn requests_from_the_launcher() {
        assert_eq!(parse("timer 25m"), Some(Ask::Timer(25 * 60_000)));
        assert_eq!(parse("Timer 1h30"), Some(Ask::Timer(90 * 60_000)));
        assert_eq!(parse("stopwatch"), Some(Ask::Stopwatch));
        assert_eq!(parse("alarm 7:30"), Some(Ask::Alarm(7, 30)));
        assert_eq!(parse("timer pause"), Some(Ask::Pause(Which::Timer)));
        assert_eq!(parse("stopwatch lap"), Some(Ask::Lap));
        assert_eq!(parse("alarm cancel"), Some(Ask::Cancel(Which::Alarm)));
        assert_eq!(parse("timer"), None);
        assert_eq!(parse("timers"), None);
        assert_eq!(parse("stopwatch 5"), None);
        assert_eq!(parse("firefox"), None);
        assert_eq!(parse("focus 50m"), Some(Ask::Focus(50 * 60_000)));
        assert_eq!(parse("focus stop"), Some(Ask::Cancel(Which::Focus)));
        assert_eq!(parse("focus"), None);
        assert_eq!(parse("focus bar"), None);
        assert_eq!(parse("focus pause"), Some(Ask::Pause(Which::Focus)));
        assert_eq!(parse("focus resume"), Some(Ask::Resume(Which::Focus)));
    }

    #[test]
    fn a_focus_session_counts_down_on_its_own_and_rings_once() {
        let mut c = Clocks::default();
        let none = |_, _| None;
        c.apply(&Ask::Timer(10_000), 0, none);
        assert!(c.apply(&Ask::Focus(50 * 60_000), 500, none));
        assert!(c.focusing());
        assert_eq!(c.next_due(), Some(10_000), "the timer first");
        assert_eq!(c.ticking(), vec![0, 500], "both counts' seconds, once each");
        c.apply(&Ask::Timer(10_000), 250, none);
        assert_eq!(c.ticking(), vec![250, 500]);
        // Paused (a break): nothing held, nothing due, its time kept.
        assert!(c.apply(&Ask::Pause(Which::Focus), 1_000, none));
        assert!(!c.focusing());
        assert_eq!(c.next_due(), Some(10_250), "only the timer");
        assert!(c.take_due(u64::MAX / 4).focus.is_none());
        c.timer = None;
        assert!(c.apply(&Ask::Resume(Which::Focus), 1_000, none));
        assert!(c.focusing());
        let due = c.take_due(50 * 60_000 + 500);
        assert_eq!(due.focus, Some(50 * 60_000));
        assert!(!c.focusing());
        assert!(c.take_due(u64::MAX / 2).focus.is_none(), "once");
        c.apply(&Ask::Focus(60_000), 0, none);
        c.apply(&Ask::Cancel(Which::Focus), 1, none);
        assert!(!c.focusing());
    }

    #[test]
    fn a_timer_pauses_resumes_and_ends_on_the_wall_clock() {
        let mut c = Clocks::default();
        let none = |_, _| None;
        assert!(c.apply(&Ask::Timer(60_000), 1_000, none));
        assert_eq!(c.next_due(), Some(61_000));
        assert_eq!(c.timer.as_ref().unwrap().left(31_000), 30_000);
        c.apply(&Ask::Pause(Which::Timer), 31_000, none);
        assert_eq!(c.next_due(), None, "a paused timer rings nowhere");
        assert!(c.ticking().is_empty(), "nor ticks");
        assert_eq!(c.timer.as_ref().unwrap().left(500_000), 30_000);
        c.apply(&Ask::Resume(Which::Timer), 100_000, none);
        assert_eq!(c.next_due(), Some(130_000));
        assert!(c.take_due(129_999).is_empty());
        assert_eq!(
            c.take_due(130_000),
            Due {
                timer: Some(60_000),
                ..Due::default()
            }
        );
        assert!(c.timer.is_none());
    }

    #[test]
    fn a_stopwatch_counts_only_while_running_and_keeps_laps() {
        let mut c = Clocks::default();
        let none = |_, _| None;
        c.apply(&Ask::Stopwatch, 10_000, none);
        c.apply(&Ask::Lap, 15_000, none);
        c.apply(&Ask::Pause(Which::Stopwatch), 20_000, none);
        let w = c.stopwatch.as_ref().unwrap();
        assert_eq!(w.elapsed(90_000), 10_000);
        c.apply(&Ask::Resume(Which::Stopwatch), 90_000, none);
        let w = c.stopwatch.as_ref().unwrap();
        assert_eq!(w.elapsed(95_000), 15_000);
        assert_eq!(w.laps, [5_000]);
        assert_eq!(c.next_due(), None, "a stopwatch never rings");
    }

    #[test]
    fn alarms_stay_in_order_without_repeats_and_ring_once() {
        let mut c = Clocks::default();
        let at = |h: u32, m: u32| Some(u64::from(h * 60 + m) * 60_000);
        c.apply(&Ask::Alarm(9, 0), 0, at);
        c.apply(&Ask::Alarm(7, 30), 0, at);
        assert!(
            !c.apply(&Ask::Alarm(7, 30), 0, at),
            "the same alarm twice is one"
        );
        assert_eq!(c.next_due(), Some(450 * 60_000));
        let due = c.take_due(460 * 60_000);
        assert_eq!((due.timer, due.alarms), (None, vec![450 * 60_000]));
        assert_eq!(c.alarms.len(), 1);
        c.apply(&Ask::Cancel(Which::Alarm), 0, at);
        assert!(c.alarms.is_empty());
        // Any alarm ends by its own time, not only the soonest (K10).
        c.apply(&Ask::Alarm(7, 0), 0, at);
        c.apply(&Ask::Alarm(8, 0), 0, at);
        assert!(c.apply(&Ask::CancelAlarm(480 * 60_000), 0, at));
        assert_eq!(c.alarms, [Alarm { at: 420 * 60_000 }]);
        c.alarms.clear();
        for h in 1..=8 {
            c.apply(&Ask::Alarm(h, 0), 0, at);
        }
        assert_eq!(c.alarms.len(), MAX_ALARMS);
    }

    #[test]
    fn the_time_left_reads_zero_only_at_the_end() {
        // Whole seconds rounded up (`ui::fmt::running` writes them: its own test reads them).
        let secs = |ms| left_shown(ms).as_secs();
        assert_eq!(secs(25 * 60_000), 1500);
        assert_eq!(secs(25 * 60_000 - 1), 1500);
        assert_eq!(secs(1), 1);
        assert_eq!(secs(0), 0);
    }

    #[test]
    fn an_alarm_rings_at_the_next_time_the_clock_shows() {
        let now = now_ms();
        let at = next_at(7, 30, now).unwrap();
        assert!(at > now && at - now <= 24 * 3600 * 1000 + 3600 * 1000);
    }
}
