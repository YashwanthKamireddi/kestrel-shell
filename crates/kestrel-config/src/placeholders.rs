//! Placeholders in saved texts (`[[snippets]]`) and links (`[[quicklinks]]`): one syntax and
//! one parser for both, Raycast's dynamic placeholders (manual.raycast.com/dynamic-placeholders):
//!
//! - `{clipboard}`: the text on the clipboard;
//! - `{selection}`: the text selected in the app in front (Raycast's): read from the primary
//!   selection when the template is filled in, never kept (`clipboard::selection_text`, refused
//!   while the session is locked or the screen shared);
//! - `{date}`, `{time}`: now, as 2026-12-14 and 14:05; `offset="+2d"` moves it (`+` or `-`, then
//!   a number and y, M (months), w, d, h, m (minutes) or s; several, space-separated:
//!   `offset="+1d -2h"`) and `format="%d %b"` writes it (strftime);
//! - `{uuid}`: a new random UUID (version 4);
//! - `{argument name="who" default="you"}`, and `{query}` (an argument with no name): what is
//!   typed after the keyword.
//!
//! Each may end in modifiers, applied left to right: `{clipboard | trim | upper}`; `trim`,
//! `upper`, `lower`, `urlencode`, `json` (a JSON string, quotes included). In a link every
//! value is URL-encoded as it goes in.
//!
//! A `{` that does not start one of these names is text, so code and JSON in a snippet stay as
//! written. One that does but is written wrong (an unknown modifier, a bad offset or format) is
//! a mistake in config.toml, said with its line when the file is read, never at paste time.
//!
//! Arguments: the launcher has one field, so an argument is what is typed after the keyword
//! (`;sig John`, `gh serde`), as KRunner's web shortcuts take theirs. Several arguments with
//! different names take its words in order, the last one the rest; "two words" in double
//! quotes are one. An argument left empty is its `default`.
//!
//! `{cursor}` (Raycast's caret mark) is a mistake, said with its line: the caret could only be
//! put there by pressing Left after the paste, and an app may take those presses before it has
//! inserted the pasted text (Wayland says nothing when it has), leaving the caret anywhere.
//! Raycast places it through the app's accessibility API, which Wayland apps don't offer.

/// A text with placeholders, as written in config.toml.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Template {
    raw: String,
    parts: Vec<Part>,
}

#[derive(Clone, Debug, PartialEq)]
enum Part {
    Text(String),
    Hole(Hole),
}

#[derive(Clone, Debug, PartialEq)]
struct Hole {
    what: What,
    mods: Vec<Modifier>,
}

#[derive(Clone, Debug, PartialEq)]
enum What {
    Clipboard,
    Selection,
    /// Now, moved by `offset` (amount, unit) and written in `format`.
    Now {
        offset: Vec<(i64, char)>,
        format: String,
    },
    Uuid,
    /// What is typed after the keyword ("" for `{query}` and an unnamed argument).
    Argument {
        name: String,
        default: String,
    },
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Modifier {
    Trim,
    Upper,
    Lower,
    UrlEncode,
    Json,
}

/// What filling in needs from where it is used.
pub struct Fill<'a> {
    /// The clipboard's text, read only when the template has `{clipboard}`
    /// (`Template::needs_clipboard`); None: it has no text.
    pub clipboard: Option<&'a str>,
    /// The selection's text, read only when the template has `{selection}`
    /// (`Template::needs_selection`).
    pub selection: Option<&'a str>,
    /// What was typed after the keyword.
    pub args: &'a str,
    pub now: chrono::DateTime<chrono::Local>,
    /// A link: every value URL-encoded.
    pub url: bool,
}

/// A template filled in.
#[derive(Clone, Debug, PartialEq)]
pub struct Filled {
    pub text: String,
}

impl<'de> serde::Deserialize<'de> for Template {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Template, D::Error> {
        let raw = <String as serde::Deserialize>::deserialize(d)?;
        Template::parse(&raw).map_err(serde::de::Error::custom)
    }
}

/// Written back as it was written.
impl serde::Serialize for Template {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(&self.raw)
    }
}

impl Template {
    /// `raw` read; a placeholder written wrong is said (with the text around it).
    pub fn parse(raw: &str) -> Result<Template, String> {
        let mut parts = Vec::new();
        let mut text = String::new();
        let mut rest = raw;
        while let Some(at) = rest.find('{') {
            text.push_str(&rest[..at]);
            let after = &rest[at + 1..];
            let name_len = after
                .find(|c: char| !c.is_ascii_lowercase())
                .unwrap_or(after.len());
            let name = &after[..name_len];
            let opens = after[name_len..].starts_with(['}', '|', ' ']);
            if !opens || !KNOWN.contains(&name) {
                text.push('{');
                rest = after;
                continue;
            }
            let Some(close) = after.find('}') else {
                return Err(format!("{{{name} is not closed with }}"));
            };
            let hole = hole(name, &after[name_len..close])
                .map_err(|why| format!("{{{}}}: {why}", &after[..close]))?;
            if !text.is_empty() {
                parts.push(Part::Text(std::mem::take(&mut text)));
            }
            parts.push(Part::Hole(hole));
            rest = &after[close + 1..];
        }
        text.push_str(rest);
        if !text.is_empty() {
            parts.push(Part::Text(text));
        }
        Ok(Template {
            raw: raw.to_string(),
            parts,
        })
    }

    /// As written.
    pub fn raw(&self) -> &str {
        &self.raw
    }

    fn holes(&self) -> impl Iterator<Item = &What> {
        self.parts.iter().filter_map(|p| match p {
            Part::Hole(h) => Some(&h.what),
            Part::Text(_) => None,
        })
    }

    pub fn needs_clipboard(&self) -> bool {
        self.holes().any(|w| *w == What::Clipboard)
    }

    pub fn needs_selection(&self) -> bool {
        self.holes().any(|w| *w == What::Selection)
    }

    /// Its arguments' names, each once, in the order they first appear.
    fn arguments(&self) -> Vec<&str> {
        let mut names: Vec<&str> = Vec::new();
        for w in self.holes() {
            if let What::Argument { name, .. } = w
                && !names.contains(&name.as_str())
            {
                names.push(name);
            }
        }
        names
    }

    /// It takes what is typed after its keyword.
    pub fn takes_argument(&self) -> bool {
        !self.arguments().is_empty()
    }

    /// Filled in now; Err says why it can't be (no text on the clipboard, no randomness).
    pub fn expand(&self, f: &Fill<'_>) -> Result<Filled, String> {
        let names = self.arguments();
        let values = split_args(f.args, names.len());
        let mut out = String::new();
        for p in &self.parts {
            let h = match p {
                Part::Text(t) => {
                    out.push_str(t);
                    continue;
                }
                Part::Hole(h) => h,
            };
            let value = match &h.what {
                What::Clipboard => f.clipboard.ok_or("the clipboard has no text")?.to_string(),
                What::Selection => f.selection.ok_or("nothing is selected")?.to_string(),
                What::Now { offset, format } => moved(f.now, offset)
                    .ok_or("the date moved by its offset is out of range")?
                    .format(format)
                    .to_string(),
                What::Uuid => uuid()?,
                What::Argument { name, default } => {
                    let i = names.iter().position(|n| n == name).unwrap_or(0);
                    match values.get(i).map(String::as_str) {
                        Some(v) if !v.is_empty() => v.to_string(),
                        _ => default.clone(),
                    }
                }
            };
            let value = h.mods.iter().fold(value, |v, m| m.apply(&v));
            if f.url {
                out.push_str(&url_encode(&value));
            } else {
                out.push_str(&value);
            }
        }
        Ok(Filled { text: out })
    }
}

/// The names a placeholder can have (`{query}` is an argument with no name).
const KNOWN: [&str; 8] = [
    "clipboard",
    "selection",
    "date",
    "time",
    "uuid",
    "cursor",
    "argument",
    "query",
];

/// A placeholder named `name`, from what follows its name up to its `}`: attributes, then
/// modifiers.
fn hole(name: &str, inside: &str) -> Result<Hole, String> {
    let (attrs, mods) = inside.split_once('|').unwrap_or((inside, ""));
    let attrs = attributes(attrs)?;
    let mods = if mods.trim().is_empty() && !inside.contains('|') {
        Vec::new()
    } else {
        mods.split('|')
            .map(|m| Modifier::named(m.trim()))
            .collect::<Result<Vec<_>, _>>()?
    };
    let allowed: &[&str] = match name {
        "date" | "time" => &["offset", "format"],
        "argument" => &["name", "default"],
        "query" => &["default"],
        _ => &[],
    };
    if let Some((k, _)) = attrs.iter().find(|(k, _)| !allowed.contains(&k.as_str())) {
        return Err(format!("{{{name}}} has no {k:?}"));
    }
    let get = |k: &str| attrs.iter().find(|(a, _)| a == k).map(|(_, v)| v.clone());
    let what = match name {
        "clipboard" => What::Clipboard,
        "selection" => What::Selection,
        "uuid" => What::Uuid,
        "cursor" => {
            return Err(
                "{cursor} is not supported: an app may take the key presses that would place the \
                 caret before it has inserted the paste"
                    .into(),
            );
        }
        "date" | "time" => {
            let format = get("format")
                .unwrap_or_else(|| if name == "date" { "%Y-%m-%d" } else { "%H:%M" }.to_string());
            if chrono::format::StrftimeItems::new(&format)
                .any(|i| matches!(i, chrono::format::Item::Error))
            {
                return Err(format!("format {format:?} is not a strftime format"));
            }
            What::Now {
                offset: get("offset").map_or(Ok(Vec::new()), |o| offset(&o))?,
                format,
            }
        }
        _ => What::Argument {
            name: get("name").unwrap_or_default(),
            default: get("default").unwrap_or_default(),
        },
    };
    Ok(Hole { what, mods })
}

/// `name="value" other=word`: each key and its value (quoted, or up to the next space).
fn attributes(s: &str) -> Result<Vec<(String, String)>, String> {
    let mut out = Vec::new();
    let mut rest = s.trim_start();
    while !rest.is_empty() {
        let Some(eq) = rest.find('=') else {
            return Err(format!("{rest:?} is not key=\"value\""));
        };
        let key = rest[..eq].trim();
        if key.is_empty() || !key.chars().all(|c| c.is_ascii_lowercase()) {
            return Err(format!("{key:?} is not a key"));
        }
        let after = &rest[eq + 1..];
        let (value, next) = match after.strip_prefix('"') {
            Some(q) => {
                let end = q.find('"').ok_or("a quote is not closed")?;
                (&q[..end], &q[end + 1..])
            }
            None => {
                let end = after.find(char::is_whitespace).unwrap_or(after.len());
                (&after[..end], &after[end..])
            }
        };
        out.push((key.to_string(), value.to_string()));
        rest = next.trim_start();
    }
    Ok(out)
}

/// `"+2d"`, `"-1w +3h"`: each term's signed amount and unit.
fn offset(s: &str) -> Result<Vec<(i64, char)>, String> {
    s.split_whitespace()
        .map(|t| {
            let bad = || format!("offset {t:?} is not +/- a number and y, M, w, d, h, m or s");
            let sign = match t.chars().next() {
                Some('+') => 1,
                Some('-') => -1,
                _ => return Err(bad()),
            };
            let unit = t.chars().next_back().filter(|u| "yMwdhms".contains(*u));
            let n = unit
                .and_then(|_| t.get(1..t.len() - 1))
                .and_then(|n| n.parse::<i64>().ok());
            match (unit, n) {
                (Some(u), Some(n)) if t.len() > 2 => Ok((sign * n, u)),
                _ => Err(bad()),
            }
        })
        .collect()
}

/// `now` moved by `offset`; None past the calendar's range.
fn moved(
    now: chrono::DateTime<chrono::Local>,
    offset: &[(i64, char)],
) -> Option<chrono::DateTime<chrono::Local>> {
    offset.iter().try_fold(now, |t, &(n, unit)| {
        let months = |m: i64| {
            let k = chrono::Months::new(u32::try_from(m.unsigned_abs()).ok()?);
            if m < 0 {
                t.checked_sub_months(k)
            } else {
                t.checked_add_months(k)
            }
        };
        match unit {
            'y' => months(n.checked_mul(12)?),
            'M' => months(n),
            _ => {
                let secs = n.checked_mul(match unit {
                    'w' => 604_800,
                    'd' => 86_400,
                    'h' => 3_600,
                    'm' => 60,
                    _ => 1,
                })?;
                t.checked_add_signed(chrono::TimeDelta::try_seconds(secs)?)
            }
        }
    })
}

/// `args` as `n` values: the words in order, the last value the rest; "quoted words" are one.
fn split_args(args: &str, n: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut rest = args.trim();
    while out.len() + 1 < n && !rest.is_empty() {
        let (word, next) = match rest.strip_prefix('"').and_then(|q| q.split_once('"')) {
            Some(quoted) => quoted,
            None => rest.split_once(char::is_whitespace).unwrap_or((rest, "")),
        };
        out.push(word.to_string());
        rest = next.trim_start();
    }
    let last = rest.trim();
    let last = last
        .strip_prefix('"')
        .and_then(|l| l.strip_suffix('"'))
        .unwrap_or(last);
    out.push(last.to_string());
    out
}

/// A random (version 4) UUID, from the kernel's randomness.
fn uuid() -> Result<String, String> {
    let mut b = [0u8; 16];
    // Safety: getrandom(2) writes at most `b.len()` bytes into `b`.
    let n = unsafe { libc::getrandom(b.as_mut_ptr().cast(), b.len(), 0) };
    if usize::try_from(n).ok() != Some(b.len()) {
        return Err("the kernel gave no random bytes for {uuid}".into());
    }
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    let h: String = b.iter().map(|x| format!("{x:02x}")).collect();
    Ok(format!(
        "{}-{}-{}-{}-{}",
        &h[..8],
        &h[8..12],
        &h[12..16],
        &h[16..20],
        &h[20..]
    ))
}

/// Percent-encoding as RFC 3986 has it (JavaScript's encodeURIComponent): every byte but the
/// unreserved letters, a space as %20.
pub fn url_encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

impl Modifier {
    fn named(s: &str) -> Result<Modifier, String> {
        Ok(match s {
            "trim" => Modifier::Trim,
            "upper" => Modifier::Upper,
            "lower" => Modifier::Lower,
            "urlencode" => Modifier::UrlEncode,
            "json" => Modifier::Json,
            _ => {
                return Err(format!(
                    "{s:?} is not a modifier (trim, upper, lower, urlencode, json)"
                ));
            }
        })
    }

    fn apply(self, v: &str) -> String {
        match self {
            Modifier::Trim => v.trim().to_string(),
            Modifier::Upper => v.to_uppercase(),
            Modifier::Lower => v.to_lowercase(),
            Modifier::UrlEncode => url_encode(v),
            // A string always serialises.
            Modifier::Json => serde_json::to_string(v).unwrap_or_default(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Fill, Filled, Template};

    /// 2026-12-14 09:30:00, here.
    fn now() -> chrono::DateTime<chrono::Local> {
        use chrono::TimeZone;
        chrono::Local
            .with_ymd_and_hms(2026, 12, 14, 9, 30, 0)
            .single()
            .unwrap()
    }

    fn fill(t: &str, args: &str, clip: Option<&str>) -> Filled {
        Template::parse(t)
            .unwrap()
            .expand(&Fill {
                clipboard: clip,
                selection: Some(" Selected "),
                args,
                now: now(),
                url: false,
            })
            .unwrap()
    }

    fn text(t: &str, args: &str) -> String {
        fill(t, args, Some(" Copied ")).text
    }

    #[test]
    fn dates_times_and_offsets() {
        assert_eq!(text("{date} {time}", ""), "2026-12-14 09:30");
        assert_eq!(text("{date offset=\"+2d\"}", ""), "2026-12-16");
        assert_eq!(
            text("{date offset=\"-1M +1w\" format=\"%d %b %Y\"}", ""),
            "21 Nov 2026"
        );
        assert_eq!(text("{time offset=\"+90m\"}", ""), "11:00");
        assert_eq!(text("{date offset=\"+1y\"}", ""), "2027-12-14");
    }

    #[test]
    fn clipboard_with_modifiers_and_braces_that_are_text() {
        assert_eq!(text("<{clipboard | trim | upper}>", ""), "<COPIED>");
        assert_eq!(text("{clipboard|json}", ""), "\" Copied \"");
        assert_eq!(text("{clipboard | trim | urlencode}", ""), "Copied");
        assert_eq!(
            text("fn main() {} {\"a\": 1} {dates} {selections}", ""),
            "fn main() {} {\"a\": 1} {dates} {selections}"
        );
        let no_text = Template::parse("{clipboard}").unwrap().expand(&Fill {
            clipboard: None,
            selection: None,
            args: "",
            now: now(),
            url: false,
        });
        assert!(no_text.is_err());
        assert_eq!(text("<{selection | trim}>", ""), "<Selected>");
        assert!(Template::parse("{selection}").unwrap().needs_selection());
    }

    #[test]
    fn arguments_are_what_is_typed_after_the_keyword() {
        let t = "Thanks, {argument name=who default=team}!";
        assert_eq!(text(t, "John"), "Thanks, John!");
        assert_eq!(text(t, ""), "Thanks, team!");
        assert_eq!(text(t, "John Smith"), "Thanks, John Smith!");
        let two = "{argument name=\"to\"} on {argument name=\"day\" default=\"Monday\"} ({argument name=to | upper})";
        assert_eq!(text(two, "Ana Friday 10am"), "Ana on Friday 10am (ANA)");
        assert_eq!(
            text(two, "\"Ana Lee\" Friday"),
            "Ana Lee on Friday (ANA LEE)"
        );
        assert_eq!(text(two, "Ana"), "Ana on Monday (ANA)");
        assert!(Template::parse(two).unwrap().takes_argument());
        assert!(!Template::parse("{date}").unwrap().takes_argument());
    }

    #[test]
    fn links_encode_every_value() {
        let t = Template::parse("https://github.com/search?q={query}&d={date}").unwrap();
        let f = t
            .expand(&Fill {
                clipboard: None,
                selection: None,
                args: "serde json & co",
                now: now(),
                url: true,
            })
            .unwrap();
        assert_eq!(
            f.text,
            "https://github.com/search?q=serde%20json%20%26%20co&d=2026-12-14"
        );
    }

    #[test]
    fn uuids_are_version_4_and_new_each_time() {
        let a = text("{uuid}", "");
        let b = text("{uuid}", "");
        assert_ne!(a, b);
        assert_eq!(a.len(), 36);
        assert_eq!(&a[14..15], "4");
        assert!("89ab".contains(&a[19..20]));
    }

    #[test]
    fn mistakes_are_said_when_read() {
        for bad in [
            "{date offset=\"+2x\"}",
            "{date offset=\"2d\"}",
            "{date format=\"%Q\"}",
            "{clipboard | shout}",
            "{uuid name=x}",
            "{cursor}",
            "{argument name=\"open}",
            "{date offset=\"+1d\"",
        ] {
            assert!(Template::parse(bad).is_err(), "{bad:?}");
        }
    }
}
