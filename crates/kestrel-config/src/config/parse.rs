//! config.toml's text typed into `Config`, one key at a time when it has to be (E8, Zed's
//! `fallible_options` at kestrel's granularity): a wrong value in one key is said with its line,
//! and that key keeps its last good value while everything else in the file applies. A typo
//! no longer holds back every other edit of the same save, and never resets the key to its
//! default either (the default once wrote every app's font back: QA 2026-12-05).
//!
//! How: the file is parsed with each value's place in the text kept, migrated (`migrate`), and
//! typed. serde stops at the first wrong value; its place names the key it is in, which is
//! given its value from the last good read (or taken out, when the last good read had none:
//! the default was in effect), and the file is typed again, until it types. The unit is a key
//! of a table; an array is one unit whole (`[[snippets]]`, `bar.left`): its entries have no
//! names to keep apart from the last read's. What cannot be pinned to a key (a file that is
//! not TOML, a mistake with no place) is the whole file's, as before: nothing of it applies.

use super::{Config, migrate};
use toml_edit::{Item, Table, TableLike};

/// A file typed.
pub(super) struct Parsed {
    pub config: Config,
    /// Each wrong value, with its line and why; each of those keys kept its last good value.
    pub mistakes: Vec<String>,
    /// Keys kestrel does not know, as dotted paths (accepted, and said).
    pub unknown: Vec<String>,
    /// The document as typed (wrong keys as they were kept): the next read's last good values.
    pub good: toml::Table,
}

/// `s` (the file `name`) typed, each wrong key at its value in `last` (the last good read's
/// document), or what makes the whole file unreadable.
pub(super) fn parse(name: &str, s: &str, last: Option<&toml::Table>) -> Result<Parsed, String> {
    let mut root = toml_edit::Document::parse(s)
        .map_err(|e| said(name, s, e.message(), e.span()))?
        .into_table();
    // In today's terms first, its values keeping their place in `s`.
    migrate::say(&migrate::run(&mut root));
    let mut mistakes = Vec::new();
    let mut kept: Vec<Vec<String>> = Vec::new();
    loop {
        let mut unknown = Vec::new();
        let typed: Result<Config, toml_edit::de::Error> =
            serde_ignored::deserialize(deserializer(root.clone()), |path| {
                unknown.push(path.to_string());
            });
        let e = match typed {
            Ok(config) => {
                let good = serde::Deserialize::deserialize(deserializer(root))
                    .map_err(|e: toml_edit::de::Error| said(name, s, e.message(), e.span()))?;
                return Ok(Parsed {
                    config,
                    mistakes,
                    unknown,
                    good,
                });
            }
            Err(e) => e,
        };
        // The key it is in. A key already given its last good value that is still wrong (its
        // neighbours changed what it means): the whole file's, not a default in its place.
        let Some(key) = e.span().and_then(|at| key_at(&root, at.start)) else {
            return Err(said(name, s, &plain(e.message()), e.span()));
        };
        let mistake = said(
            name,
            s,
            &format!("{}: {}", key_name(&key), plain(e.message())),
            e.span(),
        );
        if kept.contains(&key) {
            return Err(mistake);
        }
        let last_good = match last.and_then(|l| value_at(l, &key)) {
            Some(v) => match serde::Serialize::serialize(v, toml_edit::ser::ValueSerializer::new())
            {
                Ok(v) => Some(Item::Value(v)),
                Err(_) => return Err(mistake),
            },
            None => None,
        };
        put(&mut root, &key, last_good);
        kept.push(key);
        mistakes.push(mistake);
    }
}

fn deserializer(root: Table) -> toml_edit::de::Deserializer {
    toml_edit::de::Deserializer::from(toml_edit::DocumentMut::from(root))
}

/// A mistake in `name`'s text `s` at `span`, with its line: "config.toml, line 12: …".
pub(super) fn said(
    name: &str,
    s: &str,
    what: &str,
    span: Option<std::ops::Range<usize>>,
) -> String {
    // Line breaks before the error, plus one: `lines().count()` of the text before it came one
    // short when the error began at a line's first character.
    let line = span.map(|r| {
        s.as_bytes()[..r.start.min(s.len())]
            .iter()
            .filter(|b| **b == b'\n')
            .count()
            + 1
    });
    let what = what.trim();
    match line {
        Some(l) => format!("{name}, line {l}: {what}"),
        None => format!("{name}: {what}"),
    }
}

/// A key's path as the file writes it: "[bar] style", "accent", "[plugins.disk] path".
pub(super) fn key_name(path: &[String]) -> String {
    match path.split_last() {
        Some((key, [])) => key.clone(),
        Some((key, tables)) => format!("[{}] {key}", tables.join(".")),
        None => String::new(),
    }
}

/// serde's words for a wrong value in plain ones (critique A21: "unknown variant `pils`,
/// expected one of `full`, `pills`, `bubbles`" is said "“pils” is not one of full, pills or
/// bubbles"). Words of kestrel's own checks (an accent, a time) are plain already and pass.
pub(super) fn plain(what: &str) -> String {
    let what = what.trim();
    // The names between backticks, in order.
    let ticked = |s: &str| -> Vec<String> {
        s.split('`')
            .enumerate()
            .filter(|(i, _)| i % 2 == 1)
            .map(|(_, t)| t.to_string())
            .collect()
    };
    let or = |items: &[String]| match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} or {last}", rest.join(", ")),
    };
    if let Some(rest) = what.strip_prefix("unknown variant ") {
        let names = ticked(rest);
        if let Some((given, choices)) = names.split_first() {
            return format!("“{given}” is not one of {}", or(choices));
        }
    }
    if let Some(rest) = what.strip_prefix("unknown field ") {
        let names = ticked(rest);
        if let Some((given, keys)) = names.split_first() {
            return format!("“{given}” is not a key here (it takes {})", or(keys));
        }
    }
    if let Some(rest) = what.strip_prefix("missing field ")
        && let Some(f) = ticked(rest).first()
    {
        return format!("“{f}” is missing");
    }
    if let Some(rest) = what.strip_prefix("invalid type: ")
        && let Some((found, expected)) = rest.split_once(", expected ")
    {
        let found = if let Some(t) = found.strip_prefix("string ") {
            format!("the text “{}”", t.trim_matches('"'))
        } else if let Some(n) = found
            .strip_prefix("integer ")
            .or_else(|| found.strip_prefix("floating point "))
        {
            format!("the number {}", n.trim_matches('`'))
        } else if let Some(b) = found.strip_prefix("boolean ") {
            b.trim_matches('`').to_string()
        } else if found.starts_with("sequence") {
            "a list".into()
        } else if found.starts_with("map") {
            "a table".into()
        } else {
            found.to_string()
        };
        let takes = match expected.trim() {
            "a boolean" => "true or false".to_string(),
            "a string" | "a borrowed string" => "text in quotes".to_string(),
            "a sequence" => "a list [ … ]".to_string(),
            "a map" => "a table".to_string(),
            e if e.starts_with('u') || e.starts_with('i') || e.contains("integer") => {
                "a whole number".to_string()
            }
            e if e.starts_with('f') || e.contains("float") => "a number".to_string(),
            e => e.to_string(),
        };
        return format!("it takes {takes}, not {found}");
    }
    what.to_string()
}

/// The key (a path of table keys) whose value holds the place `at` in the text: a table's key
/// is gone into, an array's is the whole array.
fn key_at(t: &dyn TableLike, at: usize) -> Option<Vec<String>> {
    let has = |span: Option<std::ops::Range<usize>>| {
        span.is_some_and(|r| r.start <= at && at < r.end.max(r.start + 1))
    };
    for (k, item) in t.iter() {
        let inner = match item {
            Item::Table(sub) => key_at(sub, at),
            Item::Value(toml_edit::Value::InlineTable(sub)) => key_at(sub, at),
            _ => None,
        };
        if let Some(mut path) = inner {
            path.insert(0, k.to_string());
            return Some(path);
        }
        let here = has(t.key(k).and_then(toml_edit::Key::span))
            || match item {
                Item::Value(v) => has(v.span()),
                Item::Table(sub) => has(sub.span()),
                Item::ArrayOfTables(a) => {
                    has(a.span()) || a.iter().any(|e| has(e.span()) || key_at(e, at).is_some())
                }
                Item::None => false,
            };
        if here {
            return Some(vec![k.to_string()]);
        }
    }
    None
}

/// The value at `key` in a typed document.
fn value_at<'a>(doc: &'a toml::Table, key: &[String]) -> Option<&'a toml::Value> {
    let (last, parents) = key.split_last()?;
    let mut t = doc;
    for k in parents {
        t = t.get(k)?.as_table()?;
    }
    t.get(last)
}

/// `key` set to `v` in `root`, or taken out (None).
fn put(root: &mut Table, key: &[String], v: Option<Item>) {
    let Some((last, parents)) = key.split_last() else {
        return;
    };
    let mut t: &mut dyn TableLike = root;
    for k in parents {
        match t.get_mut(k).and_then(Item::as_table_like_mut) {
            Some(next) => t = next,
            None => return,
        }
    }
    match v {
        Some(v) => {
            t.insert(last, v);
        }
        None => {
            t.remove(last);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn last(text: &str) -> toml::Table {
        parse("config.toml", text, None).unwrap().good
    }

    #[test]
    fn a_wrong_key_keeps_its_last_value_and_the_rest_applies() {
        let before = last("workspaces = 4\n[bar]\nstyle = \"bubbles\"\n");
        let p = parse(
            "config.toml",
            "workspaces = 7\n[bar]\nstyle = \"pils\"\nvisualiser = false\n",
            Some(&before),
        )
        .unwrap();
        assert_eq!(p.config.workspaces, 7);
        assert!(!p.config.bar.visualiser);
        assert_eq!(p.config.bar.style, crate::config::BarStyle::Bubbles);
        assert_eq!(p.mistakes.len(), 1);
        assert!(
            p.mistakes[0].starts_with("config.toml, line 3:") && p.mistakes[0].contains("pils"),
            "{}",
            p.mistakes[0]
        );
        // The kept value is the next read's last good one too.
        assert_eq!(p.good["bar"]["style"].as_str(), Some("bubbles"));
    }

    #[test]
    fn with_no_last_value_the_default_was_in_effect() {
        let p = parse("config.toml", "accent = \"teal\"\nworkspaces = 3\n", None).unwrap();
        assert_eq!(p.config.accent, None);
        assert_eq!(p.config.workspaces, 3);
        assert_eq!(p.mistakes.len(), 1);
    }

    #[test]
    fn every_mistake_is_said_each_with_its_line() {
        // The API's check is the shell's (`api::check_action`); here one that knows the panel
        // names this test misspells.
        crate::config::set_action_check(|c| {
            if c.contains("calender") {
                Err("unknown panel \"calender\"".into())
            } else {
                Ok(())
            }
        });
        let p = parse(
            "config.toml",
            concat!(
                "workspaces = \"five\"\n",
                "[bar]\nstyle = \"pils\"\n",
                "[[snippets]]\nname = \"d\"\ntext = \"{date offset=\\\"2x\\\"}\"\n",
                "[[window_rules]]\nfloat = true\n",
                "[plugins.disk]\nenabled = \"no\"\npath = \"/\"\n",
                "[modules.clock]\nright = \"kestrel:toggle calender\"\nmiddle = \"kitty\"\n",
            ),
            None,
        )
        .unwrap();
        let lines: Vec<&str> = p
            .mistakes
            .iter()
            .map(|m| m.split(':').next().unwrap())
            .collect();
        assert_eq!(
            lines,
            [
                "config.toml, line 1",
                "config.toml, line 3",
                "config.toml, line 6",
                "config.toml, line 7",
                "config.toml, line 10",
                "config.toml, line 13",
            ],
            "{:#?}",
            p.mistakes
        );
        // Their neighbours applied.
        assert_eq!(p.config.modules["clock"].middle.as_deref(), Some("kitty"));
        assert_eq!(
            p.config.plugins["disk"].settings["path"].as_str(),
            Some("/")
        );
    }

    #[test]
    fn a_file_that_is_not_toml_is_the_whole_files_mistake() {
        let e = parse("config.toml", "workspaces = 3\n[bar\n", None)
            .err()
            .unwrap();
        assert!(e.starts_with("config.toml, line 2:"), "{e}");
    }

    #[test]
    fn an_array_keeps_its_last_value_whole() {
        let before = last("[[snippets]]\nname = \"a\"\ntext = \"one\"\n");
        let p = parse(
            "config.toml",
            "[[snippets]]\nname = \"a\"\ntext = \"two\"\n[[snippets]]\nname = \"b\"\ntext = \"{date offset=\\\"x\\\"}\"\n",
            Some(&before),
        )
        .unwrap();
        assert_eq!(p.config.snippets.len(), 1);
        assert_eq!(p.config.snippets[0].text.raw(), "one");
    }
}
