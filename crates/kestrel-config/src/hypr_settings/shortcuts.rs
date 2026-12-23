//! The user's own keyboard shortcuts (kept in config.toml) and changing an existing binding's keys.

use super::*;

/// A shortcut added in Settings: keys ("SUPER + T"), a name, the command it runs.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct Shortcut {
    /// The keys, as Hyprland writes them ("SUPER + T").
    pub keys: String,
    /// What it is called in Settings and Hyprland's list of binds.
    #[serde(default)]
    pub name: String,
    /// The command it runs.
    pub command: String,
}

/// `s` as a Lua string literal, every character that could end or break it escaped: a newline
/// or a control character pasted into a shortcut's name or command used to cut the literal and
/// stop the whole generated settings.lua from loading (LINUX-SHELLS-DEEP §8).
pub(super) fn lua_str(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{{{:x}}}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

impl Shortcut {
    /// Its `hl.bind` line.
    pub fn lua(&self) -> String {
        format!(
            "hl.bind({}, hl.dsp.exec_cmd({}), {{ description = {} }})",
            lua_str(&self.keys),
            lua_str(&self.command),
            lua_str(&format!("Custom: {}", self.name))
        )
    }
}

/// kestrel's suggested shortcuts (DESIGN-v2 §3 and §11 B5; the master plan's D9): offered in
/// Settings › Shortcuts, added with one press as any shortcut of the user's, never bound by
/// themselves (a default on a key of theirs would give it a second action: Hyprland runs every
/// bind on a key).
pub const SUGGESTED: &[(&str, &str, &str)] = &[(
    "SUPER + Return",
    "Act on what needs you",
    "kestrel-msg attention",
)];

/// The suggested shortcut `i` (`SUGGESTED`), as a shortcut of the user's.
pub fn suggested(i: usize) -> Option<Shortcut> {
    SUGGESTED.get(i).map(|(keys, name, command)| Shortcut {
        keys: (*keys).to_string(),
        name: (*name).to_string(),
        command: (*command).to_string(),
    })
}

/// The shortcuts added in Settings, read by the disk writer after every change queued before
/// (an add or a remove made just now is in it); None if the read did not run to its end.
pub async fn kept_shortcuts() -> Option<Vec<Shortcut>> {
    crate::disk::run(shortcuts).await
}

/// The shortcuts in config.toml now: only on the disk writer (`kept_shortcuts` elsewhere).
pub(super) fn shortcuts() -> Vec<Shortcut> {
    crate::config::load().shortcuts
}

impl Shortcut {
    /// Its entry in config.toml's `[[shortcuts]]`.
    fn toml(&self) -> toml_edit::Table {
        let mut t = toml_edit::Table::new();
        t.insert("keys", toml_edit::value(self.keys.clone()));
        t.insert("name", toml_edit::value(self.name.clone()));
        t.insert("command", toml_edit::value(self.command.clone()));
        t
    }
}

/// Changes one kept shortcut (by its keys) in config.toml's `[[shortcuts]]` in place, then
/// settings.lua, on the disk writer (queued when called, so two quick edits compose). The
/// other entries stay as written, a wrong one too (`config::change_entry`: the whole list was
/// written back from what was read, and one typo then lost every other shortcut).
fn change_shortcut(
    keys: String,
    entry: Option<Shortcut>,
) -> impl Future<Output = Result<(), String>> + Send + 'static {
    crate::disk::change_queued(move || {
        let table = entry.as_ref().map(Shortcut::toml);
        crate::config::change_entry("shortcuts", "keys", &keys, table, |c| {
            entry.as_ref().is_none_or(|e| c.shortcuts.contains(e))
        })?;
        write_lua_now();
        Ok(())
    })
}

/// Adds a shortcut: kept (queued when called, in the order made), then live.
pub fn add_shortcut(sc: Shortcut) -> impl Future<Output = Result<(), String>> + Send + 'static {
    let lua = sc.lua();
    let kept = change_shortcut(sc.keys.clone(), Some(sc));
    async move {
        kept.await?;
        crate::services::hyprland::eval(lua).await
    }
}

/// Removes a shortcut (by its keys).
pub fn remove_shortcut(keys: String) -> impl Future<Output = Result<(), String>> + Send + 'static {
    let lua = format!("hl.unbind({})", lua_str(&keys));
    let kept = change_shortcut(keys, None);
    async move {
        kept.await?;
        crate::services::hyprland::eval(lua).await
    }
}

/// Keys as one comparable form: lower case, each key once, modifiers in a set order.
pub(super) fn keys_norm(keys: &str) -> Vec<String> {
    let mut v: Vec<String> = keys
        .split('+')
        .map(|k| match k.trim().to_lowercase().as_str() {
            "/" => "slash".to_string(),
            "enter" => "return".to_string(),
            "prtsc" => "print".to_string(),
            "control" => "ctrl".to_string(),
            "win" | "mod4" => "super".to_string(),
            o => o.to_string(),
        })
        .filter(|k| !k.is_empty())
        .collect();
    v.sort();
    v
}

/// Changes a bind's keys in the user's own Hyprland config: the one `hl.bind("<keys>", …)` whose keys
/// are `old` gets `new` instead (nothing else on the line changes), then Hyprland reloads.
/// Refused when that bind is not written out as keys (made in a loop), is written more than
/// once, or `new` is already a bind there.
pub async fn rebind(old: String, new: String) -> Result<(), String> {
    let conf = std::env::var_os("HOME")
        .map(|h| std::path::Path::new(&h).join(".config/hypr/conf"))
        .ok_or("no home folder")?;
    // The config files read and written by the disk writer: two rebinds made quickly are
    // each read and written in turn (on two threads, one could write over the other).
    crate::disk::change(move || rebind_in(&conf, &old, &new)).await?;
    crate::services::hyprland::reload().await;
    Ok(())
}

/// The file change of `rebind`, in the config folder `conf`.
pub(super) fn rebind_in(conf: &std::path::Path, old: &str, new: &str) -> Result<(), String> {
    let files: Vec<std::path::PathBuf> = std::fs::read_dir(conf)
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        // settings.lua is kestrel's own (custom shortcuts are changed there by Settings).
        .filter(|p| {
            p.extension().is_some_and(|e| e == "lua")
                && p.file_name().is_some_and(|n| n != "settings.lua")
        })
        .collect();
    let (want, new_norm) = (keys_norm(old), keys_norm(new));
    let mut hits = Vec::new();
    for f in &files {
        let text = std::fs::read_to_string(f).unwrap_or_default();
        for (i, line) in text.lines().enumerate() {
            let Some(rest) = line.trim_start().strip_prefix("hl.bind(\"") else {
                continue;
            };
            let Some(end) = rest.find('"') else { continue };
            let literal = &rest[..end];
            let k = keys_norm(literal);
            if k == new_norm {
                return Err(format!("{new} is already a shortcut"));
            }
            if k == want {
                hits.push((f.clone(), i, literal.to_string()));
            }
        }
    }
    let (file, line_no, literal) =
        match hits.as_slice() {
            [one] => one.clone(),
            [] => return Err(
                "That shortcut is made by a rule in your config, not written out: change it there"
                    .into(),
            ),
            _ => return Err("That shortcut is written more than once in your config".into()),
        };
    let text = std::fs::read_to_string(&file).map_err(|e| e.to_string())?;
    let out: Vec<String> = text
        .lines()
        .enumerate()
        .map(|(i, l)| {
            if i == line_no {
                l.replacen(
                    &format!("hl.bind(\"{literal}\""),
                    &format!("hl.bind(\"{new}\""),
                    1,
                )
            } else {
                l.to_string()
            }
        })
        .collect();
    let mut body = out.join("\n");
    if text.ends_with('\n') {
        body.push('\n');
    }
    crate::services::files::write_atomic(&file, body.as_bytes()).map_err(|e| e.to_string())
}
