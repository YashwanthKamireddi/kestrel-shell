//! Settings generated from config.toml's schema (DESIGN-v2 §5, decision B6): a key's row comes
//! from `config::schema()` (its doc comment's title is the row's name; its default), its value
//! from the config in effect, and its type picks the kit's control. The rest of the doc comment
//! is the schema's description for config.toml's editors, never a line under the row: a row
//! says its name and its value, nothing that reads as an instruction (DESIGN-SYSTEM §8, no hint
//! text; the audit of 2026-12-15 found the notes repeating their labels, cut short):
//!
//! | Schema | Control |
//! |---|---|
//! | boolean | a switch |
//! | an enum (`enum`, `oneOf` of consts) | segments, each named by its title (else its value) |
//! | integer or number with `examples` | segments of the examples (`x-unit`, `x-zero` name them) |
//! | integer without | a stepper between `minimum` and `maximum` |
//! | string (or none) | a field: Enter keeps it, empty takes the key out |
//! | a list of an enum | chips, each on or off, in the enum's order |
//!
//! So Settings and config.toml can never disagree: a key added to `Config` with a title shows
//! here by being named in a page's list, a type changed changes its control, and what is shown
//! is what the shell runs with (the typed config, after migrations and a mistake's last good
//! value). Lists of tables (shortcuts, rules, quicklinks, snippets) and readings of the system
//! stay hand-built views.

#![deny(clippy::disallowed_methods)]

use super::kit::{field, group, row_of, segments, stepper_by, switch};
use super::{Message, State};
use crate::panels::cx::Cx;
use crate::theme::Scheme;
use crate::ui::core::View;
use serde_json::Value;
use std::sync::LazyLock;

static SCHEMA: LazyLock<Value> = LazyLock::new(crate::config::schema);

/// The longest one-line doc read as a choice's name (longer is a sentence about it).
const NAME_MAX: usize = 24;

/// A value set from a generated row.
#[derive(Clone, Debug)]
pub enum Set {
    Bool(bool),
    Int(i64),
    Float(f64),
    /// Text; empty takes the key out (its default).
    Text(String),
    List(Vec<String>),
    /// Back to the default: the key goes from config.toml.
    Default,
}

impl Set {
    /// As config.toml's item.
    pub fn item(self) -> toml_edit::Item {
        match self {
            Set::Bool(b) => toml_edit::value(b),
            Set::Int(i) => toml_edit::value(i),
            Set::Float(f) => toml_edit::value(f),
            Set::Text(t) if t.trim().is_empty() => toml_edit::Item::None,
            Set::Text(t) => toml_edit::value(t.trim()),
            Set::List(l) => crate::config::list(&l),
            Set::Default => toml_edit::Item::None,
        }
    }
}

/// The schema node at `table` › `key`, its `$ref`s and `allOf` followed (its own title,
/// description, default and examples kept over the referenced type's).
fn node(table: &[&str], key: &str) -> Option<serde_json::Map<String, Value>> {
    let mut at = &*SCHEMA;
    for t in table {
        at = resolved(at.get("properties")?.get(*t)?);
    }
    let own = at.get("properties")?.get(key)?;
    let mut merged = resolved(own).as_object()?.clone();
    if let Some(o) = own.as_object() {
        for (k, v) in o {
            if k != "allOf" && k != "$ref" {
                merged.insert(k.clone(), v.clone());
            }
        }
    }
    Some(merged)
}

/// `v` with its `$ref` (or `allOf: [{$ref}]`) followed to its definition.
fn resolved(v: &Value) -> &Value {
    let r = v
        .get("$ref")
        .or_else(|| {
            v.get("allOf")
                .and_then(|a| a.get(0))
                .and_then(|a| a.get("$ref"))
        })
        .and_then(Value::as_str);
    match r.and_then(|r| r.strip_prefix("#/definitions/")) {
        Some(name) => SCHEMA
            .get("definitions")
            .and_then(|d| d.get(name))
            .map_or(v, resolved),
        None => v,
    }
}

/// An enum's choices: (value, name) from `enum`, or `oneOf` consts with their titles.
fn choices(n: &serde_json::Map<String, Value>) -> Option<Vec<(String, String)>> {
    if let Some(e) = n.get("enum").and_then(Value::as_array) {
        return Some(
            e.iter()
                .filter_map(Value::as_str)
                .map(|v| (v.to_string(), human(v)))
                .collect(),
        );
    }
    let one = n.get("oneOf")?.as_array()?;
    Some(
        one.iter()
            .filter_map(|c| {
                let v = c.get("const")?.as_str()?;
                // Its title; a one-line doc (no title of its own) when it is a name, not a
                // sentence; else the value as words.
                let name = c
                    .get("title")
                    .and_then(Value::as_str)
                    .or_else(|| {
                        c.get("description")
                            .and_then(Value::as_str)
                            .filter(|d| d.len() <= NAME_MAX && !d.contains(['.', '\n']))
                    })
                    .map_or_else(|| human(v), str::to_string);
                Some((v.to_string(), name))
            })
            .collect(),
    )
}

/// A value or key as words: "power-saver" "Power saver", "week_starts_sunday" "Week starts
/// sunday" (a key without a title; the titled ones read properly).
fn human(v: &str) -> String {
    let s = v.replace(['-', '_'], " ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// A number with its unit as Settings shows it, in the shell's one form for it (`ui::fmt`): a
/// length as `fmt::span` writes it ("5 s", "1 min 30 s", "1 h"), anything else as
/// `fmt::amount` does ("70%", "150 ms", a true minus). It had its own ("90 s", a hyphen minus:
/// CONSISTENCY-2026-12-16 C5).
fn with_unit(n: f64, unit: &str, zero: Option<&str>) -> String {
    use crate::ui::fmt;
    use std::time::Duration;
    if n == 0.0
        && let Some(z) = zero
    {
        return z.to_string();
    }
    let secs = match unit {
        "s" => Some(n),
        "min" => Some(n * 60.0),
        _ => None,
    };
    if let Some(secs) = secs.filter(|s| *s >= 1.0 && s.fract() == 0.0) {
        return fmt::span(Duration::from_secs_f64(secs))
            .as_str()
            .to_string();
    }
    // As many places as the value has (to three): 1.5 stays 1.5, 2 stays 2.
    let decimals = format!("{n}")
        .split_once('.')
        .map_or(0, |(_, f)| f.len().min(3));
    fmt::amount(n as f32, decimals, unit).as_str().to_string()
}

/// The value at `table` › `key` in the config in effect.
fn value_of(live: &Value, table: &[&str], key: &str) -> Value {
    let mut at = live;
    for t in table {
        match at.get(*t) {
            Some(v) => at = v,
            None => return Value::Null,
        }
    }
    at.get(key).cloned().unwrap_or(Value::Null)
}

/// One key's row (and its chooser's list while open); none for a key the schema does not have,
/// a type with no control here, or a search for something else. `live` is the typed config as
/// JSON (`live`).
pub(super) fn row(
    st: &State,
    s: Scheme,
    live: &Value,
    table: &'static [&'static str],
    key: &'static str,
) -> Vec<Option<View>> {
    row_with(st, s, live, table, key, None)
}

/// `row`, with `extra` after its control (a button acting on the same setting: the alert
/// volume's Play).
pub(super) fn row_with(
    st: &State,
    s: Scheme,
    live: &Value,
    table: &'static [&'static str],
    key: &'static str,
    extra: Option<View>,
) -> Vec<Option<View>> {
    let Some((title, control, under)) = parts(st, s, live, table, key) else {
        return Vec::new();
    };
    // A value the user changed shows its way back: a reset beside its control, only on a row whose
    // value is not its default (KDE's "highlight changed settings", VS Code's modified marker;
    // WORLD-UX #17). The schema knows each default.
    let changed = node(table, key)
        .and_then(|n| n.get("default").cloned())
        .is_some_and(|d| d != value_of(live, table, key));
    let control = if changed {
        crate::ui::row(crate::theme::Space::Related)
            .center_cross()
            .child(super::kit::glyph_button(
                s,
                crate::ui::Icon::RotateCcw,
                Some(Message::Set(table, key, Set::Default)),
            ))
            .child(control)
    } else {
        control
    };
    let control = match extra {
        Some(e) => crate::ui::row(crate::theme::Space::Related)
            .center_cross()
            .child(control)
            .child(e),
        None => control,
    };
    let first = row_of(s, &title, None, control);
    let shown = first.is_some();
    let mut out = vec![first];
    if shown {
        out.extend(under.into_iter().map(Some));
    }
    out
}

/// A key's name, its control and its chooser's list while open (rows for under its row).
fn parts(
    st: &State,
    s: Scheme,
    live: &Value,
    table: &'static [&'static str],
    key: &'static str,
) -> Option<(String, View, Vec<View>)> {
    let n = node(table, key)?;
    let title = n
        .get("title")
        .and_then(Value::as_str)
        .map_or_else(|| human(key), str::to_string);
    let now = value_of(live, table, key);
    let set = move |v: Set| Message::Set(table, key, v);
    let types: Vec<&str> = match n.get("type") {
        Some(Value::String(t)) => vec![t.as_str()],
        Some(Value::Array(a)) => a.iter().filter_map(Value::as_str).collect(),
        _ => Vec::new(),
    };
    let unit = n.get("x-unit").and_then(Value::as_str).unwrap_or("");
    // A chooser's list, under the row while it is open.
    let mut under: Vec<View> = Vec::new();
    let zero = n.get("x-zero").and_then(Value::as_str);
    let control = if let Some(cs) = choices(&n) {
        let on = now.as_str().unwrap_or_default().to_string();
        // The one rule for a set of choices (`choose`): an enum with many choices had a row
        // of segments as long as they were.
        let opts: Vec<(String, bool, Message)> = cs
            .iter()
            .map(|(v, name)| (name.clone(), *v == on, set(Set::Text(v.clone()))))
            .collect();
        let (c, list) = choose(st, s, key, table, opts);
        under = list;
        c
    } else if types.contains(&"boolean") {
        let on = now.as_bool().unwrap_or(false);
        switch(s, on, key, set(Set::Bool(!on)))
    } else if types.contains(&"integer") || types.contains(&"number") {
        let int = types.contains(&"integer");
        let v = now.as_f64().unwrap_or(0.0);
        // Unset (`null`): its own choice when the schema names it (`x-null`: "As plugged
        // in"), chosen while the key is not written.
        let unset = n
            .get("x-null")
            .and_then(Value::as_str)
            .filter(|_| types.contains(&"null"));
        match n.get("examples").and_then(Value::as_array) {
            Some(ex) => {
                let mut values: Vec<f64> = ex.iter().filter_map(Value::as_f64).collect();
                // What is set now is offered too, though no example (set by hand).
                if !now.is_null() && !values.iter().any(|x| (x - v).abs() < f64::EPSILON) {
                    values.push(v);
                    values.sort_by(f64::total_cmp);
                }
                let mut opts: Vec<(String, bool, Message)> = Vec::new();
                // Unset that reads as one of the values (`[look] radius`: unset is "1") is
                // that value, one choice: two of the same name showed as a blank segment.
                let unset_is_a_value =
                    |u: &str| values.iter().any(|x| with_unit(*x, unit, zero) == u);
                if let Some(u) = unset.filter(|u| !unset_is_a_value(u)) {
                    opts.push((u.to_string(), now.is_null(), set(Set::Text(String::new()))));
                }
                opts.extend(values.iter().map(|x| {
                    let name = with_unit(*x, unit, zero);
                    if unset == Some(name.as_str()) {
                        let on = now.is_null() || (x - v).abs() < f64::EPSILON;
                        return (name, on, set(Set::Text(String::new())));
                    }
                    (
                        name,
                        !now.is_null() && (x - v).abs() < f64::EPSILON,
                        set(if int {
                            Set::Int(*x as i64)
                        } else {
                            Set::Float(*x)
                        }),
                    )
                }));
                let (c, list) = choose(st, s, key, table, opts);
                under = list;
                c
            }
            None => {
                let lo = n.get("minimum").and_then(Value::as_i64).unwrap_or(0);
                let hi = n.get("maximum").and_then(Value::as_i64).unwrap_or(i64::MAX);
                let step = n.get("multipleOf").and_then(Value::as_i64).unwrap_or(1);
                stepper_by(
                    s,
                    v as i64,
                    (lo, hi, step),
                    with_unit(v, unit, zero),
                    move |x| Message::Set(table, key, Set::Int(x)),
                )
            }
        }
    } else if types.contains(&"string") {
        let path = format!("{}.{key}", table.join("."));
        let shown = st
            .typed
            .get(&path)
            .cloned()
            .unwrap_or_else(|| now.as_str().unwrap_or_default().to_string());
        let hint = n
            .get("default")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let p2 = path.clone();
        field(
            s,
            &hint,
            &shown,
            move |t| Message::Typed(p2.clone(), t),
            Some(Message::Batch(vec![
                Message::Set(table, key, Set::Text(shown.clone())),
                Message::TypedDone(path),
            ])),
            false,
        )
    } else if types.contains(&"array") {
        let cs = n
            .get("items")
            .map(resolved)
            .and_then(Value::as_object)
            .and_then(choices)?;
        let on: Vec<String> = now
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_string)
                    .collect()
            })
            .unwrap_or_default();
        super::kit::chips(
            s,
            cs.iter()
                .map(|(v, name)| {
                    let has = on.contains(v);
                    // Kept in the order it was (a new one at its end): the order is the list's.
                    let next: Vec<String> = if has {
                        on.iter().filter(|x| *x != v).cloned().collect()
                    } else {
                        on.iter().cloned().chain([v.clone()]).collect()
                    };
                    (name.clone(), has, set(Set::List(next)))
                })
                .collect(),
        )
    } else {
        return None;
    };
    Some((title, control, under))
}

/// More choices than this are a chooser (what is chosen, a list under the row) rather than
/// segments: four at most, so a row's choices are read at a glance (macOS's and GNOME's
/// settings keep segments to a few; five and six read as a ruler: AUDIT-SURFACES §1).
const SEGMENTS_MAX: usize = 4;

/// A number's choices: segments, or a chooser when there are many, with its list (rows for
/// under the key's row, while its list is open: `State::open_key`).
fn choose(
    st: &State,
    s: Scheme,
    key: &'static str,
    table: &'static [&'static str],
    opts: Vec<(String, bool, Message)>,
) -> (View, Vec<View>) {
    if opts.len() <= SEGMENTS_MAX {
        let opts: Vec<(&str, bool, Message)> = opts
            .into_iter()
            .map(|(name, on, m)| (super::view::kept(name), on, m))
            .collect();
        return (segments(s, &opts), Vec::new());
    }
    let path = format!("{}.{key}", table.join("."));
    let open = st.open_key() == Some(path.as_str());
    let now = opts
        .iter()
        .find(|o| o.1)
        .map(|o| o.0.clone())
        .unwrap_or_default();
    let control = super::kit::dropdown_text(
        s,
        now,
        open,
        Message::OpenKey((!open).then(|| path.clone())),
    );
    let list = if open {
        opts.into_iter()
            .map(|(name, on, m)| {
                super::kit::choice_text(
                    s,
                    name.clone(),
                    on,
                    Message::Batch(vec![m, Message::OpenKey(None)]),
                )
                .key(format!("{path}-{name}"))
            })
            .collect()
    } else {
        Vec::new()
    };
    (control, list)
}

/// The typed config as JSON, to read each key's value from (`row`).
pub(super) fn live(cx: &Cx<'_>) -> Value {
    serde_json::to_value(cx.config).unwrap_or(Value::Null)
}

/// Keys of one table as rows (`row`), for a table of their own or among hand-built rows.
pub(super) fn rows(st: &State, cx: &Cx<'_>, (table, keys): super::Keys) -> Vec<Option<View>> {
    let live = live(cx);
    keys.iter()
        .flat_map(|k| row(st, cx.scheme, &live, table, k))
        .collect()
}

/// Keys of one table as a table of their own under `title`.
pub(super) fn section(
    st: &State,
    cx: &Cx<'_>,
    title: Option<&str>,
    keys: super::Keys,
) -> Option<View> {
    group(cx.scheme, title, rows(st, cx, keys))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every key a page names is in the schema and gets a control (a renamed or retyped key
    /// fails here, not as a missing row).
    #[test]
    fn every_generated_key_has_a_control() {
        for (table, keys) in super::super::GENERATED {
            for key in keys.iter() {
                let n = node(table, key)
                    .unwrap_or_else(|| panic!("{table:?} {key}: not in the schema"));
                let typed = n.get("type").is_some() || choices(&n).is_some();
                assert!(typed, "{table:?} {key}: no type");
                assert!(
                    n.get("title").and_then(Value::as_str).is_some(),
                    "{table:?} {key}: no title (the doc comment's first paragraph)"
                );
            }
        }
    }

    #[test]
    fn units_read_as_people_say_them() {
        assert_eq!(with_unit(5.0, "s", None), "5\u{202f}s");
        assert_eq!(with_unit(1800.0, "s", None), "30\u{202f}min");
        assert_eq!(with_unit(5400.0, "s", None), "1\u{202f}h 30\u{202f}min");
        assert_eq!(with_unit(3600.0, "s", None), "1\u{202f}h");
        assert_eq!(with_unit(1440.0, "min", None), "1\u{202f}d");
        assert_eq!(with_unit(20.0, "%", None), "20%");
        assert_eq!(with_unit(0.0, "min", Some("Never")), "Never");
        assert_eq!(human("power-saver"), "Power saver");
    }
}
