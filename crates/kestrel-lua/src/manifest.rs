//! A plugin's `plugin.toml`: its name, its script, the API level it needs and its typed
//! settings, which Settings › Plugins shows by itself (EXTENSIBILITY gap 13; Noctalia's typed
//! manifest settings, VS Code's `contributes.configuration`, Raycast's preferences: the plugin
//! declares, the shell draws, so every plugin's settings are kestrel's own rows).
//!
//! ```toml
//! name = "Disk"
//! description = "Free space on a drive"
//! main = "main.lua"            # default
//! api = 3                      # the API level it needs (`kestrel --api-info`); optional
//!
//! [settings.path]              # a typed setting: a table with a `type`
//! type = "path"                # switch, choice, number, string, path, colour
//! label = "Folder"             # its row's name (else the key as words)
//! description = "Whose free space the bar shows"
//! default = "/"
//!
//! [settings.every]
//! type = "number"
//! default = 30
//! min = 5
//! max = 600
//! step = 5
//!
//! [settings.unit]
//! type = "choice"
//! default = "percent"
//! options = [{ value = "percent", label = "Percent" }, { value = "free", label = "Free" }]
//! ```
//!
//! The older untyped form (`[settings] path = "/"`, a key and its default) keeps working: a
//! true/false is a switch, words a text field, a whole number a stepper; other values are
//! passed on as written and not shown. `[plugins.<id>]` in config.toml overrides each.

use std::path::{Path, PathBuf};

/// The kinds a setting can be, as plugin.toml names them.
const KINDS: &str = "switch, choice, number, string, path, colour";

/// A plugin as its plugin.toml says it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Manifest {
    pub id: String,
    pub dir: PathBuf,
    /// Its name in Settings (the folder's name when it gives none).
    pub name: String,
    pub description: String,
    /// Its script, beside plugin.toml.
    pub main: String,
    /// The API level it needs (1: any).
    pub api: u32,
    /// Its settings, in the order plugin.toml writes them.
    pub settings: Vec<Setting>,
}

/// One setting a plugin declares.
#[derive(Clone, Debug, PartialEq)]
pub struct Setting {
    pub key: String,
    /// Its row's name.
    pub label: String,
    /// The line under its name.
    pub note: Option<String>,
    pub kind: Kind,
    /// Its value when config.toml does not set it.
    pub default: toml::Value,
}

/// What a setting holds, and so its control in Settings.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// true or false: a switch.
    Switch,
    /// One of these values (value, its name): segments, or a chooser when there are many.
    Choice(Vec<(String, String)>),
    /// A number between `min` and `max`, in steps of `step`; `whole`: written as an integer.
    Number {
        min: Option<f64>,
        max: Option<f64>,
        step: f64,
        whole: bool,
    },
    /// Words: a field.
    Text,
    /// A file or folder: a field; a leading `~/` is the home folder when the plugin reads it.
    Path,
    /// A colour, `#rrggbb`: a field.
    Colour,
    /// An untyped default Settings has no control for (a list, a table, a fraction): passed
    /// on as written.
    Other,
}

impl Kind {
    /// What a value of this kind is, in words (for a mistake).
    fn wants(&self) -> &'static str {
        match self {
            Kind::Switch => "true or false",
            Kind::Choice(_) => "one of its choices",
            Kind::Number { whole: true, .. } => "a whole number",
            Kind::Number { .. } => "a number",
            Kind::Text | Kind::Path => "words in quotes",
            Kind::Colour => "a colour as \"#rrggbb\"",
            Kind::Other => "anything",
        }
    }
}

impl Setting {
    /// `v` as this setting takes it, or why it is not one (plain words, said on its row and
    /// in the notice when the plugin loads).
    pub fn check(&self, v: &toml::Value) -> Result<toml::Value, String> {
        use toml::Value as T;
        let wrong = || {
            Err(format!(
                "{} is not {}",
                shown(v),
                match &self.kind {
                    Kind::Choice(cs) => format!(
                        "one of {}",
                        cs.iter()
                            .map(|(v, _)| format!("\"{v}\""))
                            .collect::<Vec<_>>()
                            .join(", ")
                    ),
                    k => k.wants().to_string(),
                }
            ))
        };
        match (&self.kind, v) {
            (Kind::Other, v) => Ok(v.clone()),
            (Kind::Switch, T::Boolean(_)) | (Kind::Text | Kind::Path, T::String(_)) => {
                Ok(v.clone())
            }
            (Kind::Choice(cs), T::String(s)) if cs.iter().any(|(c, _)| c == s) => Ok(v.clone()),
            (Kind::Colour, T::String(s)) if colour(s) => Ok(v.clone()),
            (
                Kind::Number {
                    min, max, whole, ..
                },
                T::Integer(_) | T::Float(_),
            ) => {
                let n = number(v).unwrap_or_default();
                if *whole && n.fract() != 0.0 {
                    return wrong();
                }
                if let Some(lo) = min.filter(|lo| n < *lo) {
                    return Err(format!("{} is under the least, {}", shown(v), figure(lo)));
                }
                if let Some(hi) = max.filter(|hi| n > *hi) {
                    return Err(format!("{} is over the most, {}", shown(v), figure(hi)));
                }
                Ok(if *whole {
                    T::Integer(n as i64)
                } else {
                    T::Float(n)
                })
            }
            _ => wrong(),
        }
    }

    /// What config.toml is given for `v`: nothing when it is the default (the file holds only
    /// real choices, as `config::change` keeps it).
    pub fn item(&self, v: toml::Value) -> toml_edit::Item {
        let same = match (&v, &self.default) {
            (a, b) if number(a).is_some() && number(b).is_some() => number(a) == number(b),
            (a, b) => a == b,
        };
        if same {
            return toml_edit::Item::None;
        }
        match v {
            toml::Value::Boolean(b) => toml_edit::value(b),
            toml::Value::Integer(i) => toml_edit::value(i),
            toml::Value::Float(f) => toml_edit::value(f),
            toml::Value::String(s) => toml_edit::value(s),
            // No control writes anything else.
            _ => toml_edit::Item::None,
        }
    }

    /// The value the plugin's script reads for `v`: a path's `~/` is the home folder.
    fn for_script(&self, v: toml::Value) -> toml::Value {
        match (&self.kind, v) {
            (Kind::Path, toml::Value::String(s)) => toml::Value::String(home(&s)),
            (_, v) => v,
        }
    }
}

/// A value as it is written in TOML ("abc" with its quotes, 12, true).
fn shown(v: &toml::Value) -> String {
    match v {
        toml::Value::String(s) => format!("\u{201c}{s}\u{201d}"),
        v => v.to_string(),
    }
}

/// A number without a needless ".0".
pub fn figure(n: f64) -> String {
    if n.fract() == 0.0 && n.abs() < 1e15 {
        format!("{n:.0}")
    } else {
        format!("{n}")
    }
}

fn number(v: &toml::Value) -> Option<f64> {
    match v {
        toml::Value::Integer(i) => Some(*i as f64),
        toml::Value::Float(f) => Some(*f),
        _ => None,
    }
}

/// `#rrggbb`.
pub fn colour(s: &str) -> bool {
    s.len() == 7 && s.starts_with('#') && s[1..].chars().all(|c| c.is_ascii_hexdigit())
}

/// A leading `~/` (or `~` alone) as the home folder.
fn home(s: &str) -> String {
    let Some(h) = std::env::var_os("HOME") else {
        return s.to_string();
    };
    let h = h.to_string_lossy();
    if s == "~" {
        h.into_owned()
    } else if let Some(rest) = s.strip_prefix("~/") {
        format!("{h}/{rest}")
    } else {
        s.to_string()
    }
}

/// A key as words: "show_free" "Show free".
fn human(v: &str) -> String {
    let s = v.replace(['-', '_'], " ");
    let mut c = s.chars();
    c.next()
        .map(|f| f.to_uppercase().collect::<String>() + c.as_str())
        .unwrap_or_default()
}

/// The plugin in `dir` (its folder's name `id`), or why its plugin.toml can't be used.
pub fn read(dir: &Path, id: &str) -> Result<Manifest, String> {
    let text = std::fs::read_to_string(dir.join("plugin.toml"))
        .map_err(|e| format!("plugin.toml can't be read: {e}"))?;
    parse(&text, dir, id)
}

/// plugin.toml's `text`, or its first mistake.
pub fn parse(text: &str, dir: &Path, id: &str) -> Result<Manifest, String> {
    let first_line =
        |e: &dyn std::fmt::Display| e.to_string().lines().next().unwrap_or_default().to_string();
    let m: toml::Table = text
        .parse()
        .map_err(|e: toml::de::Error| format!("plugin.toml does not read: {}", first_line(&e)))?;
    // The settings' order as written (toml's tables are sorted by key).
    let order: Vec<String> = text
        .parse::<toml_edit::DocumentMut>()
        .ok()
        .and_then(|d| {
            d.get("settings")
                .and_then(toml_edit::Item::as_table_like)
                .map(|t| t.iter().map(|(k, _)| k.to_string()).collect())
        })
        .unwrap_or_default();
    let words = |k: &str| -> Result<Option<String>, String> {
        match m.get(k) {
            None => Ok(None),
            Some(toml::Value::String(s)) => Ok(Some(s.clone())),
            Some(v) => Err(format!("plugin.toml: {k} is {}, not words", shown(v))),
        }
    };
    let api = match m.get("api") {
        None => 1,
        Some(toml::Value::Integer(n)) if *n >= 1 => u32::try_from(*n).unwrap_or(u32::MAX),
        Some(v) => {
            return Err(format!(
                "plugin.toml: api is {}, not a level (1 or more)",
                shown(v)
            ));
        }
    };
    let mut settings = Vec::new();
    if let Some(s) = m.get("settings") {
        let Some(table) = s.as_table() else {
            return Err("plugin.toml: settings is not a table".into());
        };
        for key in &order {
            if let Some(v) = table.get(key) {
                settings.push(setting(key, v).map_err(|e| format!("plugin.toml: {e}"))?);
            }
        }
    }
    let name = words("name")?.filter(|n| !n.trim().is_empty());
    Ok(Manifest {
        id: id.to_string(),
        dir: dir.to_path_buf(),
        name: name.unwrap_or_else(|| id.to_string()),
        description: words("description")?.unwrap_or_default(),
        main: words("main")?.unwrap_or_else(|| "main.lua".into()),
        api,
        settings,
    })
}

/// One `[settings]` entry: typed (a table with a `type`) or a plain default.
fn setting(key: &str, v: &toml::Value) -> Result<Setting, String> {
    use toml::Value as T;
    let typed = v
        .as_table()
        .filter(|t| t.contains_key("type"))
        .map(|t| (t, t.get("type")));
    let Some((t, ty)) = typed else {
        // The older form: the value is the default, its type the kind.
        let kind = match v {
            T::Boolean(_) => Kind::Switch,
            T::String(_) => Kind::Text,
            T::Integer(_) => Kind::Number {
                min: None,
                max: None,
                step: 1.0,
                whole: true,
            },
            _ => Kind::Other,
        };
        return Ok(Setting {
            key: key.to_string(),
            label: human(key),
            note: None,
            kind,
            default: v.clone(),
        });
    };
    let at = |what: &str| format!("setting \u{201c}{key}\u{201d}: {what}");
    let text = |k: &str| -> Result<Option<String>, String> {
        match t.get(k) {
            None => Ok(None),
            Some(T::String(s)) => Ok(Some(s.clone())),
            Some(v) => Err(at(&format!("{k} is {}, not words", shown(v)))),
        }
    };
    let num = |k: &str| -> Result<Option<f64>, String> {
        match t.get(k) {
            None => Ok(None),
            Some(v) => number(v)
                .map(Some)
                .ok_or_else(|| at(&format!("{k} is {}, not a number", shown(v)))),
        }
    };
    let kind = match ty.and_then(T::as_str) {
        Some("switch") => Kind::Switch,
        Some("string") => Kind::Text,
        Some("path") => Kind::Path,
        Some("colour") => Kind::Colour,
        Some("choice") => {
            let Some(T::Array(options)) = t.get("options") else {
                return Err(at(
                    "a choice needs options = [{ value = \"…\", label = \"…\" }]",
                ));
            };
            let mut cs = Vec::new();
            for o in options {
                let (value, label) = match o {
                    T::String(s) => (s.clone(), human(s)),
                    T::Table(o) => {
                        let Some(value) = o.get("value").and_then(T::as_str) else {
                            return Err(at("an option has no value in words"));
                        };
                        let label = o
                            .get("label")
                            .and_then(T::as_str)
                            .map_or_else(|| human(value), str::to_string);
                        (value.to_string(), label)
                    }
                    v => return Err(at(&format!("an option is {}, not words", shown(v)))),
                };
                cs.push((value, label));
            }
            if cs.is_empty() {
                return Err(at("a choice needs at least one option"));
            }
            Kind::Choice(cs)
        }
        Some("number") => {
            let (min, max) = (num("min")?, num("max")?);
            let step = num("step")?.unwrap_or(1.0);
            if step <= 0.0 || !step.is_finite() {
                return Err(at("step must be more than 0"));
            }
            if let (Some(lo), Some(hi)) = (min, max)
                && lo > hi
            {
                return Err(at("min is over max"));
            }
            let whole_of = |x: Option<f64>| x.is_none_or(|x| x.fract() == 0.0);
            let whole = !matches!(t.get("default"), Some(T::Float(_)))
                && step.fract() == 0.0
                && whole_of(min)
                && whole_of(max);
            Kind::Number {
                min,
                max,
                step,
                whole,
            }
        }
        Some(other) => {
            return Err(at(&format!(
                "type \u{201c}{other}\u{201d} is none of {KINDS}"
            )));
        }
        None => return Err(at(&format!("type is not words (one of {KINDS})"))),
    };
    let default = match (&kind, t.get("default")) {
        (_, Some(d)) => d.clone(),
        (Kind::Switch, None) => T::Boolean(false),
        (Kind::Choice(cs), None) => T::String(cs[0].0.clone()),
        (Kind::Number { min, whole, .. }, None) => {
            let n = min.unwrap_or(0.0);
            if *whole {
                T::Integer(n as i64)
            } else {
                T::Float(n)
            }
        }
        (_, None) => T::String(String::new()),
    };
    let mut s = Setting {
        key: key.to_string(),
        label: text("label")?.unwrap_or_else(|| human(key)),
        note: text("description")?,
        kind,
        default: default.clone(),
    };
    // A text setting may default to nothing; anything else's default is one of its values.
    if !(matches!(s.kind, Kind::Colour) && default.as_str() == Some("")) {
        s.default = s
            .check(&default)
            .map_err(|why| at(&format!("its default: {why}")))?;
    }
    Ok(s)
}

/// The settings the plugin's script reads (`config`): each declared one from config.toml's
/// `[plugins.<id>]` when it holds one of its values, else its default; keys config.toml has
/// that plugin.toml does not declare, as written. Each value that is not one of its setting's
/// is said (`mistakes`), and its default used meanwhile.
pub fn resolve(
    m: &Manifest,
    user: Option<&crate::config::PluginSettings>,
) -> (toml::Table, Vec<String>) {
    let mut out = toml::Table::new();
    let mut mistakes = Vec::new();
    let given = user.map(|u| &u.settings);
    for s in &m.settings {
        let v = match given.and_then(|g| g.get(&s.key)) {
            Some(v) => s.check(v).unwrap_or_else(|why| {
                mistakes.push(format!(
                    "[plugins.{}] {}: {why}; its default is used",
                    m.id, s.key
                ));
                s.default.clone()
            }),
            None => s.default.clone(),
        };
        out.insert(s.key.clone(), s.for_script(v));
    }
    for (k, v) in given.into_iter().flatten() {
        out.entry(k.clone()).or_insert_with(|| v.clone());
    }
    (out, mistakes)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(text: &str) -> Result<Manifest, String> {
        parse(text, Path::new("/p"), "disk")
    }

    /// The older untyped form keeps working: each default its own kind, passed on as written.
    #[test]
    fn untyped_settings_keep_working() {
        let m = manifest(
            "name = \"Disk\"\n[settings]\npath = \"/\"\nlist = [1, 2]\nshow = true\nn = 3\n",
        )
        .unwrap();
        let kinds: Vec<_> = m.settings.iter().map(|s| (&*s.key, &s.kind)).collect();
        assert_eq!(kinds[0], ("path", &Kind::Text), "in the order written");
        assert_eq!(kinds[1], ("list", &Kind::Other));
        assert_eq!(kinds[2], ("show", &Kind::Switch));
        let user: crate::config::PluginSettings =
            toml::from_str("path = \"/home\"\nextra = 1").unwrap_or_else(|e| panic!("{e}"));
        let (v, mistakes) = resolve(&m, Some(&user));
        assert!(mistakes.is_empty());
        assert_eq!(v["path"].as_str(), Some("/home"));
        assert_eq!(v["list"].as_array().map(Vec::len), Some(2));
        assert_eq!(
            v["extra"].as_integer(),
            Some(1),
            "an undeclared key is passed on"
        );
    }

    #[test]
    fn typed_settings_check_their_values() {
        let m = manifest(
            r##"api = 3
[settings.every]
type = "number"
default = 30
min = 5
max = 600
step = 5
[settings.unit]
type = "choice"
options = [{ value = "pct", label = "Percent" }, "free"]
[settings.tint]
type = "colour"
default = "#ff8800"
"##,
        )
        .unwrap();
        assert_eq!(m.api, 3);
        let every = &m.settings[0];
        assert!(matches!(every.kind, Kind::Number { whole: true, .. }));
        assert!(
            every
                .check(&toml::Value::Integer(700))
                .unwrap_err()
                .contains("over the most, 600")
        );
        assert!(every.check(&toml::Value::String("x".into())).is_err());
        assert!(
            every.item(toml::Value::Integer(30)).is_none(),
            "a default is not written"
        );
        assert_eq!(
            m.settings[1].default.as_str(),
            Some("pct"),
            "a choice's first"
        );
        assert!(
            m.settings[2]
                .check(&toml::Value::String("red".into()))
                .is_err()
        );
        let user: crate::config::PluginSettings =
            toml::from_str("every = \"often\"").unwrap_or_else(|e| panic!("{e}"));
        let (v, mistakes) = resolve(&m, Some(&user));
        assert_eq!(v["every"].as_integer(), Some(30));
        assert!(mistakes[0].contains("[plugins.disk] every"), "{mistakes:?}");
    }
}
