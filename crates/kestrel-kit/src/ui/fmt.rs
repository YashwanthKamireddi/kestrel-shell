//! Words, numbers and units, written one way everywhere (DESIGN-SYSTEM §8, "Numbers" and
//! "Truncation"): the only maker of a `Figure`, so a level, a size, a span or a time is never
//! written by hand (`format!("{}%")`) and never two ways.
//!
//! - Percent and degrees take no space: "45%", "26°" (Microsoft Style Guide).
//! - Every other unit follows a narrow no-break space, U+202F: "12 kB", "175 Mb/s", "3 min"
//!   (GNOME HIG's own example; SI Brochure §5.4.3). A 12 h time's AM/PM too ("9:41 AM", as
//!   CLDR's English patterns since v42).
//! - Sizes are decimal SI from bytes: B, kB, MB, GB, TB (never KB, never KiB/1024 called MB).
//!   Rates are Mb/s for bits and MB/s for bytes, never Mbit/s beside them.
//! - Spans keep their two largest units, the second left out when it is zero: "45 s",
//!   "3 min 12 s", "1 h 5 min", "2 d" (Foundation's `DateComponentsFormatter`, abbreviated,
//!   `maximumUnitCount` 2); never "3m 12s". A clock that runs reads "4:05", "1:02:33".
//! - Ages: "now", "2 min", "3 h", "Yesterday", "12 Dec"; a day: "Today", "Yesterday", "12 Dec".
//! - Clock times follow `[clock] format`, 12 or 24 h, everywhere.
//! - Dates have two forms: short "Mon 14 Dec" (the bar), long "Monday, 14 December" (a page's
//!   or the lock's heading).
//! - Temperatures follow `weather_units`.
//!
//! A `Figure` is drawn tabular (`ui::figures`): a value that changes keeps its width.
//!
//! Paths and file names are cut in the middle, by measured width (`middle`), keeping the start
//! and the last folder and file: `~/src/…/kestrel/docs/DESIGN.md` (AppKit's
//! `byTruncatingMiddle`, Pango's `PANGO_ELLIPSIZE_MIDDLE`).

use std::time::{Duration, SystemTime};

use chrono::Timelike;

use crate::theme::{Machine, Role};
use crate::ui::Figure;

pub use kestrel_config::format::{ClockFormat, Units};

/// The narrow no-break space between a number and its unit.
pub const NNBSP: char = '\u{202F}';

/// The minus sign of a negative reading (U+2212: as wide as a digit's dash should be, where
/// the hyphen is narrower and sits low).
const MINUS: char = '\u{2212}';

/// A whole number, its sign a real minus, never "-0".
fn whole(v: f64) -> String {
    let r = v.round() as i64;
    if r < 0 {
        format!("{MINUS}{}", r.unsigned_abs())
    } else {
        r.to_string()
    }
}

/// A percentage of 0 to 100 (or past 100: a boosted volume): "45%".
pub fn percent(p: f32) -> Figure {
    Figure::new(format!("{}%", whole(f64::from(p))))
}

/// A level of 0 to 1 as a percentage: "62%".
pub fn level(fraction: f32) -> Figure {
    percent(fraction * 100.0)
}

/// A count that changes in place (a chip's, a list's): "12".
pub fn count(n: usize) -> Figure {
    Figure::new(n.to_string())
}

/// A temperature kept in °C, in the units the user chose: "26°", "−3°".
pub fn temperature(celsius: f32, units: Units) -> Figure {
    let c = f64::from(celsius);
    let v = match units {
        Units::Celsius => c,
        Units::Fahrenheit => c * 9.0 / 5.0 + 32.0,
    };
    Figure::new(format!("{}°", whole(v)))
}

/// `v` in the first of `units` (each 1000 times the one before) in which it is written under
/// 1000, the last unit holding anything past it: whole in the smallest unit ("512 B": there
/// is no part of a byte), else one decimal under 10 ("3.2") and whole from 10 ("12", "175").
/// The test is on the value as written, at every unit, so one that rounds up to 1000 is
/// written in the next ("1.0 kB/s" for 999.6 B/s, "1.0 MB" for 999.96 kB).
fn scaled(v: f64, units: &[&str]) -> String {
    let mut v = v.max(0.0);
    let mut i = 0;
    loop {
        let tenths = i > 0 && (v * 10.0).round() < 100.0;
        let shown = if tenths {
            (v * 10.0).round() / 10.0
        } else {
            v.round()
        };
        if shown >= 1000.0 && i + 1 < units.len() {
            v /= 1000.0;
            i += 1;
            continue;
        }
        return if tenths {
            format!("{shown:.1}{NNBSP}{}", units[i])
        } else {
            format!("{shown:.0}{NNBSP}{}", units[i])
        };
    }
}

/// `v` to `decimals` places, its sign a real minus, a positive one with "+" (a value either
/// side of zero, as a pointer's speed): "+0.25", "−0.40", "0.00".
pub fn signed(v: f32, decimals: usize) -> Figure {
    let shown = format!("{:.*}", decimals, f64::from(v).abs());
    let zero = shown.chars().all(|c| c == '0' || c == '.');
    Figure::new(if zero {
        shown
    } else if v < 0.0 {
        format!("{MINUS}{shown}")
    } else {
        format!("+{shown}")
    })
}

/// `v` to `decimals` places with its unit: a narrow space before a word unit ("150 ms",
/// "300 px"), none before a symbol that sits on the number ("25/s", "1.50×", "45%", "26°").
pub fn amount(v: f32, decimals: usize, unit: &str) -> Figure {
    let unit = unit.trim();
    let n = format!("{:.*}", decimals, f64::from(v));
    let n = match n.strip_prefix('-') {
        Some(rest) if !rest.chars().all(|c| c == '0' || c == '.') => format!("{MINUS}{rest}"),
        Some(rest) => rest.to_string(),
        None => n,
    };
    Figure::new(
        if unit.is_empty() || unit.starts_with('/') || ["×", "%", "°"].contains(&unit) {
            format!("{n}{unit}")
        } else {
            format!("{n}{NNBSP}{unit}")
        },
    )
}

/// A refresh rate, whole: "60 Hz", "144 Hz".
pub fn hertz(hz: f32) -> Figure {
    Figure::new(format!("{}{NNBSP}Hz", whole(f64::from(hz))))
}

/// A colour temperature: "4500 K".
pub fn kelvin(k: u32) -> Figure {
    Figure::new(format!("{k}{NNBSP}K"))
}

/// Width by height, in pixels: "1920 × 1080".
pub fn dimensions(w: u32, h: u32) -> Figure {
    Figure::new(format!("{w} × {h}"))
}

/// A Wi-Fi band by a channel's frequency in MHz, as the bands are named: "2.4 GHz", "5 GHz",
/// "6 GHz"; None for no frequency.
pub fn wifi_band(mhz: u32) -> Option<Figure> {
    let name = match mhz {
        f if f >= 5900 => "6",
        f if f >= 4900 => "5",
        f if f > 0 => "2.4",
        _ => return None,
    };
    Some(Figure::new(format!("{name}{NNBSP}GHz")))
}

/// How many more there are than a list shows: "12 more".
pub fn more(n: usize) -> Figure {
    Figure::new(format!("{n} more"))
}

/// A size in bytes, decimal SI: "512 B", "12 kB", "3.2 MB", "1.4 GB".
pub fn bytes(n: u64) -> Figure {
    Figure::new(scaled(n as f64, &["B", "kB", "MB", "GB", "TB"]))
}

/// A rate in bytes a second: "820 kB/s", "3.2 MB/s".
pub fn byte_rate(per_second: f64) -> Figure {
    Figure::new(scaled(per_second, &["B/s", "kB/s", "MB/s", "GB/s"]))
}

/// A rate in bits a second (a link's speed): "866 Mb/s", "1.2 Gb/s".
pub fn bit_rate(per_second: f64) -> Figure {
    Figure::new(scaled(per_second, &["b/s", "kb/s", "Mb/s", "Gb/s"]))
}

/// How long, in its two largest units, cut down to whole ones: "45 s", "3 min 12 s",
/// "1 h 5 min", "2 d", "2 d 3 h".
pub fn span(d: Duration) -> Figure {
    let s = d.as_secs();
    let (big, small) = match s {
        0..60 => ((s, "s"), (0, "")),
        60..3600 => ((s / 60, "min"), (s % 60, "s")),
        3600..86400 => ((s / 3600, "h"), (s % 3600 / 60, "min")),
        _ => ((s / 86400, "d"), (s % 86400 / 3600, "h")),
    };
    let mut out = format!("{}{NNBSP}{}", big.0, big.1);
    if small.0 > 0 {
        out.push_str(&format!(" {}{NNBSP}{}", small.0, small.1));
    }
    Figure::new(out)
}

/// A clock that runs (a stopwatch, a recording, a song's place): "4:05", "1:02:33".
pub fn running(d: Duration) -> Figure {
    let s = d.as_secs();
    Figure::new(if s >= 3600 {
        format!("{}:{:02}:{:02}", s / 3600, s % 3600 / 60, s % 60)
    } else {
        format!("{}:{:02}", s / 60, s % 60)
    })
}

/// What is left of a song (a running clock counting down, as Apple Music and Spotify set it):
/// "−2:40".
pub fn remaining(d: Duration) -> Figure {
    Figure::new(format!("\u{2212}{}", running(d).as_str()))
}

/// An hour of the day as a column of the next hours names it: "1 PM" in 12 h, "13" in 24 h.
pub fn hour(h: u32, twelve: bool) -> Figure {
    Figure::new(if twelve {
        format!(
            "{}{NNBSP}{}",
            (h + 11) % 12 + 1,
            if h % 24 < 12 { "AM" } else { "PM" }
        )
    } else {
        format!("{:02}", h % 24)
    })
}

/// The day of `then`, seen at `now`: "Today", "Yesterday", "12 Nov", "12 Nov 2025" (with its
/// year when not this one). The one form for a day in a list (a file's Modified, Quick Look's,
/// an age past a day): the file dialog and the ages wrote it twice (CONSISTENCY-2026-12-16 B4).
pub fn day(then: SystemTime, now: SystemTime) -> String {
    use chrono::{DateTime, Datelike, Local};
    let (t, n) = (DateTime::<Local>::from(then), DateTime::<Local>::from(now));
    let (date, today) = (t.date_naive(), n.date_naive());
    if date == today {
        "Today".into()
    } else if today.pred_opt() == Some(date) {
        "Yesterday".into()
    } else if t.year() == n.year() {
        t.format("%-d %b").to_string()
    } else {
        t.format("%-d %b %Y").to_string()
    }
}

/// How long ago `then` was, at `now`: "now" under a minute, "2 min", "3 h" within a day, then
/// its day (`day`: "Yesterday", "12 Dec").
pub fn age(then: SystemTime, now: SystemTime) -> Figure {
    let secs = now.duration_since(then).map_or(0, |d| d.as_secs());
    let out = match secs {
        0..60 => "now".to_string(),
        60..3600 => format!("{}{NNBSP}min", secs / 60),
        3600..86400 => format!("{}{NNBSP}h", secs / 3600),
        _ => day(then, now),
    };
    Figure::new(out)
}

/// A day in its short form, as the bar says it: "Mon 14 Dec" (DESIGN-SYSTEM §10 #7: two date
/// forms in the whole shell, this and `date_long`).
pub fn date_short(t: &chrono::DateTime<chrono::Local>) -> String {
    t.format("%a %-d %b").to_string()
}

/// A day in its long form, as a heading says it: "Monday, 14 December" (the lock's date, the
/// Calendar page's name).
pub fn date_long(t: &chrono::DateTime<chrono::Local>) -> String {
    t.format("%A, %-d %B").to_string()
}

/// A time of day as the user reads clocks (`[clock] format`): "14:05", or "2:05 PM".
pub fn time(t: &impl Timelike, format: ClockFormat) -> Figure {
    clock(t, format, false)
}

/// `time` with its seconds (`[clock] seconds`): "14:05:09", or "2:05:09 PM".
pub fn time_seconds(t: &impl Timelike, format: ClockFormat) -> Figure {
    clock(t, format, true)
}

fn clock(t: &impl Timelike, format: ClockFormat, seconds: bool) -> Figure {
    let (digits, period) = parts(t, format, seconds);
    Figure::new(match period {
        Some(p) => format!("{}{NNBSP}{}", digits.as_str(), p.as_str()),
        None => digits.as_str().to_string(),
    })
}

/// The widest `time` (or `time_seconds`) can be in `format`: two hour digits and the wider
/// period ("10:58 PM", "22:58"). A reading held at its width (`ui::figures_held`) never moves
/// what is beside it as the minutes change (WORLD-UX #16; noctalia's label_min_width).
pub fn time_widest(format: ClockFormat, seconds: bool) -> Figure {
    // A valid time of day, so this cannot fail.
    let t = chrono::NaiveTime::from_hms_opt(22, 58, 58).expect("22:58:58 is a time of day");
    clock(&t, format, seconds)
}

/// `time`'s two parts, for a surface that sets them apart: its digits ("2:05", "14:05") and,
/// in 12 h, its AM or PM. The lock's clock sets them apart: the digits at its hero size, the
/// AM or PM at the date's role on their baseline (`lock::clock`).
pub fn time_parts(t: &impl Timelike, format: ClockFormat) -> (Figure, Option<Figure>) {
    parts(t, format, false)
}

fn parts(t: &impl Timelike, format: ClockFormat, seconds: bool) -> (Figure, Option<Figure>) {
    let mut digits = match format {
        ClockFormat::H24 => format!("{:02}:{:02}", t.hour(), t.minute()),
        ClockFormat::H12 => format!("{}:{:02}", t.hour12().1, t.minute()),
    };
    if seconds {
        digits.push_str(&format!(":{:02}", t.second()));
    }
    let period =
        (format == ClockFormat::H12).then(|| Figure::new(if t.hour12().0 { "PM" } else { "AM" }));
    (Figure::new(digits), period)
}

/// `path` (or a file name) as `role` sets it, cut in the middle to fit `width` px: the start
/// and as many of the last folders as fit, then the file name alone, then the name cut inside
/// with its extension kept ("kestrel-…-notes.md"). Whole when it fits.
///
/// The room it is given decides, with no other rule: a `width` of 0 or less is no room given
/// yet (a box not laid out), and the text stays whole, as before the fonts are read, its box
/// clipping it; any room at all is at least "…".
pub fn middle(path: &str, role: Role, width: f32) -> String {
    middle_by(path, width, |t| {
        kestrel_scene::text::measure(&crate::ui::kit::run(t, role, role.face())).0
    })
}

/// `middle` for machine text (`ui::machine`), measured in its own face.
pub fn middle_machine(path: &str, m: Machine, width: f32) -> String {
    middle_by(path, width, |t| {
        kestrel_scene::text::measure(&crate::ui::kit::machine_run(t, m)).0
    })
}

/// The middle cut, with `measure` giving a text's width. Before the fonts are read every width
/// is 0 and the text stays whole, as `kestrel_scene::text::cut` leaves it.
fn middle_by(s: &str, width: f32, measure: impl Fn(&str) -> f32) -> String {
    let fits = |t: &str| measure(t) <= width + 0.5;
    if width <= 0.0 || fits(s) {
        return s.to_string();
    }
    // A folder written with its closing "/" is cut as the folder: an empty last part would
    // leave nothing to show.
    let s = match s.trim_end_matches('/') {
        "" => s,
        t => t,
    };
    // Folders out of the middle, the last ones kept longest.
    let parts: Vec<&str> = s.split('/').collect();
    if parts.len() > 2 {
        let head = parts[0];
        for kept in (1..parts.len() - 1).rev() {
            let t = format!("{head}/…/{}", parts[parts.len() - kept..].join("/"));
            if fits(&t) {
                return t;
            }
        }
    }
    // The name alone (its folders gone), cut inside: half of what is kept from each end, the
    // end never shorter than the extension.
    let name = parts
        .iter()
        .rev()
        .find(|p| !p.is_empty())
        .copied()
        .unwrap_or(s);
    let chars: Vec<char> = name.chars().collect();
    let ext = name
        .rfind('.')
        .filter(|&i| i > 0 && name.len() - i <= 8)
        .map_or(0, |i| name[i..].chars().count());
    let cut = |n: usize| -> String {
        let back = (n / 2).max(ext.min(n));
        let front = n - back;
        let mut t: String = chars[..front].iter().collect();
        t.push('…');
        t.extend(&chars[chars.len() - back..]);
        t
    };
    if fits(name) {
        return name.to_string();
    }
    // The most characters kept that fit (`lo` always fits, `hi` never).
    let (mut lo, mut hi) = (0, chars.len());
    while hi - lo > 1 {
        let mid = (lo + hi) / 2;
        if fits(&cut(mid)) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    cut(lo)
}

/// Why something failed, in plain words for the island: a service's or the system's own error
/// text (a D-Bus error name, "os error 2", "systemd refused it: org.freedesktop…") becomes what
/// it means to the user; words already plain pass through. The full text is in the log
/// (`Message::Failed` logs it first). LESSONS: raw machine text is never shown.
pub fn reason(why: &str) -> String {
    let w = why.trim();
    let l = w.to_lowercase();
    let has = |words: &[&str]| words.iter().any(|x| l.contains(x));
    if has(&[
        "accessdenied",
        "permission denied",
        "not authorized",
        "authentication",
    ]) {
        return "it isn't allowed".into();
    }
    if has(&[
        "serviceunknown",
        "has no owner",
        "not activatable",
        "connection refused",
    ]) {
        return "the service behind it isn't running".into();
    }
    if has(&["noreply", "timed out", "timeout"]) {
        return "no answer in time".into();
    }
    if has(&[
        "unknownmethod",
        "unknownobject",
        "unknowninterface",
        "notsupported",
        "not supported",
    ]) {
        return "this computer doesn't support it".into();
    }
    if has(&["no such file", "not found", "os error 2"]) {
        return "it isn't installed or can't be found".into();
    }
    if has(&["no space left"]) {
        return "the disk is full".into();
    }
    let machine =
        has(&["org.freedesktop", "error.", "os error", "::", "refused it:"]) || w.contains('{');
    if machine {
        "the system refused it (the details are in the log)".into()
    } else {
        w.to_string()
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn machine_errors_become_plain_words() {
        use super::reason;
        assert_eq!(
            reason("systemd refused it: org.freedesktop.DBus.Error.AccessDenied: no"),
            "it isn't allowed"
        );
        assert_eq!(
            reason("org.freedesktop.DBus.Error.Spawn.Failed"),
            "the system refused it (the details are in the log)"
        );
        assert_eq!(
            reason("the laptop's backlight can't be read"),
            "the laptop's backlight can't be read"
        );
    }

    use super::*;

    fn s(f: Figure) -> String {
        f.as_str().replace(NNBSP, " ")
    }

    #[test]
    fn levels_and_temperatures() {
        assert_eq!(s(percent(45.4)), "45%");
        assert_eq!(s(percent(-0.3)), "0%");
        assert_eq!(s(level(0.625)), "63%");
        assert_eq!(s(temperature(26.4, Units::Celsius)), "26°");
        assert_eq!(s(temperature(-3.2, Units::Celsius)), "\u{2212}3°");
        assert_eq!(s(temperature(20.0, Units::Fahrenheit)), "68°");
    }

    #[test]
    fn sizes_and_rates_are_decimal_si() {
        assert_eq!(s(bytes(512)), "512 B");
        assert_eq!(s(bytes(12_300)), "12 kB");
        assert_eq!(s(bytes(3_240_000)), "3.2 MB");
        assert_eq!(s(bytes(999_960)), "1.0 MB");
        assert_eq!(s(bytes(9_960)), "10 kB");
        assert_eq!(s(byte_rate(999.6)), "1.0 kB/s");
        assert_eq!(s(bytes(999)), "999 B");
        assert_eq!(s(byte_rate(820_000.0)), "820 kB/s");
        assert_eq!(s(bit_rate(866e6)), "866 Mb/s");
        assert!(percent(5.0).as_str().chars().all(|c| c != NNBSP));
        assert!(bytes(12_000).as_str().contains(NNBSP));
    }

    #[test]
    fn signs_units_and_names() {
        assert_eq!(s(signed(0.25, 2)), "+0.25");
        assert_eq!(s(signed(-0.4, 2)), "\u{2212}0.40");
        assert_eq!(s(signed(-0.001, 2)), "0.00");
        assert_eq!(s(amount(150.0, 0, "ms")), "150 ms");
        assert_eq!(s(amount(300.0, 0, " px")), "300 px");
        assert_eq!(s(amount(25.0, 0, "/s")), "25/s");
        assert_eq!(s(amount(1.5, 2, "×")), "1.50×");
        assert_eq!(s(hertz(59.95)), "60 Hz");
        assert_eq!(s(kelvin(4500)), "4500 K");
        assert_eq!(s(dimensions(1920, 1080)), "1920 × 1080");
        assert_eq!(wifi_band(5180).map(s).as_deref(), Some("5 GHz"));
        assert!(wifi_band(0).is_none());
    }

    #[test]
    fn one_span_style() {
        let d = Duration::from_secs;
        assert_eq!(s(span(d(45))), "45 s");
        assert_eq!(s(span(d(180))), "3 min");
        assert_eq!(s(span(d(192))), "3 min 12 s");
        assert_eq!(s(span(d(3900))), "1 h 5 min");
        assert_eq!(s(span(d(2 * 86400))), "2 d");
        assert_eq!(s(running(d(245))), "4:05");
        assert_eq!(s(running(d(3753))), "1:02:33");
    }

    #[test]
    fn ages() {
        let now = SystemTime::now();
        let ago = |secs| age(now - Duration::from_secs(secs), now);
        assert_eq!(s(ago(20)), "now");
        assert_eq!(s(ago(150)), "2 min");
        assert_eq!(s(ago(3 * 3600 + 5)), "3 h");
        // Past a day: yesterday or a date, never hours.
        let old = s(ago(3 * 86400));
        assert!(!old.ends_with(" h") && old != "now", "{old}");
    }

    #[test]
    fn times_follow_the_12_or_24_h_choice() {
        let t = chrono::NaiveTime::from_hms_opt(14, 5, 9).unwrap();
        let m = chrono::NaiveTime::from_hms_opt(0, 7, 0).unwrap();
        assert_eq!(s(time(&t, ClockFormat::H24)), "14:05");
        assert_eq!(s(time(&t, ClockFormat::H12)), "2:05 PM");
        assert_eq!(s(time(&m, ClockFormat::H12)), "12:07 AM");
        assert_eq!(s(time(&m, ClockFormat::H24)), "00:07");
        assert_eq!(s(time_seconds(&t, ClockFormat::H12)), "2:05:09 PM");
        let (digits, period) = time_parts(&t, ClockFormat::H12);
        assert_eq!(
            (digits.as_str(), period.as_ref().map(Figure::as_str)),
            ("2:05", Some("PM"))
        );
        assert!(time_parts(&t, ClockFormat::H24).1.is_none());
    }

    #[test]
    fn paths_are_cut_in_the_middle_by_width() {
        // A monospaced stand-in: 1 px a character.
        let cut = |p: &str, w: f32| middle_by(p, w, |t| t.chars().count() as f32);
        let p = "~/src/github/kestrel/docs/DESIGN.md";
        assert_eq!(cut(p, 60.0), p);
        assert_eq!(cut(p, 30.0), "~/…/kestrel/docs/DESIGN.md");
        assert_eq!(cut(p, 18.0), "~/…/docs/DESIGN.md");
        assert_eq!(cut(p, 9.0), "DESIGN.md");
        let c = cut(p, 7.0);
        assert!(
            c.ends_with(".md") && c.contains('…') && c.chars().count() <= 7,
            "{c}"
        );
        assert_eq!(cut("a-very-long-file-name.txt", 12.0).chars().count(), 12);
        // A folder's closing "/": the folder, never nothing.
        assert_eq!(cut("~/src/github/kestrel/", 7.0), "kestrel");
        // No room given yet: whole; any room: at least "…".
        assert_eq!(cut(p, 0.0), p);
        assert_eq!(cut(p, 0.5), "…");
    }
}
