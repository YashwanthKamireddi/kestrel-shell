//! Per-app window rules and per-device pointer speeds, kept in config.toml and written into
//! the settings file.

use super::*;

/// A rule for one app's windows, made in Settings > Windows. Sizes are shares of the screen
/// (as in the default rules.lua), so a rule fits any monitor.
#[derive(
    Clone, Debug, Default, PartialEq, serde::Deserialize, serde::Serialize, schemars::JsonSchema,
)]
#[schemars(deny_unknown_fields)]
pub struct WindowRule {
    /// The window class it matches, exactly.
    pub class: String,
    /// Open floating (true), tiled (false), or as Hyprland decides (unset).
    #[serde(default)]
    pub float: Option<bool>,
    /// A floating window's size: "small", "medium" or "large".
    #[serde(default, deserialize_with = "rule_size")]
    #[schemars(extend("enum" = ["small", "medium", "large"]))]
    pub size: Option<String>,
    /// A floating window opens in the middle of the screen.
    #[serde(default)]
    pub center: bool,
    /// The workspace it opens on.
    #[serde(default)]
    pub workspace: Option<u32>,
    /// Its opacity, percent (100: opaque).
    #[serde(default)]
    pub opacity: Option<u32>,
    /// A floating window stays on top on every workspace.
    #[serde(default)]
    pub pin: bool,
}

/// A rule's `size`: one of `RULE_SIZES`' names (anything else drew no size, unsaid).
fn rule_size<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let s = <String as serde::Deserialize>::deserialize(d)?;
    if RULE_SIZES.iter().any(|(k, ..)| *k == s) {
        Ok(Some(s))
    } else {
        let names: Vec<String> = RULE_SIZES.iter().map(|(k, ..)| format!("{k:?}")).collect();
        Err(serde::de::Error::custom(format!(
            "size {s:?} is not one of {}",
            names.join(", ")
        )))
    }
}

/// Size presets as shares of the monitor (the medium and large of the default rules.lua).
pub const RULE_SIZES: [(&str, &str, f32, f32); 3] = [
    ("small", "Small", 0.35, 0.40),
    ("medium", "Medium", 0.45, 0.45),
    ("large", "Large", 0.60, 0.65),
];

impl WindowRule {
    /// Its name in Hyprland: one rule per app, replaced (or switched off) by name.
    pub(super) fn name(class: &str) -> String {
        let safe: String = class
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
            .collect();
        format!("kestrel-app-{safe}")
    }

    /// The class as a whole-match pattern (dots and other regex characters taken literally).
    pub(super) fn pattern(class: &str) -> String {
        let mut p = String::from("^(");
        for c in class.chars() {
            if "\\.+*?()|[]{}^$".contains(c) {
                p.push('\\');
            }
            p.push(c);
        }
        p.push_str(")$");
        p
    }

    /// Its `hl.window_rule` line.
    pub fn lua(&self) -> String {
        let mut fields = vec![
            format!("name = {}", lua_str(&Self::name(&self.class))),
            format!(
                "match = {{ class = {} }}",
                lua_str(&Self::pattern(&self.class))
            ),
        ];
        match self.float {
            Some(true) => fields.push("float = true".into()),
            Some(false) => fields.push("tile = true".into()),
            None => {}
        }
        if self.float == Some(true) {
            if let Some((_, _, w, h)) = RULE_SIZES
                .iter()
                .find(|(k, ..)| Some(*k) == self.size.as_deref())
            {
                fields.push(format!(
                    "size = {{ \"(monitor_w*{w:.2})\", \"(monitor_h*{h:.2})\" }}"
                ));
            }
            if self.center {
                fields.push("center = true".into());
            }
            if self.pin {
                fields.push("pin = true".into());
            }
        }
        if let Some(n) = self.workspace {
            fields.push(format!("workspace = \"{n}\""));
        }
        if let Some(o) = self.opacity.filter(|o| *o < 100) {
            fields.push(format!("opacity = {:.2}", o as f32 / 100.0));
        }
        format!("hl.window_rule({{ {} }})", fields.join(", "))
    }

    /// The line that switches an app's rule off (live; the file then no longer has it).
    pub(super) fn lua_off(class: &str) -> String {
        format!(
            "hl.window_rule({{ name = {}, match = {{ class = {} }}, enabled = false }})",
            lua_str(&Self::name(class)),
            lua_str(&Self::pattern(class))
        )
    }

    /// What it does, in a few words ("Floats · Medium · Centred · Workspace 3").
    pub fn summary(&self) -> String {
        let mut v: Vec<String> = Vec::new();
        match self.float {
            Some(true) => {
                v.push("Floats".into());
                if let Some((_, n, ..)) = RULE_SIZES
                    .iter()
                    .find(|(k, ..)| Some(*k) == self.size.as_deref())
                {
                    v.push((*n).into());
                }
                if self.center {
                    v.push("Centred".into());
                }
                if self.pin {
                    v.push("On top".into());
                }
            }
            Some(false) => v.push("Tiles".into()),
            None => {}
        }
        if let Some(n) = self.workspace {
            v.push(format!("Workspace {n}"));
        }
        if let Some(o) = self.opacity.filter(|o| *o < 100) {
            v.push(format!("{o}% opacity"));
        }
        if v.is_empty() {
            "No changes".into()
        } else {
            v.join(" · ")
        }
    }

    pub(super) fn toml(&self) -> toml_edit::Table {
        let mut t = toml_edit::Table::new();
        t.insert("class", toml_edit::value(self.class.clone()));
        if let Some(f) = self.float {
            t.insert("float", toml_edit::value(f));
        }
        if let Some(sz) = &self.size {
            t.insert("size", toml_edit::value(sz.clone()));
        }
        if self.center {
            t.insert("center", toml_edit::value(true));
        }
        if let Some(n) = self.workspace {
            t.insert("workspace", toml_edit::value(i64::from(n)));
        }
        if let Some(o) = self.opacity {
            t.insert("opacity", toml_edit::value(i64::from(o)));
        }
        if self.pin {
            t.insert("pin", toml_edit::value(true));
        }
        t
    }
}

/// The window rules made in Settings, read by the disk writer after every change queued
/// before (a rule set just now is in it); empty if the read did not run to its end.
pub async fn kept_window_rules() -> Vec<WindowRule> {
    crate::disk::run(window_rules).await.unwrap_or_default()
}

/// The window rules in config.toml now: only on the disk writer (`kept_window_rules` elsewhere).
pub(super) fn window_rules() -> Vec<WindowRule> {
    crate::config::load().window_rules
}

/// Changes one app's kept rule in config.toml's `[[window_rules]]` in place (by its class),
/// then settings.lua, on the disk writer (queued when called, so two quick edits compose). The
/// other rules stay as written, a wrong one too (`config::change_entry`: the whole list was
/// written back from what was read, and one typo then lost every other rule).
fn change_window_rule(
    class: String,
    rule: Option<WindowRule>,
) -> impl Future<Output = Result<(), String>> + Send + 'static {
    crate::disk::change_queued(move || {
        let table = rule.as_ref().map(WindowRule::toml);
        crate::config::change_entry("window_rules", "class", &class, table, |c| {
            rule.as_ref().is_none_or(|r| c.window_rules.contains(r))
        })?;
        write_lua_now();
        Ok(())
    })
}

/// Sets an app's rule (replacing its old one): kept (queued when called, so rules land in the
/// order they were made), then live for windows opened from now on.
pub fn set_window_rule(
    rule: WindowRule,
) -> impl Future<Output = Result<(), String>> + Send + 'static {
    let lua = rule.lua();
    let kept = change_window_rule(rule.class.clone(), Some(rule));
    async move {
        kept.await?;
        crate::services::hyprland::eval(lua).await
    }
}

/// Removes an app's rule: gone from the file, switched off live.
pub fn remove_window_rule(
    class: String,
) -> impl Future<Output = Result<(), String>> + Send + 'static {
    let lua = WindowRule::lua_off(&class);
    let kept = change_window_rule(class, None);
    async move {
        kept.await?;
        crate::services::hyprland::eval(lua).await
    }
}

/// Pointer speed for one device (`[[devices]]` in config.toml → `hl.device` in settings.lua),
/// over the global one.
#[derive(Clone, Debug, PartialEq, serde::Deserialize, serde::Serialize, schemars::JsonSchema)]
#[schemars(deny_unknown_fields)]
pub struct DeviceSpeed {
    /// The device's name, as `hyprctl devices` lists it.
    pub name: String,
    /// Its pointer speed, -1 to 1 (0: the device's own).
    #[serde(default)]
    pub sensitivity: f32,
}

impl DeviceSpeed {
    pub(super) fn lua(&self) -> String {
        format!(
            "hl.device({{ name = {}, sensitivity = {:.2} }})",
            lua_str(&self.name),
            self.sensitivity
        )
    }
}

/// The per-device speeds set in Settings, read by the disk writer after every change queued
/// before (a speed kept just now is in it); empty if the read did not run to its end.
pub async fn kept_device_speeds() -> Vec<DeviceSpeed> {
    crate::disk::run(device_speeds).await.unwrap_or_default()
}

/// The per-device speeds in config.toml now: only on the disk writer (`kept_device_speeds`
/// elsewhere).
pub(super) fn device_speeds() -> Vec<DeviceSpeed> {
    crate::config::load().devices
}

/// A device's speed: live at once; kept too when `keep` (a slider let go), by the disk writer
/// (read-modify-write there, queued when called, so speeds land in the order they were set).
pub fn set_device_speed(
    d: DeviceSpeed,
    keep: bool,
) -> impl Future<Output = Result<(), String>> + Send + 'static {
    let lua = d.lua();
    // Kept in place (`config::change_entry`): the other devices' entries stay as written.
    let kept = keep.then(|| {
        crate::disk::change_queued(move || {
            let sensitivity = (d.sensitivity * 100.0).round() / 100.0;
            let mut t = toml_edit::Table::new();
            t.insert("name", toml_edit::value(d.name.clone()));
            t.insert("sensitivity", toml_edit::value(f64::from(sensitivity)));
            crate::config::change_entry("devices", "name", &d.name, Some(t), |c| {
                c.devices.iter().any(|x| x.name == d.name)
            })?;
            write_lua_now();
            Ok(())
        })
    });
    async move {
        if let Some(k) = kept {
            k.await?;
        }
        crate::services::hyprland::eval(lua).await
    }
}
