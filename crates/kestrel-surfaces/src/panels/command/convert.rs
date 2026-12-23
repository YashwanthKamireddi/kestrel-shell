//! Conversions answered as you type, as Raycast's calculator, Spotlight and KRunner's unit
//! converter and date/time runners do: units ("5 km in mi", "70 f in c", "2 GiB in MB"), time
//! zones ("5pm london in tokyo", "time in nyc"), dates ("today + 45 days", "days until dec
//! 25") and currencies ("100 usd in inr", the European Central Bank's daily rates). The amount
//! is the calculator's (`calc::eval`), so "2*3 km in mi" works too. Ambiguous words are settled
//! by the other side ("100 pounds in kg" is a weight, "100 pounds in usd" money).
//!
//! Nothing here reads a file: the time zones a query names are loaded off the UI thread first
//! (`zones_wanted`), and the rates are kept in the launcher's state.

use super::calc::eval;
use crate::services::rates::Rates;
use std::collections::HashMap;
use std::sync::Arc;

/// An answer row: what it is (Enter copies it) and the line under it.
#[derive(Clone, Debug, PartialEq)]
pub struct Answer {
    pub text: String,
    pub note: String,
    /// It is a value to copy (not a reason there is none).
    pub copy: bool,
}

impl Answer {
    pub(super) fn new(text: String, note: String) -> Answer {
        Answer {
            text,
            note,
            copy: true,
        }
    }
}

/// The time zones the launcher knows: every place name to its zone, and the zones loaded so
/// far (each read once, off the UI thread).
#[derive(Clone, Default)]
pub struct Zones {
    /// "tokyo" → "Asia/Tokyo", "nyc" → "America/New_York"… (empty until read).
    pub places: Arc<HashMap<String, String>>,
    pub loaded: HashMap<String, jiff::tz::TimeZone>,
    /// This computer's zone.
    pub local: Option<jiff::tz::TimeZone>,
}

/// What the conversions need from the shell.
#[derive(Clone, Copy)]
pub struct Know<'a> {
    pub zones: &'a Zones,
    pub rates: Option<&'a Rates>,
    /// The rates could not be read and none are kept: why.
    pub rates_error: Option<&'a str>,
    /// Times read as 1:05 pm (the clock's `[clock] format = "12h"`).
    pub h12: bool,
    pub now: jiff::Timestamp,
}

/// The answer to a conversion, if `q` is one.
pub fn convert(q: &str, k: &Know<'_>) -> Option<Answer> {
    let q = q.trim().to_lowercase();
    let q = q.split_whitespace().collect::<Vec<_>>().join(" ");
    if q.len() < 3 {
        return None;
    }
    // Dates need today's date here (this computer's zone, read with the places).
    let today = k
        .zones
        .local
        .as_ref()
        .map(|l| k.now.to_zoned_datetime(l.clone()).date());
    today
        .and_then(|t| date(&q, t))
        .or_else(|| time(&q, k))
        .or_else(|| units(&q))
        .or_else(|| currency(&q, k))
}

// --- Numbers --------------------------------------------------------------------------------

/// A result as people read it: six significant figures at most, no trailing zeros.
pub fn number(v: f64) -> String {
    if v == 0.0 || !v.is_finite() {
        return "0".into();
    }
    let digits = v.abs().log10().floor() as i32;
    let decimals = (5 - digits).clamp(0, 10) as usize;
    let s = format!("{v:.decimals$}");
    let s = if s.contains('.') {
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    } else {
        s
    };
    if s == "-0" { "0".into() } else { s }
}

/// "5 km in mi" → ("5 km", "mi"): split at the last "in", "to", "into" or "as".
fn split_target(q: &str) -> Option<(&str, &str)> {
    [" in ", " to ", " into ", " as "]
        .iter()
        .filter_map(|w| q.rfind(w).map(|i| (i, w.len())))
        .max_by_key(|(i, _)| *i)
        .map(|(i, n)| (q[..i].trim(), q[i + n..].trim()))
        .filter(|(a, b)| !a.is_empty() && !b.is_empty())
}

/// "2.5km" → (2.5, "km") for any name `known` accepts: the longest name the text ends with
/// (after a non-letter), the rest a sum the calculator reads.
fn amount_and_name<T>(lhs: &str, known: impl Fn(&str) -> Option<T>) -> Option<(f64, T)> {
    let chars: Vec<(usize, char)> = lhs.char_indices().collect();
    // Each place a name could start, longest name first.
    for &(i, _) in &chars {
        let name = lhs[i..].trim();
        let before = lhs[..i].trim_end();
        if name.is_empty() || before.is_empty() {
            continue;
        }
        // A name starts a word: "5 cm" is never "5 c" + "m".
        if lhs[..i]
            .chars()
            .next_back()
            .is_some_and(char::is_alphabetic)
        {
            continue;
        }
        if let Some(t) = known(name)
            && let Some(v) = eval(before)
        {
            return Some((v, t));
        }
    }
    None
}

// --- Units ----------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Length,
    Mass,
    Temperature,
    Data,
    Speed,
    Volume,
}

struct Unit {
    /// How it is shown ("km", "°C").
    symbol: &'static str,
    /// Its name in a sentence ("kilometres").
    title: &'static str,
    /// What it is typed as (lowercase).
    names: &'static [&'static str],
    kind: Kind,
    /// In the kind's base unit (metre, kilogram, kelvin, byte, metre per second, litre):
    /// base = value × scale + offset.
    scale: f64,
    offset: f64,
}

const fn u(
    symbol: &'static str,
    title: &'static str,
    names: &'static [&'static str],
    kind: Kind,
    scale: f64,
) -> Unit {
    Unit {
        symbol,
        title,
        names,
        kind,
        scale,
        offset: 0.0,
    }
}

use Kind::*;

const UNITS: &[Unit] = &[
    u(
        "mm",
        "millimetres",
        &[
            "mm",
            "millimetre",
            "millimetres",
            "millimeter",
            "millimeters",
        ],
        Length,
        0.001,
    ),
    u(
        "cm",
        "centimetres",
        &[
            "cm",
            "centimetre",
            "centimetres",
            "centimeter",
            "centimeters",
        ],
        Length,
        0.01,
    ),
    u(
        "m",
        "metres",
        &["m", "metre", "metres", "meter", "meters"],
        Length,
        1.0,
    ),
    u(
        "km",
        "kilometres",
        &["km", "kilometre", "kilometres", "kilometer", "kilometers"],
        Length,
        1000.0,
    ),
    u(
        "in",
        "inches",
        &["in", "inch", "inches", "\""],
        Length,
        0.0254,
    ),
    u("ft", "feet", &["ft", "foot", "feet", "'"], Length, 0.3048),
    u(
        "yd",
        "yards",
        &["yd", "yds", "yard", "yards"],
        Length,
        0.9144,
    ),
    u("mi", "miles", &["mi", "mile", "miles"], Length, 1609.344),
    u(
        "nmi",
        "nautical miles",
        &["nmi", "nautical mile", "nautical miles"],
        Length,
        1852.0,
    ),
    u(
        "mg",
        "milligrams",
        &["mg", "milligram", "milligrams"],
        Mass,
        1e-6,
    ),
    u("g", "grams", &["g", "gram", "grams"], Mass, 0.001),
    u(
        "kg",
        "kilograms",
        &["kg", "kgs", "kilo", "kilos", "kilogram", "kilograms"],
        Mass,
        1.0,
    ),
    u("t", "tonnes", &["t", "tonne", "tonnes"], Mass, 1000.0),
    u(
        "oz",
        "ounces",
        &["oz", "ounce", "ounces"],
        Mass,
        0.028_349_523_125,
    ),
    u(
        "lb",
        "pounds",
        &["lb", "lbs", "pound", "pounds"],
        Mass,
        0.453_592_37,
    ),
    u(
        "st",
        "stone",
        &["st", "stone", "stones"],
        Mass,
        6.350_293_18,
    ),
    Unit {
        symbol: "°C",
        title: "Celsius",
        names: &["c", "°c", "celsius", "degc", "degrees c", "degrees celsius"],
        kind: Temperature,
        scale: 1.0,
        offset: 273.15,
    },
    Unit {
        symbol: "°F",
        title: "Fahrenheit",
        names: &[
            "f",
            "°f",
            "fahrenheit",
            "degf",
            "degrees f",
            "degrees fahrenheit",
        ],
        kind: Temperature,
        scale: 5.0 / 9.0,
        offset: 273.15 - 32.0 * 5.0 / 9.0,
    },
    u("K", "kelvin", &["k", "kelvin"], Temperature, 1.0),
    u("bits", "bits", &["bit", "bits"], Data, 0.125),
    u("B", "bytes", &["b", "byte", "bytes"], Data, 1.0),
    u(
        "kB",
        "kilobytes",
        &["kb", "kilobyte", "kilobytes"],
        Data,
        1e3,
    ),
    u(
        "MB",
        "megabytes",
        &["mb", "megabyte", "megabytes"],
        Data,
        1e6,
    ),
    u(
        "GB",
        "gigabytes",
        &["gb", "gigabyte", "gigabytes"],
        Data,
        1e9,
    ),
    u(
        "TB",
        "terabytes",
        &["tb", "terabyte", "terabytes"],
        Data,
        1e12,
    ),
    u(
        "PB",
        "petabytes",
        &["pb", "petabyte", "petabytes"],
        Data,
        1e15,
    ),
    u(
        "KiB",
        "kibibytes",
        &["kib", "kibibyte", "kibibytes"],
        Data,
        1024.0,
    ),
    u(
        "MiB",
        "mebibytes",
        &["mib", "mebibyte", "mebibytes"],
        Data,
        1_048_576.0,
    ),
    u(
        "GiB",
        "gibibytes",
        &["gib", "gibibyte", "gibibytes"],
        Data,
        1_073_741_824.0,
    ),
    u(
        "TiB",
        "tebibytes",
        &["tib", "tebibyte", "tebibytes"],
        Data,
        1_099_511_627_776.0,
    ),
    u(
        "Mbit",
        "megabits",
        &["mbit", "megabit", "megabits"],
        Data,
        125_000.0,
    ),
    u(
        "Gbit",
        "gigabits",
        &["gbit", "gigabit", "gigabits"],
        Data,
        125_000_000.0,
    ),
    u(
        "m/s",
        "metres per second",
        &["m/s", "mps", "metres per second", "meters per second"],
        Speed,
        1.0,
    ),
    u(
        "km/h",
        "kilometres per hour",
        &[
            "km/h",
            "kmh",
            "kph",
            "kmph",
            "kilometres per hour",
            "kilometers per hour",
        ],
        Speed,
        1.0 / 3.6,
    ),
    u(
        "mph",
        "miles per hour",
        &["mph", "miles per hour"],
        Speed,
        0.447_04,
    ),
    u(
        "kn",
        "knots",
        &["kn", "kt", "knot", "knots"],
        Speed,
        1852.0 / 3600.0,
    ),
    u(
        "ft/s",
        "feet per second",
        &["ft/s", "fps", "feet per second"],
        Speed,
        0.3048,
    ),
    u(
        "ml",
        "millilitres",
        &[
            "ml",
            "millilitre",
            "millilitres",
            "milliliter",
            "milliliters",
        ],
        Volume,
        0.001,
    ),
    u(
        "cl",
        "centilitres",
        &["cl", "centilitre", "centilitres"],
        Volume,
        0.01,
    ),
    u(
        "dl",
        "decilitres",
        &["dl", "decilitre", "decilitres"],
        Volume,
        0.1,
    ),
    u(
        "l",
        "litres",
        &["l", "litre", "litres", "liter", "liters"],
        Volume,
        1.0,
    ),
    u(
        "m³",
        "cubic metres",
        &[
            "m3",
            "m³",
            "cubic metre",
            "cubic metres",
            "cubic meter",
            "cubic meters",
        ],
        Volume,
        1000.0,
    ),
    u(
        "tsp",
        "teaspoons",
        &["tsp", "teaspoon", "teaspoons"],
        Volume,
        0.004_928_921_593_75,
    ),
    u(
        "tbsp",
        "tablespoons",
        &["tbsp", "tablespoon", "tablespoons"],
        Volume,
        0.014_786_764_781_25,
    ),
    u(
        "fl oz",
        "fluid ounces",
        &["fl oz", "floz", "fluid ounce", "fluid ounces"],
        Volume,
        0.029_573_529_562_5,
    ),
    u("cups", "cups", &["cup", "cups"], Volume, 0.236_588_236_5),
    u(
        "pt",
        "pints",
        &["pt", "pint", "pints"],
        Volume,
        0.473_176_473,
    ),
    u(
        "qt",
        "quarts",
        &["qt", "quart", "quarts"],
        Volume,
        0.946_352_946,
    ),
    u(
        "gal",
        "gallons",
        &["gal", "gallon", "gallons"],
        Volume,
        3.785_411_784,
    ),
];

/// Every unit a word may name (a word can name more than one kind: settled by the target).
fn units_named(name: &str) -> Vec<&'static Unit> {
    let name = name
        .strip_prefix("degrees ")
        .map_or(name.to_string(), |n| format!("degrees {n}"));
    UNITS
        .iter()
        .filter(|u| u.names.contains(&name.as_str()))
        .collect()
}

fn units(q: &str) -> Option<Answer> {
    let (lhs, rhs) = split_target(q)?;
    let to = units_named(rhs);
    if to.is_empty() {
        return None;
    }
    let (v, (from, to)) = amount_and_name(lhs, |name| {
        units_named(name)
            .into_iter()
            .find_map(|f| to.iter().find(|t| t.kind == f.kind).map(|t| (f, *t)))
    })?;
    let out = (v * from.scale + from.offset - to.offset) / to.scale;
    let mut note = format!("{} to {}", from.title, to.title);
    if let Some(first) = note.get(..1) {
        note = first.to_uppercase() + &note[1..];
    }
    Some(Answer::new(format!("{} {}", number(out), to.symbol), note))
}

/// A number with a unit and no target ("5 km", "300MiB", "72 °F") in the usual other units of
/// its kind, three at most: what plumbing offers for a quantity (`plumb::Thing::Quantity`).
/// Empty for anything else.
pub(super) fn quantity(q: &str) -> Vec<Answer> {
    const USUAL: &[(Kind, &[&str])] = &[
        (Length, &["km", "m", "mi", "ft", "in", "cm"]),
        (Mass, &["kg", "g", "lb", "oz"]),
        (Temperature, &["°C", "°F", "K"]),
        (Data, &["MB", "GB", "MiB", "GiB", "kB"]),
        (Speed, &["km/h", "mph", "m/s"]),
        (Volume, &["l", "ml", "gal", "fl oz"]),
    ];
    let q = q.trim().to_lowercase();
    let q = q.split_whitespace().collect::<Vec<_>>().join(" ");
    let Some((v, from)) = amount_and_name(&q, |name| units_named(name).into_iter().next()) else {
        return Vec::new();
    };
    let usual = USUAL
        .iter()
        .find(|(k, _)| *k == from.kind)
        .map_or(&[][..], |(_, s)| s);
    usual
        .iter()
        .filter(|s| **s != from.symbol)
        .filter_map(|s| UNITS.iter().find(|u| u.symbol == *s))
        .take(3)
        .map(|to| {
            let out = (v * from.scale + from.offset - to.offset) / to.scale;
            Answer::new(
                format!("{} {}", number(out), to.symbol),
                format!("{} {} in {}", number(v), from.symbol, to.title),
            )
        })
        .collect()
}

// --- Currency -------------------------------------------------------------------------------

/// The currencies the European Central Bank publishes (and the euro), for knowing a query is
/// about money before any rates are read.
const CODES: &[&str] = &[
    "eur", "usd", "jpy", "bgn", "czk", "dkk", "gbp", "huf", "pln", "ron", "sek", "chf", "isk",
    "nok", "try", "aud", "brl", "cad", "cny", "hkd", "idr", "ils", "inr", "krw", "mxn", "myr",
    "nzd", "php", "sgd", "thb", "zar",
];

/// A currency by its code, symbol or everyday name.
fn currency_named(name: &str) -> Option<&'static str> {
    let code = match name {
        "$" | "dollar" | "dollars" | "us dollars" | "bucks" => "usd",
        "€" | "euro" | "euros" => "eur",
        "£" | "pound" | "pounds" | "quid" | "sterling" => "gbp",
        "₹" | "rupee" | "rupees" | "rs" => "inr",
        "¥" | "yen" => "jpy",
        "yuan" | "rmb" | "renminbi" => "cny",
        "₩" | "won" => "krw",
        "franc" | "francs" => "chf",
        "real" | "reais" => "brl",
        "zloty" => "pln",
        "lira" => "try",
        "rand" => "zar",
        other => return CODES.iter().find(|c| **c == other).copied(),
    };
    Some(code)
}

/// "100 usd", "100usd", "$100", "€ 5".
fn money(lhs: &str) -> Option<(f64, &'static str)> {
    for sym in ["$", "€", "£", "₹", "¥", "₩"] {
        if let Some(rest) = lhs.strip_prefix(sym) {
            return Some((eval(rest)?, currency_named(sym)?));
        }
    }
    amount_and_name(lhs, currency_named)
}

fn currency(q: &str, k: &Know<'_>) -> Option<Answer> {
    let (lhs, rhs) = split_target(q)?;
    let to = currency_named(rhs)?;
    let (v, from) = money(lhs)?;
    let Some(rates) = k.rates else {
        // Asked about money with no rates kept and none read: say why, nothing to copy.
        return k.rates_error.map(|why| Answer {
            text: "No exchange rates yet".into(),
            note: why.to_string(),
            copy: false,
        });
    };
    let out = rates.convert(v, from, to)?;
    let day = jiff::civil::Date::strptime("%Y-%m-%d", &rates.date)
        .map(|d| d.strftime("%a %-d %b %Y").to_string())
        .unwrap_or_else(|_| rates.date.clone());
    Some(Answer::new(
        format!("{out:.2} {}", to.to_uppercase()),
        format!("Rate of {day} \u{b7} European Central Bank"),
    ))
}

/// Whether `q` converts money (so rates are wanted).
pub fn wants_rates(q: &str) -> bool {
    let q = q.trim().to_lowercase();
    split_target(&q).is_some_and(|(lhs, rhs)| currency_named(rhs).is_some() && money(lhs).is_some())
}

// --- Time zones -----------------------------------------------------------------------------

/// Everyday names for zones whose city is not in the zone's own name.
const ALIASES: &[(&str, &str)] = &[
    ("nyc", "America/New_York"),
    ("ny", "America/New_York"),
    ("new york city", "America/New_York"),
    ("boston", "America/New_York"),
    ("washington", "America/New_York"),
    ("dc", "America/New_York"),
    ("miami", "America/New_York"),
    ("atlanta", "America/New_York"),
    ("est", "America/New_York"),
    ("edt", "America/New_York"),
    ("eastern", "America/New_York"),
    ("et", "America/New_York"),
    ("chicago", "America/Chicago"),
    ("dallas", "America/Chicago"),
    ("houston", "America/Chicago"),
    ("cst", "America/Chicago"),
    ("cdt", "America/Chicago"),
    ("central", "America/Chicago"),
    ("mst", "America/Denver"),
    ("mdt", "America/Denver"),
    ("mountain", "America/Denver"),
    ("la", "America/Los_Angeles"),
    ("sf", "America/Los_Angeles"),
    ("san francisco", "America/Los_Angeles"),
    ("seattle", "America/Los_Angeles"),
    ("silicon valley", "America/Los_Angeles"),
    ("pst", "America/Los_Angeles"),
    ("pdt", "America/Los_Angeles"),
    ("pacific", "America/Los_Angeles"),
    ("pt", "America/Los_Angeles"),
    ("uk", "Europe/London"),
    ("england", "Europe/London"),
    ("gmt", "Europe/London"),
    ("bst", "Europe/London"),
    ("ireland", "Europe/Dublin"),
    ("cet", "Europe/Berlin"),
    ("cest", "Europe/Berlin"),
    ("germany", "Europe/Berlin"),
    ("munich", "Europe/Berlin"),
    ("france", "Europe/Paris"),
    ("spain", "Europe/Madrid"),
    ("italy", "Europe/Rome"),
    ("milan", "Europe/Rome"),
    ("netherlands", "Europe/Amsterdam"),
    ("switzerland", "Europe/Zurich"),
    ("geneva", "Europe/Zurich"),
    ("russia", "Europe/Moscow"),
    ("msk", "Europe/Moscow"),
    ("turkey", "Europe/Istanbul"),
    ("ist", "Asia/Kolkata"),
    ("india", "Asia/Kolkata"),
    ("delhi", "Asia/Kolkata"),
    ("new delhi", "Asia/Kolkata"),
    ("mumbai", "Asia/Kolkata"),
    ("bombay", "Asia/Kolkata"),
    ("bangalore", "Asia/Kolkata"),
    ("bengaluru", "Asia/Kolkata"),
    ("hyderabad", "Asia/Kolkata"),
    ("chennai", "Asia/Kolkata"),
    ("pune", "Asia/Kolkata"),
    ("calcutta", "Asia/Kolkata"),
    ("pakistan", "Asia/Karachi"),
    ("uae", "Asia/Dubai"),
    ("abu dhabi", "Asia/Dubai"),
    ("china", "Asia/Shanghai"),
    ("beijing", "Asia/Shanghai"),
    ("shenzhen", "Asia/Shanghai"),
    ("japan", "Asia/Tokyo"),
    ("jst", "Asia/Tokyo"),
    ("osaka", "Asia/Tokyo"),
    ("korea", "Asia/Seoul"),
    ("kst", "Asia/Seoul"),
    ("vietnam", "Asia/Ho_Chi_Minh"),
    ("hanoi", "Asia/Ho_Chi_Minh"),
    ("saigon", "Asia/Ho_Chi_Minh"),
    ("thailand", "Asia/Bangkok"),
    ("indonesia", "Asia/Jakarta"),
    ("philippines", "Asia/Manila"),
    ("australia", "Australia/Sydney"),
    ("aest", "Australia/Sydney"),
    ("aedt", "Australia/Sydney"),
    ("canberra", "Australia/Sydney"),
    ("nz", "Pacific/Auckland"),
    ("new zealand", "Pacific/Auckland"),
    ("wellington", "Pacific/Auckland"),
    ("brazil", "America/Sao_Paulo"),
    ("rio", "America/Sao_Paulo"),
    ("mexico", "America/Mexico_City"),
    ("canada", "America/Toronto"),
    ("ottawa", "America/Toronto"),
    ("montreal", "America/Toronto"),
    ("vancouver", "America/Vancouver"),
    ("egypt", "Africa/Cairo"),
    ("kenya", "Africa/Nairobi"),
    ("nigeria", "Africa/Lagos"),
    ("south africa", "Africa/Johannesburg"),
    ("utc", "UTC"),
    ("z", "UTC"),
    ("zulu", "UTC"),
];

/// Every place name the time zone database knows (each zone's city: "tokyo", "new york";
/// "asia/tokyo" too) and the everyday names above. Blocking (it lists the database's
/// folder): for a background thread.
pub fn read_places() -> HashMap<String, String> {
    let mut m = HashMap::new();
    for name in jiff::tz::db().available() {
        let name = name.as_str();
        // Old and odd names ("posix/…", "Etc/GMT+5", "US/Eastern") stay findable by their full
        // name only.
        m.insert(name.to_lowercase(), name.to_string());
        if name.contains('/')
            && !name.starts_with("Etc/")
            && !name.starts_with("posix")
            && let Some(city) = name.rsplit('/').next()
        {
            m.entry(city.replace('_', " ").to_lowercase())
                .or_insert_with(|| name.to_string());
        }
    }
    for (place, zone) in ALIASES {
        m.insert(place.to_string(), zone.to_string());
    }
    m
}

/// The zone a place names: "here" (or nothing) is this computer's; `Err` when the place is
/// known but its zone is not loaded yet.
fn zone_for<'a>(
    place: &str,
    z: &'a Zones,
) -> Option<Result<(&'a jiff::tz::TimeZone, String), String>> {
    let place = place.trim();
    if place.is_empty() || place == "here" || place == "local" {
        return Some(Ok((z.local.as_ref()?, "Here".into())));
    }
    let name = z.places.get(place)?;
    Some(match z.loaded.get(name) {
        Some(tz) => Ok((tz, city(name))),
        None => Err(name.clone()),
    })
}

/// A zone's city as people write it ("America/New_York" → "New York").
fn city(zone: &str) -> String {
    zone.rsplit('/').next().unwrap_or(zone).replace('_', " ")
}

/// "5pm", "5:30 pm", "17:00", "noon", "midnight" at the start of `s`: (hour, minute, the rest).
fn clock_time(s: &str) -> Option<(i8, i8, &str)> {
    for (word, h) in [("noon", 12), ("midnight", 0)] {
        if let Some(rest) = s.strip_prefix(word) {
            return Some((h, 0, rest.trim()));
        }
    }
    let digits = |s: &str| s.chars().take_while(char::is_ascii_digit).count();
    let n = digits(s);
    if n == 0 || n > 2 {
        return None;
    }
    let mut h: i8 = s[..n].parse().ok()?;
    let mut rest = &s[n..];
    let mut m: i8 = 0;
    let mut colon = false;
    if let Some(r) = rest.strip_prefix(':') {
        let k = digits(r);
        if k != 2 {
            return None;
        }
        m = r[..2].parse().ok()?;
        rest = &r[2..];
        colon = true;
    }
    let r = rest.trim_start();
    let half = if let Some(r) = r.strip_prefix("am").or_else(|| r.strip_prefix("a.m.")) {
        rest = r;
        Some(false)
    } else if let Some(r) = r.strip_prefix("pm").or_else(|| r.strip_prefix("p.m.")) {
        rest = r;
        Some(true)
    } else {
        None
    };
    // A bare number is no time ("5 london"): it needs its minutes or am/pm.
    if !colon && half.is_none() {
        return None;
    }
    // The word ends there ("5 pmx" is not a time).
    if rest.chars().next().is_some_and(char::is_alphanumeric) {
        return None;
    }
    match half {
        Some(pm) if (1..=12).contains(&h) => h = h % 12 + if pm { 12 } else { 0 },
        Some(_) => return None,
        None if h > 23 => return None,
        None => {}
    }
    (m < 60).then_some((h, m, rest.trim()))
}

/// The time zone queries: "time in tokyo", "tokyo time", "now in nyc", "5pm london in tokyo",
/// "17:00 in tokyo" (from here).
fn time(q: &str, k: &Know<'_>) -> Option<Answer> {
    let z = k.zones;
    let place_now = q
        .strip_prefix("time in ")
        .or_else(|| q.strip_prefix("now in "))
        .or_else(|| q.strip_prefix("time at "))
        .or_else(|| q.strip_suffix(" time"));
    if let Some(place) = place_now {
        let (tz, name) = zone_for(place, z)?.ok()?;
        let there = k.now.to_zoned_datetime(tz.clone());
        return Some(Answer::new(
            clock(&there, k.h12, true),
            format!("{name} \u{b7} {}", offset_note(&there, k)),
        ));
    }
    let (lhs, rhs) = split_target(q)?;
    let (h, m, from) = clock_time(lhs)?;
    let (from_tz, from_name) = zone_for(from, z)?.ok()?;
    let (to_tz, to_name) = zone_for(rhs, z)?.ok()?;
    let today = k.now.to_zoned_datetime(from_tz.clone()).date();
    let at = from_tz.to_zoned_datetime(today.at(h, m, 0, 0)).ok()?;
    let there = at.with_time_zone(to_tz.clone());
    let from_text = if from_name == "Here" {
        clock(&at, k.h12, false)
    } else {
        format!("{} in {from_name}", clock(&at, k.h12, false))
    };
    Some(Answer::new(
        clock(&there, k.h12, there.date() != at.date()),
        format!("{to_name} \u{b7} {from_text}"),
    ))
}

/// A time as the clock shows it, with its day when `day`.
fn clock(t: &jiff::ZonedDateTime, h12: bool, day: bool) -> String {
    let time = if h12 {
        t.strftime("%-I:%M %p").to_string()
    } else {
        t.strftime("%H:%M").to_string()
    };
    if day {
        format!("{time} \u{b7} {}", t.strftime("%a %-d %b"))
    } else {
        time
    }
}

/// "UTC+9 · 3 h 30 min ahead" (of here).
fn offset_note(t: &jiff::ZonedDateTime, k: &Know<'_>) -> String {
    let secs = t.offset().seconds();
    let utc = format!(
        "UTC{}{}{}",
        if secs < 0 { '-' } else { '+' },
        secs.abs() / 3600,
        if secs.abs() % 3600 != 0 {
            format!(":{:02}", secs.abs() % 3600 / 60)
        } else {
            String::new()
        }
    );
    let here = k
        .zones
        .local
        .as_ref()
        .map_or(0, |l| l.to_offset(k.now).seconds());
    let d = secs - here;
    if d == 0 {
        return format!("{utc} \u{b7} same time as here");
    }
    let (hh, mm) = (d.abs() / 3600, d.abs() % 3600 / 60);
    let span = match (hh, mm) {
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    };
    format!(
        "{utc} \u{b7} {span} {}",
        if d > 0 { "ahead" } else { "behind" }
    )
}

/// The zones `q` names that are known and not loaded yet (to load off the UI thread).
pub fn zones_wanted(q: &str, z: &Zones) -> Vec<String> {
    let q = q.trim().to_lowercase();
    let q = q.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut places: Vec<&str> = Vec::new();
    if let Some(p) = q
        .strip_prefix("time in ")
        .or_else(|| q.strip_prefix("now in "))
        .or_else(|| q.strip_prefix("time at "))
        .or_else(|| q.strip_suffix(" time"))
    {
        places.push(p);
    } else if let Some((lhs, rhs)) = split_target(&q)
        && let Some((_, _, from)) = clock_time(lhs)
    {
        places.extend([from, rhs]);
    }
    places
        .into_iter()
        .filter_map(|p| zone_for(p, z)?.err())
        .collect()
}

// --- Dates ----------------------------------------------------------------------------------

const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

/// "dec 25", "25 december", "25 dec 2027", "2026-12-25", "today", "tomorrow", "yesterday".
/// Without a year: the next one from `today` when `ahead`, else the last one.
pub(super) fn day(s: &str, today: jiff::civil::Date, ahead: bool) -> Option<jiff::civil::Date> {
    use jiff::ToSpan;
    let s = s.trim().trim_end_matches(',');
    match s {
        "today" | "now" => return Some(today),
        "tomorrow" => return today.checked_add(1.day()).ok(),
        "yesterday" => return today.checked_sub(1.day()).ok(),
        _ => {}
    }
    if let Ok(d) = jiff::civil::Date::strptime("%Y-%m-%d", s) {
        return Some(d);
    }
    let words: Vec<&str> = s.split([' ', ',']).filter(|w| !w.is_empty()).collect();
    let month = |w: &str| {
        let w = w.trim_end_matches('.');
        MONTHS
            .iter()
            .position(|m| w.starts_with(m))
            .map(|i| i as i8 + 1)
    };
    let num = |w: &str| {
        w.trim_end_matches(|c: char| c.is_alphabetic())
            .parse::<i16>()
            .ok()
    };
    let (m, d, y) = match words.as_slice() {
        [a, b] => match (month(a), month(b)) {
            (Some(m), None) => (m, num(b)?, None),
            (None, Some(m)) => (m, num(a)?, None),
            _ => return None,
        },
        [a, b, c] => match (month(a), month(b)) {
            (Some(m), None) => (m, num(b)?, Some(num(c)?)),
            (None, Some(m)) => (m, num(a)?, Some(num(c)?)),
            _ => return None,
        },
        _ => return None,
    };
    let d = i8::try_from(d).ok()?;
    if let Some(y) = y {
        return jiff::civil::Date::new(y, m, d).ok();
    }
    let this = jiff::civil::Date::new(today.year(), m, d).ok()?;
    Some(match (ahead, this < today, this > today) {
        (true, true, _) => jiff::civil::Date::new(today.year() + 1, m, d).ok()?,
        (false, _, true) => jiff::civil::Date::new(today.year() - 1, m, d).ok()?,
        _ => this,
    })
}

/// "45 days", "2 weeks", "3 months", "1 year", "10d".
fn span(s: &str) -> Option<jiff::Span> {
    use jiff::ToSpan;
    let s = s.trim();
    let n = s.chars().take_while(char::is_ascii_digit).count();
    let v: i64 = s.get(..n)?.parse().ok()?;
    let unit = s[n..].trim();
    Some(match unit {
        "d" | "day" | "days" => v.days(),
        "w" | "wk" | "wks" | "week" | "weeks" => v.weeks(),
        "mo" | "month" | "months" => v.months(),
        "y" | "yr" | "yrs" | "year" | "years" => v.years(),
        _ => return None,
    })
}

fn date_text(d: jiff::civil::Date) -> String {
    d.strftime("%a %-d %b %Y").to_string()
}

/// Date maths: "today + 45 days", "dec 25 - 2 weeks", "45 days from today", "3 weeks ago",
/// "days until dec 25", "days since jan 1".
fn date(q: &str, today: jiff::civil::Date) -> Option<Answer> {
    let q = q.strip_prefix("how many ").unwrap_or(q);
    for (lead, ahead) in [
        ("days until ", true),
        ("days till ", true),
        ("days to ", true),
        ("days since ", false),
    ] {
        if let Some(rest) = q.strip_prefix(lead) {
            let target = day(rest, today, ahead)?;
            let n = today.until(target).ok()?.get_days();
            let n = if ahead { n } else { -n };
            let note = if ahead {
                format!("Until {}", date_text(target))
            } else {
                format!("Since {}", date_text(target))
            };
            return Some(Answer::new(
                format!("{n} day{}", if n.abs() == 1 { "" } else { "s" }),
                note,
            ));
        }
    }
    if let Some(rest) = q.strip_suffix(" ago") {
        let d = today.checked_sub(span(rest)?).ok()?;
        return Some(Answer::new(date_text(d), format!("{rest} ago")));
    }
    if let Some((amount, base)) = q.split_once(" from ") {
        let from = day(base, today, true)?;
        let d = from.checked_add(span(amount)?).ok()?;
        return Some(Answer::new(date_text(d), format!("{amount} from {base}")));
    }
    // The last sign: a date written 2026-12-25 has its own.
    let (i, sign) = q
        .char_indices()
        .rfind(|(_, c)| *c == '+' || *c == '-')
        .map(|(i, c)| (i, if c == '+' { 1 } else { -1 }))?;
    let base = day(&q[..i], today, true)?;
    let s = span(&q[i + 1..])?;
    let d = if sign > 0 {
        base.checked_add(s)
    } else {
        base.checked_sub(s)
    }
    .ok()?;
    let n = today.until(d).ok()?.get_days();
    let note = match n {
        0 => "Today".to_string(),
        n if n > 0 => format!("In {n} day{}", if n == 1 { "" } else { "s" }),
        n => format!("{} day{} ago", -n, if n == -1 { "" } else { "s" }),
    };
    Some(Answer::new(date_text(d), note))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn zones() -> Zones {
        let mut z = Zones {
            places: Arc::new(read_places()),
            local: jiff::tz::TimeZone::get("Asia/Kolkata").ok(),
            ..Zones::default()
        };
        for name in [
            "Asia/Tokyo",
            "Europe/London",
            "America/New_York",
            "Asia/Kolkata",
            "Europe/Berlin",
        ] {
            z.loaded
                .insert(name.into(), jiff::tz::TimeZone::get(name).unwrap());
        }
        z
    }

    fn know<'a>(z: &'a Zones, rates: Option<&'a Rates>) -> Know<'a> {
        Know {
            zones: z,
            rates,
            rates_error: None,
            h12: false,
            // Wed 25 Nov 2026, 12:00 UTC (17:30 in India).
            now: "2026-11-25T12:00:00Z".parse().unwrap(),
        }
    }

    fn text(q: &str) -> Option<String> {
        let z = zones();
        let r = Rates {
            date: "2026-11-24".into(),
            fetched: 0,
            per_euro: vec![
                ("EUR".into(), 1.0),
                ("USD".into(), 1.1),
                ("INR".into(), 92.4),
            ],
        };
        convert(q, &know(&z, Some(&r))).map(|a| a.text)
    }

    #[test]
    fn units_of_every_kind() {
        assert_eq!(text("5 km in mi").as_deref(), Some("3.10686 mi"));
        assert_eq!(text("5km to miles").as_deref(), Some("3.10686 mi"));
        assert_eq!(text("70 f in c").as_deref(), Some("21.1111 °C"));
        assert_eq!(text("100 °C in °F").as_deref(), Some("212 °F"));
        assert_eq!(text("0 k in c").as_deref(), Some("-273.15 °C"));
        assert_eq!(text("2 GiB in MB").as_deref(), Some("2147.48 MB"));
        assert_eq!(text("1 lb in kg").as_deref(), Some("0.453592 kg"));
        assert_eq!(text("100 km/h in mph").as_deref(), Some("62.1371 mph"));
        assert_eq!(text("1 gal in l").as_deref(), Some("3.78541 l"));
        assert_eq!(text("12 in in cm").as_deref(), Some("30.48 cm"));
        assert_eq!(text("2*3 ft in m").as_deref(), Some("1.8288 m"));
        assert_eq!(text("1.5 fl oz in ml").as_deref(), Some("44.3603 ml"));
        // Different kinds never convert.
        assert_eq!(text("5 km in kg"), None);
        assert_eq!(text("5 cm"), None);
    }

    #[test]
    fn money_by_code_symbol_or_name_and_pounds_by_what_they_become() {
        assert_eq!(text("100 usd in inr").as_deref(), Some("8400.00 INR"));
        assert_eq!(text("$100 to inr").as_deref(), Some("8400.00 INR"));
        assert_eq!(text("110 dollars in euros").as_deref(), Some("100.00 EUR"));
        // A weight when the other side is a weight.
        assert_eq!(text("100 pounds in kg").as_deref(), Some("45.3592 kg"));
        let z = zones();
        let mut k = know(&z, None);
        assert!(
            convert("100 usd in inr", &k).is_none(),
            "nothing until rates"
        );
        k.rates_error = Some("No connection to the European Central Bank");
        let a = convert("100 usd in inr", &k).unwrap();
        assert!(!a.copy && a.note.contains("No connection"));
        assert!(wants_rates("5 eur in usd") && !wants_rates("5 km in mi"));
    }

    #[test]
    fn times_across_zones() {
        assert_eq!(
            text("5pm london in tokyo").as_deref(),
            Some("02:00 \u{b7} Thu 26 Nov")
        );
        assert_eq!(text("noon utc in ist"), None, "UTC not loaded in the test");
        assert_eq!(text("17:00 in tokyo").as_deref(), Some("20:30"));
        assert_eq!(
            text("time in tokyo").as_deref(),
            Some("21:00 \u{b7} Wed 25 Nov")
        );
        assert_eq!(text("nyc time").as_deref(), Some("07:00 \u{b7} Wed 25 Nov"));
        assert_eq!(text("3pm ist in berlin").as_deref(), Some("10:30"));
        // A bare number is no time; an unknown place no answer.
        assert_eq!(text("5 london in tokyo"), None);
        assert_eq!(text("time in nowhereville"), None);
        let z = zones();
        assert_eq!(zones_wanted("9am utc in tokyo", &z), ["UTC"]);
        assert!(zones_wanted("9am london in tokyo", &z).is_empty());
    }

    #[test]
    fn date_maths() {
        assert_eq!(text("today + 45 days").as_deref(), Some("Sat 9 Jan 2027"));
        assert_eq!(text("today - 1 week").as_deref(), Some("Wed 18 Nov 2026"));
        assert_eq!(text("dec 25 + 1 day").as_deref(), Some("Sat 26 Dec 2026"));
        assert_eq!(text("days until dec 25").as_deref(), Some("30 days"));
        assert_eq!(text("days until 25 december").as_deref(), Some("30 days"));
        assert_eq!(text("days until jan 1").as_deref(), Some("37 days"));
        assert_eq!(text("days since jan 1").as_deref(), Some("328 days"));
        assert_eq!(text("days until 2026-11-26").as_deref(), Some("1 day"));
        assert_eq!(
            text("2 weeks from today").as_deref(),
            Some("Wed 9 Dec 2026")
        );
        assert_eq!(text("3 days ago").as_deref(), Some("Sun 22 Nov 2026"));
        assert_eq!(text("today"), None);
    }

    #[test]
    fn numbers_read_as_people_write_them() {
        assert_eq!(number(3.106_855_961), "3.10686");
        assert_eq!(number(1609.344), "1609.34");
        assert_eq!(number(2_147_483_648.0), "2147483648");
        assert_eq!(number(0.000_123_456_7), "0.000123457");
        assert_eq!(number(-0.0), "0");
    }
}
