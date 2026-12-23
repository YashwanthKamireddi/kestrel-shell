//! `~/.config/kestrel/config.toml`. Every field is optional; unknown keys are ignored so the
//! file can grow without breaking older builds.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::format::{ClockFormat, Units};

mod migrate;
pub use migrate::{bar as migrate_bar, lua_sets_centre};
mod parse;
use std::path::PathBuf;

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[serde(default)]
pub struct Config {
    /// The wallpaper: a picture, or a live one (a video, an animated GIF or a Shadertoy shader:
    /// docs/LIVE-WALLPAPER.md); `~/` is the home folder.
    pub wallpaper: Option<String>,
    /// Folder the wallpaper picker shows (default: the current wallpaper's folder).
    pub wallpaper_dir: Option<String>,
    /// # Change wallpaper
    ///
    /// The next picture in its folder, every this many minutes (round again from the first).
    #[schemars(extend("examples" = [0, 30, 60, 1440], "x-unit" = "min", "x-zero" = "Never"))]
    pub wallpaper_every: u32,
    /// The screen frame: `[frame] thickness`, `radius` (px; left out, it follows the windows:
    /// `Config::frame`).
    pub frame: FrameConfig,
    /// # Workspaces
    ///
    /// Always shown in the bar, even when empty.
    #[schemars(range(min = 1, max = 10))]
    pub workspaces: u32,
    /// # Theme apps
    ///
    /// GTK, Qt, kitty, Hyprland's borders and hyprlock take the wallpaper's colours.
    pub theme_apps: bool,
    /// # Material
    ///
    /// What the bar and the panels are made of: solid black, or frosted glass over the
    /// wallpaper.
    pub material: Material,
    /// A fixed accent colour ("#4c8df6"), or the wallpaper's Nth colour ("wallpaper:2");
    /// none: the wallpaper's. Anything else is a mistake with its line (`accent`).
    #[serde(deserialize_with = "accent")]
    #[schemars(pattern(r"^(#?[0-9A-Fa-f]{6}|wallpaper:[0-9]+)$"))]
    pub accent: Option<String>,
    /// $EDITOR and $VISUAL for the session ("nvim"), set in settings.lua.
    pub editor: Option<String>,
    /// Apps' fonts, icon theme and cursor theme (`[look]`), as chosen in Settings, and the
    /// shell's corner radius scale.
    pub look: LookConfig,
    /// City for the weather (looked up with Open-Meteo). No city, no weather.
    pub weather_city: Option<String>,
    /// Exact place for the weather (a neighbourhood the city search can't find); the city
    /// name is then only the label.
    pub weather_latitude: Option<f64>,
    /// Its longitude (with `weather_latitude`).
    pub weather_longitude: Option<f64>,
    /// Night light's warmth in kelvin (lower is warmer).
    pub night_light_temperature: u32,
    /// Night light on by itself from sunset to sunrise (the weather's sun times).
    pub night_light_schedule: bool,
    /// # Draw on the GPU
    ///
    /// The shell drawn with OpenGL ES; off, on the CPU.
    pub gpu: bool,
    /// The pointer's size everywhere (Settings > Accessibility); unset: the session's own.
    pub cursor_size: Option<u32>,
    /// Do not disturb by itself between these times ("22:00" to "07:00"); off when unset or
    /// "" (what Settings writes for off). Anything else is a mistake with its line.
    #[serde(deserialize_with = "clock_time")]
    #[schemars(pattern(r"^([0-9]{1,2}:[0-9]{2})?$"))]
    pub quiet_from: Option<String>,
    #[serde(deserialize_with = "clock_time")]
    #[schemars(pattern(r"^([0-9]{1,2}:[0-9]{2})?$"))]
    /// Do not disturb ends at this time ("07:00"); "" or unset: off.
    pub quiet_to: Option<String>,
    /// What the bar shows, where, and in which style.
    pub bar: BarConfig,
    /// How the time reads: `[clock] format = "24h" | "12h"`, `date = true`.
    pub clock: ClockConfig,
    /// Volume keys: `[sound] step = 2` (percent per press), `max = 150` (percent the keys may
    /// reach; above 100 boosts quiet sound, as the keys always allowed).
    pub sound: SoundConfig,
    /// # Temperature
    ///
    /// The weather's units.
    pub weather_units: Units,
    /// Per-module extras: `[modules.clock] middle = "kitty -e khal interactive"`.
    pub modules: std::collections::BTreeMap<String, ModuleConfig>,
    /// Per-app notification rules: `[notifications] muted = ["Discord"]` (dropped),
    /// `quiet = ["Steam"]` (kept in the list, no banner).
    pub notifications: NotificationRules,
    /// Power by source: the power mode and brightness set when the charger is plugged in or
    /// out, and the charge at which power saver turns on by itself.
    pub power: PowerConfig,
    /// What `kestrel idle` does after a while without input (docs/IDLE.md): `[idle] lock = 1800`,
    /// `screen_off`, `suspend` (seconds; 0 never), `dim` (seconds before the lock),
    /// `lock_before_sleep`; `[idle.on_battery]` the same times on battery.
    pub idle: IdleConfig,
    /// Live wallpapers (a video or a shader as `wallpaper`, docs/LIVE-WALLPAPER.md): `[live]
    /// pause = ["fullscreen", "battery", "locked", "game"]`, `fps` (0: the clip's own;
    /// shaders 30), `release_after` (seconds paused before the decoder is freed),
    /// `render_node` ("auto" or a /dev/dri/renderD* path).
    pub live: LiveConfig,
    /// The Desk's Quick tiles, in order: `[desk] tiles = ["wifi", "bluetooth", …]` (empty:
    /// every tile, in kestrel's order; `[control]` before 2026-12-15: `migrate`).
    pub desk: DeskConfig,
    /// Saved texts pasted from the launcher (`;` and a name), as Raycast's and Alfred's
    /// snippets: `[[snippets]] name = "addr"`, `text = "…"`, with placeholders filled in
    /// when it is pasted (`{date}`, `{clipboard}`, `{cursor}`, `{argument}`…:
    /// `crate::placeholders`).
    pub snippets: Vec<Snippet>,
    /// Links the launcher opens (`[[quicklinks]] key = "gh"`, `name = "GitHub"`, `url =
    /// "https://github.com/search?q={query}"`): typing the key and words opens the link with
    /// them; a link without `{query}` (or another argument) is a bookmark. None unless written.
    pub quicklinks: Vec<Quicklink>,
    /// AI agents (docs/CUSTOMIZE.md): what they may read through `kestrel q` and `kestrel mcp`
    /// (`allow_notifications`, `allow_clipboard`, both off) and the folder whose git projects
    /// the launcher offers agent sessions in (`projects_dir`, default ~/Projects).
    pub agents: AgentsConfig,
    /// Break reminders on top of screen time: `[screentime] break_after_minutes = 50` (minutes
    /// of use without a break before one gentle reminder; 0 or unset: off),
    /// `break_minutes = 5` (a pause this long counts as the break).
    pub screentime: ScreentimeConfig,
    /// The Command surface: `[command] fallbacks = ["run", "web"]`, the rows offered under
    /// every search, in that order (`[launcher]` before 2026-12-14: `migrate`).
    pub command: CommandConfig,
    /// Plugins' settings (`[plugins.<id>]`): `enabled = false` turns one off, and every other
    /// key overrides that setting's default in the plugin's own plugin.toml.
    pub plugins: std::collections::BTreeMap<String, PluginSettings>,
    /// Hyprland options chosen in Settings (keyboard, mouse, touchpad, windows), nested as
    /// `hl.config` nests them (`[hyprland.input] repeat_rate = 40`) and written out as
    /// ~/.config/hypr/conf/settings.lua. Open: it mirrors Hyprland's own option tree, which
    /// kestrel does not check.
    #[schemars(with = "serde_json::Map<String, serde_json::Value>")]
    pub hyprland: toml::Table,
    /// Keyboard shortcuts added in Settings > Shortcuts (`[[shortcuts]] keys = "SUPER + T"`,
    /// `name`, `command`), bound in settings.lua.
    pub shortcuts: Vec<crate::hypr_settings::Shortcut>,
    /// Rules for an app's windows made in Settings > Windows (`[[window_rules]] class = "…"`,
    /// `float`, `size`, `center`, `workspace`, `opacity`, `pin`), written into settings.lua.
    pub window_rules: Vec<crate::hypr_settings::WindowRule>,
    /// Pointer speed per device, over the global one (`[[devices]] name = "…"`,
    /// `sensitivity = -0.3`), written into settings.lua.
    pub devices: Vec<crate::hypr_settings::DeviceSpeed>,
}

/// `[plugins.<id>]`: whether the plugin is on, and its own settings (any keys, as its
/// plugin.toml's `[settings]` declares them).
#[derive(Clone, Debug, PartialEq)]
pub struct PluginSettings {
    /// Off: the plugin is not loaded.
    pub enabled: bool,
    /// The plugin's own settings, over its defaults.
    pub settings: toml::Table,
}

impl Default for PluginSettings {
    fn default() -> Self {
        Self {
            enabled: true,
            settings: toml::Table::new(),
        }
    }
}

impl Serialize for PluginSettings {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        use serde::ser::SerializeMap;
        let mut m = s.serialize_map(Some(self.settings.len() + 1))?;
        m.serialize_entry("enabled", &self.enabled)?;
        for (k, v) in &self.settings {
            m.serialize_entry(k, v)?;
        }
        m.end()
    }
}

/// Open: a plugin declares its own settings.
impl JsonSchema for PluginSettings {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "PluginSettings".into()
    }
    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A plugin's settings: `enabled`, and its own keys (its plugin.toml's [settings] says which), each over its default.",
            "type": "object",
            "properties": {
                "enabled": {
                    "description": "Off: the plugin is not loaded.",
                    "type": "boolean",
                    "default": true
                }
            },
            "additionalProperties": true
        })
    }
}

/// `enabled` typed (a mistake there is said with its line), every other key kept as written.
impl<'de> Deserialize<'de> for PluginSettings {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct Keys;
        impl<'de> serde::de::Visitor<'de> for Keys {
            type Value = PluginSettings;
            fn expecting(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
                f.write_str("a table of the plugin's settings")
            }
            fn visit_map<A: serde::de::MapAccess<'de>>(
                self,
                mut map: A,
            ) -> Result<PluginSettings, A::Error> {
                let mut p = PluginSettings::default();
                while let Some(k) = map.next_key::<String>()? {
                    if k == "enabled" {
                        p.enabled = map.next_value()?;
                    } else {
                        let v: toml::Value = map.next_value()?;
                        p.settings.insert(k, v);
                    }
                }
                Ok(p)
            }
        }
        d.deserialize_map(Keys)
    }
}

/// `[command]`.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct CommandConfig {
    /// # Always offered
    ///
    /// Under every search, in this order: run it, search the web, search your files.
    pub fallbacks: Vec<Fallback>,
}

impl Default for CommandConfig {
    fn default() -> Self {
        Self {
            fallbacks: vec![Fallback::Run, Fallback::Web],
        }
    }
}

/// One of the rows the Command surface always offers (`CommandConfig::fallbacks`).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Fallback {
    /// Run
    Run,
    /// Web
    Web,
    /// Files
    Files,
}

/// `[screentime]`.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct ScreentimeConfig {
    /// # Break reminders
    ///
    /// A reminder in the island after this long without a break.
    #[schemars(extend("examples" = [0, 25, 50, 90], "x-unit" = "min", "x-zero" = "Off"))]
    pub break_after_minutes: u32,
    /// # A break is
    ///
    /// A pause this long counts as the break, and the count starts again.
    #[schemars(extend("examples" = [2, 5, 10], "x-unit" = "min"))]
    pub break_minutes: u32,
}

impl Default for ScreentimeConfig {
    fn default() -> Self {
        Self {
            break_after_minutes: 0,
            break_minutes: 5,
        }
    }
}

impl ScreentimeConfig {
    /// Seconds of use before a reminder (0: off), and the seconds a pause must last to be a
    /// break (at least one minute).
    pub fn secs(self) -> (u64, u64) {
        (
            u64::from(self.break_after_minutes) * 60,
            u64::from(self.break_minutes.max(1)) * 60,
        )
    }
}

/// `[agents]`.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct AgentsConfig {
    /// # Agents may read notifications
    ///
    /// The latest notifications' app and summary, through `kestrel q` and MCP.
    pub allow_notifications: bool,
    /// # Agents may read the clipboard
    ///
    /// The latest copied text, through `kestrel q` and MCP.
    pub allow_clipboard: bool,
    /// # Projects folder
    ///
    /// Its git projects are offered for agent sessions; `~/` is the home folder.
    #[schemars(extend("default" = "~/Projects"))]
    pub projects_dir: Option<String>,
    /// # A session waits for you
    ///
    /// The island with its sound by default (the one place what needs you shows); a banner
    /// too, or silent (the bar's count and the Desk). Never also a row in Notifications.
    pub waiting: Tell,
    /// # A session failed
    ///
    /// The island with its sound by default; a banner, or silent.
    pub failed: Tell,
    /// # A turn is done
    ///
    /// Silent by default (the bar's agents item and the Desk show it): a finished turn needs
    /// nothing of you. The island (until you look at it), or a banner.
    pub done: Tell,
}

/// How an agent's state is told (`[agents] waiting`, `failed`, `done`; COMMUNITY §6.1).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Tell {
    /// Banner
    Banner,
    /// Island
    Island,
    /// Silent
    Silent,
}

impl Tell {
    pub const ALL: [Tell; 3] = [Tell::Banner, Tell::Island, Tell::Silent];

    pub fn word(self) -> &'static str {
        match self {
            Tell::Banner => "banner",
            Tell::Island => "island",
            Tell::Silent => "silent",
        }
    }
}

impl Default for AgentsConfig {
    fn default() -> Self {
        Self {
            allow_notifications: false,
            allow_clipboard: false,
            projects_dir: None,
            // One place for what needs you, the island; a finished turn needs nothing. Banners
            // beside the island said it twice, and a sound at every finished turn (every chat
            // opened rang) was noise (a report 2026-12-16).
            waiting: Tell::Island,
            failed: Tell::Island,
            done: Tell::Silent,
        }
    }
}

impl AgentsConfig {
    /// The projects folder, `~` expanded.
    pub fn projects(&self) -> PathBuf {
        let home = std::env::var_os("HOME")
            .map(PathBuf::from)
            .unwrap_or_default();
        match self.projects_dir.as_deref() {
            Some("~") => home,
            Some(d) => d
                .strip_prefix("~/")
                .map_or_else(|| PathBuf::from(d), |rest| home.join(rest)),
            None => home.join("Projects"),
        }
    }
}

/// One saved text (`[[snippets]]`): its name (what `;` finds it by, and its keyword: `;sig
/// John` fills its arguments with "John") and its text, with placeholders
/// (`crate::placeholders`), checked when the file is read.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct Snippet {
    /// What `;` finds it by, and its keyword (`;sig John`).
    pub name: String,
    #[schemars(with = "String")]
    /// The text pasted, with placeholders (`{date}`, `{clipboard}`, `{argument}`…).
    pub text: crate::placeholders::Template,
}

/// One link (`[[quicklinks]]`): the keyword typed before its words, its name (found by it
/// too) and its address, with placeholders (`{query}` is what is typed after the key), every
/// value URL-encoded as it goes in.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct Quicklink {
    /// The keyword typed before its words (`gh serde`).
    pub key: String,
    /// Its name (found by it too).
    pub name: String,
    #[serde(deserialize_with = "link")]
    #[schemars(with = "String")]
    /// Its address, with placeholders (`{query}`: what is typed after the key), each value
    /// URL-encoded.
    pub url: crate::placeholders::Template,
}

/// A link's address: a template.
fn link<'de, D: serde::Deserializer<'de>>(d: D) -> Result<crate::placeholders::Template, D::Error> {
    <crate::placeholders::Template as Deserialize>::deserialize(d)
}

/// `[desk]`: which of the Desk's Quick tiles show and in what order (`panels::desk::TILES`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct DeskConfig {
    /// Tile ids in order; unset: every tile, in kestrel's order; empty: none.
    pub tiles: Option<Vec<String>>,
}

/// `[power]`: what each power source sets when the laptop changes to it. A change made while
/// on a source (the power mode tile, the brightness keys) is kept here for that source when it
/// is left, as Windows' power plans keep their own brightness per source.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct PowerConfig {
    /// The power mode set when the charger is plugged in (`plugged_in = "performance"`).
    #[schemars(with = "PowerMode")]
    pub plugged_in: crate::services::power::Profile,
    /// The power mode set when it is unplugged (`on_battery = "balanced"`).
    #[schemars(with = "PowerMode")]
    pub on_battery: crate::services::power::Profile,
    /// The screen's brightness (percent) set on each; unset: brightness is left alone.
    pub plugged_in_brightness: Option<u32>,
    /// The same on battery.
    pub on_battery_brightness: Option<u32>,
    /// # Power saver on battery at
    ///
    /// At this charge power saver turns on by itself; plugged in, the mode comes back.
    #[schemars(extend("examples" = [0, 10, 20, 30, 40], "x-unit" = "%", "x-zero" = "Never"))]
    pub saver_at: u32,
}

/// A power mode, by power-profiles-daemon's own name (`services::power::Profile`, which has no
/// schema of its own: the services crate knows nothing of config.toml).
#[derive(JsonSchema)]
#[schemars(rename_all = "kebab-case")]
#[allow(dead_code)]
enum PowerMode {
    PowerSaver,
    Balanced,
    Performance,
}

impl Default for PowerConfig {
    fn default() -> Self {
        use crate::services::power::Profile;
        Self {
            plugged_in: Profile::Performance,
            on_battery: Profile::Balanced,
            plugged_in_brightness: None,
            on_battery_brightness: None,
            saver_at: 0,
        }
    }
}

impl PowerConfig {
    /// The power mode for a source (`battery`: on battery).
    pub fn profile(&self, battery: bool) -> crate::services::power::Profile {
        if battery {
            self.on_battery
        } else {
            self.plugged_in
        }
    }

    /// The brightness kept for a source (percent), if brightness follows the source.
    pub fn brightness(&self, battery: bool) -> Option<u32> {
        if battery {
            self.on_battery_brightness
        } else {
            self.plugged_in_brightness
        }
    }

    /// The config.toml keys for a source's power mode and brightness.
    pub fn keys(battery: bool) -> (&'static str, &'static str) {
        if battery {
            ("on_battery", "on_battery_brightness")
        } else {
            ("plugged_in", "plugged_in_brightness")
        }
    }
}

/// `[idle]`: `kestrel idle`'s times, in seconds without input (0: never). The defaults: lock at
/// 30 min, screen off at 45 min, suspend at 1 h 30 min, lock before sleep, no dim.
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct IdleConfig {
    /// # Lock after
    ///
    /// Time without input before the session locks.
    #[schemars(extend("examples" = [0, 60, 120, 300, 600, 900, 1800, 2700, 3600, 5400], "x-unit" = "s", "x-zero" = "Never"))]
    pub lock: u32,
    /// # Turn the screen off after
    ///
    /// Time without input before the screen turns off.
    #[schemars(extend("examples" = [0, 60, 120, 300, 600, 900, 1800, 2700, 3600, 5400], "x-unit" = "s", "x-zero" = "Never"))]
    pub screen_off: u32,
    /// # Sleep after
    ///
    /// Time without input before the computer sleeps.
    #[schemars(extend("examples" = [0, 300, 600, 900, 1800, 2700, 3600, 5400, 7200], "x-unit" = "s", "x-zero" = "Never"))]
    pub suspend: u32,
    /// # Dim before the lock
    ///
    /// The screen dims to 30 % this long before the session locks.
    #[schemars(extend("examples" = [0, 15, 30, 60], "x-unit" = "s", "x-zero" = "Never"))]
    pub dim: u32,
    /// # Lock when the laptop sleeps
    ///
    /// The session locks before the computer sleeps, and the sleep waits for the lock.
    pub lock_before_sleep: bool,
    /// On battery: any time set here replaces the one above (`[idle.on_battery] lock = 600`).
    pub on_battery: IdleOnBattery,
}

impl Default for IdleConfig {
    fn default() -> Self {
        Self {
            lock: 1800,
            screen_off: 2700,
            suspend: 5400,
            dim: 0,
            lock_before_sleep: true,
            on_battery: IdleOnBattery::default(),
        }
    }
}

/// `[live]`: when a live wallpaper holds still, and how it plays.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct LiveConfig {
    /// # Live wallpaper holds still
    ///
    /// Its last picture stays while any of these is so.
    #[schemars(with = "Vec<LivePause>")]
    pub pause: Vec<String>,
    /// # Live wallpaper frame rate
    ///
    /// Pictures per second at most; the clip's own (shaders 30).
    #[schemars(extend("examples" = [0, 30, 60], "x-unit" = "fps", "x-zero" = "Its own"))]
    pub fps: u32,
    /// Seconds paused before the decoder and its buffers are freed (0: never).
    pub release_after: u64,
    /// The GPU that decodes ("auto": the first render node).
    pub render_node: String,
}

impl Default for LiveConfig {
    fn default() -> Self {
        Self {
            pause: ["fullscreen", "battery", "locked", "game"]
                .map(String::from)
                .to_vec(),
            fps: 0,
            release_after: 30,
            render_node: "auto".into(),
        }
    }
}

impl LiveConfig {
    /// Whether it holds still for `reason` (one of `pause`'s words).
    pub fn pauses_for(&self, reason: &str) -> bool {
        self.pause.iter().any(|p| p == reason)
    }
}

/// When a live wallpaper holds still (`LiveConfig::pause`), by name (for the schema: the
/// words stay strings in `LiveConfig`, an older file's unknown one ignored).
#[derive(JsonSchema)]
#[serde(rename_all = "lowercase")]
#[allow(dead_code)]
enum LivePause {
    /// Fullscreen
    Fullscreen,
    /// Maximized
    Maximized,
    /// On battery
    Battery,
    /// Locked
    Locked,
    /// Game mode
    Game,
}

/// `[idle.on_battery]`: times on battery; an unset one is the plugged-in time.
#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct IdleOnBattery {
    /// # Lock after, on battery
    ///
    /// Unset: as when plugged in.
    #[schemars(extend("examples" = [0, 60, 120, 300, 600, 900, 1800, 2700, 3600], "x-unit" = "s", "x-zero" = "Never", "x-null" = "As plugged in"))]
    pub lock: Option<u32>,
    /// # Turn the screen off after, on battery
    ///
    /// Unset: as when plugged in.
    #[schemars(extend("examples" = [0, 60, 120, 300, 600, 900, 1800, 2700, 3600], "x-unit" = "s", "x-zero" = "Never", "x-null" = "As plugged in"))]
    pub screen_off: Option<u32>,
    /// # Sleep after, on battery
    ///
    /// Unset: as when plugged in.
    #[schemars(extend("examples" = [0, 300, 600, 900, 1800, 2700, 3600, 5400], "x-unit" = "s", "x-zero" = "Never", "x-null" = "As plugged in"))]
    pub suspend: Option<u32>,
    /// On battery: seconds of dim before the lock.
    pub dim: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct NotificationRules {
    /// Apps whose notifications are dropped.
    pub muted: Vec<String>,
    /// Apps whose notifications are kept in the list without a banner.
    pub quiet: Vec<String>,
    /// # Sound
    ///
    /// A sound for each notification that shows a banner.
    pub sound: bool,
    /// Apps that show banners without a sound.
    pub silent: Vec<String>,
    /// # Banner time
    ///
    /// How long a banner stays when its app does not say.
    #[schemars(extend("examples" = [3, 5, 10], "x-unit" = "s"))]
    pub banner: u64,
    /// # Let through Do not disturb
    ///
    /// Apps whose notifications come through Do not disturb and a focus session (a calls
    /// app, a family chat). kestrel decides what breaks through, never the sender's own
    /// urgency: these, and kestrel's own urgent ones (the battery almost empty, an app closed
    /// for memory, an agent waiting on an approval).
    pub through: Vec<String>,
    /// # Quiet while sharing the screen
    ///
    /// Banners wait in the list while the screen is shared, recorded or mirrored.
    pub quiet_while_sharing: bool,
    /// # Disk space and failed services
    ///
    /// Told when a disk is nearly full, a service fails or the kernel needs a restart.
    pub health: bool,
}

impl Default for NotificationRules {
    fn default() -> Self {
        Self {
            muted: Vec::new(),
            quiet: Vec::new(),
            sound: true,
            silent: Vec::new(),
            banner: 5,
            through: Vec::new(),
            quiet_while_sharing: true,
            health: true,
        }
    }
}

/// `[look]`: unset fields leave what is there alone.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct LookConfig {
    /// Apps' font (default: the shell's own).
    pub font: Option<String>,
    /// Its size in points (default 11).
    pub font_size: Option<u32>,
    /// Apps' monospace font.
    pub mono: Option<String>,
    /// Its size in points (default: `font_size`, as Settings sets one size for both; set by
    /// hand, its own).
    pub mono_size: Option<u32>,
    /// The icon theme GTK and Qt apps use. Set by hand only: kestrel's own surfaces never
    /// followed it (complaint 5 of the QA audit, 2026-12-15), so Settings has no row for it.
    pub icons: Option<String>,
    /// The cursor theme.
    pub cursor: Option<String>,
    /// # Corners
    ///
    /// The shell's corners, scaled: 0 square, 1 the design's own. Pills stay pills.
    #[schemars(extend("examples" = [0.0, 0.5, 1.0, 1.5], "x-null" = "1"))]
    pub radius: Option<f32>,
}

impl LookConfig {
    /// The part apps are themed with (fonts, icons, cursor): `radius` is the shell's own.
    pub fn for_apps(&self) -> Self {
        Self {
            radius: None,
            ..self.clone()
        }
    }

    /// The app font and size (the shell's own font, 11, unless chosen).
    pub fn font(&self) -> (String, u32) {
        (
            self.font
                .clone()
                .unwrap_or_else(|| crate::format::FONT_NAME.into()),
            self.font_size.unwrap_or(11),
        )
    }
    pub fn mono(&self) -> (String, u32) {
        (
            self.mono
                .clone()
                .unwrap_or_else(|| crate::format::MONO_NAME.into()),
            self.mono_size.or(self.font_size).unwrap_or(11),
        )
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct SoundConfig {
    /// # Volume keys step
    ///
    /// How far one press of a volume key moves the volume.
    #[schemars(extend("examples" = [2, 5, 10], "x-unit" = "%"))]
    pub step: u32,
    /// # Volume keys reach
    ///
    /// Above 100 % boosts quiet sound; 100 to 150.
    #[schemars(extend("examples" = [100, 150], "x-unit" = "%"))]
    pub max: u32,
    /// # Alert volume
    ///
    /// Notification and alert sounds, as a share of the output's volume.
    #[schemars(extend("examples" = [40, 70, 100], "x-unit" = "%"))]
    pub alerts: u32,
    /// # Click on volume change
    ///
    /// Each volume key press clicks at the new volume.
    pub feedback: bool,
    /// # Screenshot sound
    ///
    /// A shutter sound when a screenshot is taken.
    pub screenshot: bool,
}

impl Default for SoundConfig {
    fn default() -> Self {
        Self {
            step: 2,
            max: 150,
            alerts: 70,
            feedback: false,
            screenshot: true,
        }
    }
}

impl SoundConfig {
    /// The highest the output's volume goes (1.0 to 1.5): the keys' steps, the bar's wheel and
    /// every volume slider alike. The keys clamped `max` to 100-150 % and the sliders did not,
    /// so `max = 300` let a slider go to 300 % (NEXT D14).
    pub fn top(&self) -> f32 {
        self.max.clamp(100, 150) as f32 / 100.0
    }

    /// Alert volume as pw-play takes it (0 to 1).
    pub fn alert_volume(&self) -> f32 {
        self.alerts.min(100) as f32 / 100.0
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct ClockConfig {
    /// # Clock
    ///
    /// 24-hour (14:05) or 12-hour (2:05 PM).
    pub format: ClockFormat,
    /// # Date in the bar
    ///
    /// The date beside the time.
    pub date: bool,
    /// # Week starts on Sunday
    ///
    /// The calendar's weeks; off, Monday.
    pub week_starts_sunday: bool,
    /// # Seconds
    ///
    /// In the bar's clock (it then draws every second).
    pub seconds: bool,
}

impl Default for ClockConfig {
    fn default() -> Self {
        Self {
            format: ClockFormat::H24,
            date: true,
            week_starts_sunday: false,
            seconds: false,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Material {
    /// Black
    #[default]
    Black,
    /// Frosted
    Frosted,
}

/// Mouse actions added to a module: a command to run, or `kestrel:<command>` for kestrel's own
/// (`kestrel:toggle control`, `kestrel:volume +5%`). They fill buttons the module itself does
/// not use; its own click stays. A `kestrel:` one is read as the socket reads a command
/// (`api::parse`) when the file is read: one that is none is a mistake with its line.
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct ModuleConfig {
    #[serde(deserialize_with = "action")]
    /// Right click: a command, or `kestrel:<command>`.
    pub right: Option<String>,
    #[serde(deserialize_with = "action")]
    /// Middle click.
    pub middle: Option<String>,
    #[serde(deserialize_with = "action")]
    /// Scrolling up.
    pub scroll_up: Option<String>,
    #[serde(deserialize_with = "action")]
    /// Scrolling down.
    pub scroll_down: Option<String>,
}

/// The check of a module's `kestrel:` mouse action as config.toml is read (`action`): the
/// command API's own (`api::check_action`), handed over by the shell as it starts, since the
/// config sits below the API (docs/BUILD-SPLIT-2026-12-15.md). Unset (a tool that only reads
/// the config), an action is not checked.
static ACTION_CHECK: std::sync::OnceLock<ActionCheck> = std::sync::OnceLock::new();

/// A check of a `kestrel:` mouse action: Ok, or why not.
pub type ActionCheck = fn(&str) -> Result<(), String>;

/// Sets the check of a `kestrel:` mouse action (`ACTION_CHECK`), once.
pub fn set_action_check(check: ActionCheck) {
    let _ = ACTION_CHECK.set(check);
}

/// A module's mouse action: a program to run, or `kestrel:<command>`, which must be one.
fn action<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let a = String::deserialize(d)?;
    if let Some(c) = a.strip_prefix("kestrel:")
        && let Some(check) = ACTION_CHECK.get()
    {
        check(c).map_err(|why| serde::de::Error::custom(format!("{a:?}: {why}")))?;
    }
    Ok(Some(a))
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum BarStyle {
    /// One continuous bar joined to the screen frame.
    #[default]
    Full,
    /// Floating bubbles, one per module (neighbours in one `[bar] groups` entry share one); no
    /// frame.
    Bubbles,
}

impl BarStyle {
    /// The bar floats over the desktop as bubbles, with no frame.
    pub fn floating(self) -> bool {
        self != BarStyle::Full
    }
}

/// `[bar]`: module ids per section, in order. A module not listed is off.
#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct BarConfig {
    /// # Style
    ///
    /// One bar joined to the screen frame, or floating bubbles.
    pub style: BarStyle,
    /// Module ids on the left, in order.
    pub left: Vec<String>,
    /// Module ids in the centre.
    pub center: Vec<String>,
    /// Module ids on the right.
    pub right: Vec<String>,
    /// Bubble style: modules that share one bubble when they sit next to each other, e.g.
    /// `groups = [["network", "bluetooth", "volume", "battery"]]`. Everything else stands alone.
    pub groups: Vec<Vec<String>>,
    /// The music visualiser in the time pill.
    pub visualiser: bool,
    /// The battery's percentage beside its icon.
    pub battery_percent: bool,
    /// # Per screen
    ///
    /// A screen's own sections, by its name (`hyprctl monitors`: "DP-1", "eDP-1"): each of
    /// `left`, `center`, `right` given takes the place of the one above on that screen; one not
    /// given is the one above. `[bar.screens."DP-1"] right = ["battery", "power"]`.
    pub screens: std::collections::BTreeMap<String, ScreenBar>,
}

/// `[bar.screens."NAME"]`: one screen's own sections (`BarConfig::screens`).
#[derive(Clone, Debug, Default, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct ScreenBar {
    /// Module ids on this screen's left, in order (left out: `[bar]`'s).
    pub left: Option<Vec<String>>,
    /// Module ids in this screen's centre (left out: `[bar]`'s).
    pub center: Option<Vec<String>>,
    /// Module ids on this screen's right (left out: `[bar]`'s).
    pub right: Option<Vec<String>>,
}

impl Default for BarConfig {
    fn default() -> Self {
        let v = |ids: &[&str]| ids.iter().map(|s| (*s).to_string()).collect();
        Self {
            style: BarStyle::Full,
            // A fresh install's way into Command from the bar (DESIGN-v2 §11, B5); AirPods
            // are not a default (B7: the Desk's Bluetooth row shows their charge). A config
            // that lists its own bar keeps it.
            left: v(&["command", "workspaces", "app"]),
            center: v(&["island"]),
            right: v(&[
                "privacy",
                "updates",
                "network",
                "bluetooth",
                "volume",
                "battery",
                "notifications",
                "power",
            ]),
            groups: vec![v(&[
                "tray",
                "privacy",
                "network",
                "bluetooth",
                "volume",
                "battery",
                "notifications",
            ])],
            visualiser: true,
            battery_percent: true,
            screens: std::collections::BTreeMap::new(),
        }
    }
}

impl BarConfig {
    /// Which group `id` belongs to, if any.
    pub fn group_of(&self, id: &str) -> Option<usize> {
        self.groups.iter().position(|g| g.iter().any(|m| m == id))
    }

    /// Whether music or weather (`id`) shows as a module of its own: when listed (unlisted,
    /// the island shows them).
    pub fn stands_alone(&self, id: &str) -> bool {
        self.contains(id)
    }

    /// Whether `id` is in the bar on any screen.
    pub fn contains(&self, id: &str) -> bool {
        self.ids().any(|m| m == id)
    }

    /// Every module id listed, on every screen (repeats included).
    pub fn ids(&self) -> impl Iterator<Item = &String> {
        self.left
            .iter()
            .chain(&self.center)
            .chain(&self.right)
            .chain(self.screens.values().flat_map(|s| {
                [&s.left, &s.center, &s.right]
                    .into_iter()
                    .flatten()
                    .flatten()
            }))
    }

    /// The sections on screen `name`: its own where `[bar.screens]` gives them, else these.
    pub fn sections(&self, name: &str) -> [&[String]; 3] {
        fn pick<'a>(mine: Option<&'a Vec<String>>, all: &'a [String]) -> &'a [String] {
            mine.map_or(all, Vec::as_slice)
        }
        let own = self.screens.get(name);
        [
            pick(own.and_then(|s| s.left.as_ref()), &self.left),
            pick(own.and_then(|s| s.center.as_ref()), &self.center),
            pick(own.and_then(|s| s.right.as_ref()), &self.right),
        ]
    }
}

/// The screen frame as configured (`[frame]`).
#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq)]
#[schemars(deny_unknown_fields)]
#[serde(default)]
pub struct FrameConfig {
    /// # Frame thickness
    ///
    /// Around the screen, with the full bar.
    #[schemars(extend("examples" = [0.0, 2.0, 4.0, 8.0], "x-unit" = "px", "x-zero" = "None"))]
    pub thickness: f32,
    /// # Frame corners
    ///
    /// The screen's corner radius inside the frame. Left out, it follows the windows: their
    /// corner radius plus the gap round them (`[hyprland] decoration.rounding` +
    /// `general.gaps_out`), so a window's corner sits concentric in the frame's.
    #[serde(skip_serializing_if = "Option::is_none")]
    #[schemars(extend("examples" = [0.0, 12.0, 20.0, 28.0], "x-unit" = "px", "x-zero" = "Square"))]
    pub radius: Option<f32>,
}

impl Default for FrameConfig {
    fn default() -> Self {
        Self {
            thickness: 4.0,
            radius: None,
        }
    }
}

/// The screen frame in effect: its thickness and its inner corners' radius (`Config::frame`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub thickness: f32,
    pub radius: f32,
}

impl Config {
    /// The frame as configured, its radius following the windows when left out: Hyprland's
    /// window rounding plus the gap between a window and the screen's edge, as nested rounded
    /// shapes are drawn concentric (Apple's rule): the window's corner then turns exactly with
    /// the frame's (a frame of 20 round windows of 12 five pixels in crossed them: a report
    /// 2026-12-15). Hyprland's own defaults when the config holds neither.
    pub fn frame(&self) -> Frame {
        let number = |path: &[&str], or: f32| {
            let mut v: Option<&toml::Value> = None;
            let mut table = Some(&self.hyprland);
            for key in path {
                v = table.and_then(|t| t.get(*key));
                table = v.and_then(toml::Value::as_table);
            }
            // A number, or Hyprland's "top right bottom left" string (its first side).
            v.and_then(|v| {
                v.as_float()
                    .or_else(|| v.as_integer().map(|i| i as f64))
                    .or_else(|| v.as_str()?.split_whitespace().next()?.parse().ok())
            })
            .map_or(or, |n| n as f32)
        };
        let radius = self.frame.radius.unwrap_or_else(|| {
            number(&["decoration", "rounding"], 10.0) + number(&["general", "gaps_out"], 20.0)
        });
        Frame {
            thickness: self.frame.thickness,
            radius: radius.max(0.0),
        }
    }
}

impl Default for Config {
    fn default() -> Self {
        Self {
            wallpaper: None,
            wallpaper_dir: None,
            wallpaper_every: 0,
            frame: FrameConfig::default(),
            workspaces: 5,
            theme_apps: true,
            material: Material::Black,
            accent: None,
            editor: None,
            look: LookConfig::default(),
            weather_city: None,
            weather_latitude: None,
            weather_longitude: None,
            night_light_temperature: 4500,
            night_light_schedule: false,
            gpu: true,
            cursor_size: None,
            quiet_from: None,
            quiet_to: None,
            bar: BarConfig::default(),
            modules: std::collections::BTreeMap::new(),
            clock: ClockConfig::default(),
            sound: SoundConfig::default(),
            weather_units: Units::Celsius,
            notifications: NotificationRules::default(),
            power: PowerConfig::default(),
            idle: IdleConfig::default(),
            live: LiveConfig::default(),
            desk: DeskConfig::default(),
            snippets: Vec::new(),
            quicklinks: Vec::new(),
            agents: AgentsConfig::default(),
            screentime: ScreentimeConfig::default(),
            command: CommandConfig::default(),
            plugins: std::collections::BTreeMap::new(),
            hyprland: toml::Table::new(),
            shortcuts: Vec::new(),
            window_rules: Vec::new(),
            devices: Vec::new(),
        }
    }
}

/// Whether kestrel knows where its config and state live: HOME, or both XDG_CONFIG_HOME and
/// XDG_STATE_HOME. Checked once at start, which ends with this error: without them the config
/// and state were read and written relative to wherever kestrel was started (QA 2026-12-05).
pub fn check_home() -> Result<(), String> {
    let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
    if set("HOME") || (set("XDG_CONFIG_HOME") && set("XDG_STATE_HOME")) {
        Ok(())
    } else {
        Err(
            "neither HOME nor XDG_CONFIG_HOME and XDG_STATE_HOME are set: kestrel does not \
             know where its config and state are"
                .into(),
        )
    }
}

/// kestrel's state directory (`$XDG_STATE_HOME/kestrel`): things the shell remembers.
pub fn state_dir() -> PathBuf {
    if cfg!(any(test, feature = "test-paths")) {
        return test_home().join("state").join("kestrel");
    }
    std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .unwrap_or_default()
        .join("kestrel")
}

pub fn path() -> PathBuf {
    if cfg!(any(test, feature = "test-paths")) {
        return test_home()
            .join("config")
            .join("kestrel")
            .join("config.toml");
    }
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_default();
    base.join("kestrel").join("config.toml")
}

/// Under `cargo test`, kestrel's own folders (config, state, history, init.lua) are a folder
/// of this test run's own in the temporary directory, which is never created unless a test
/// writes there: no test reads the user's config or writes the user's state, and a test sees the defaults
/// whatever the user's config says.
fn test_home() -> PathBuf {
    std::env::temp_dir().join(format!("kestrel-test-{}", std::process::id()))
}

/// The last config.toml this process read, and the document it was typed from: each key's
/// last good value (`parse`).
static LAST_GOOD: std::sync::Mutex<Option<(Config, toml::Table)>> = std::sync::Mutex::new(None);

/// config.toml as read: the config in effect, and each wrong value in it (its line and why),
/// whose key kept its last good value while the rest applied.
#[derive(Clone, Debug)]
pub struct Read {
    pub config: Config,
    pub mistakes: Vec<String>,
    /// Keys kestrel does not know (dotted paths): accepted and ignored, and said (a misspelt key
    /// is the commonest mistake, and it went only to the journal: critique A21).
    pub unknown: Vec<String>,
}

/// The config in effect: config.toml as read now, a wrong key at its last good value; or,
/// while the whole file can't be read (not TOML), the last one this process read (a change
/// applies only once it reads, as the shell's "config not applied"). A typo saved never resets
/// anything: the defaults it once read meant every app's font was written back to them at the
/// next colour change (QA 2026-12-05). With nothing read yet (it was broken at start), the
/// defaults, said as the error it is.
pub fn load() -> Config {
    match read() {
        Ok(r) => {
            for m in &r.mistakes {
                log::warn!("{m}; that key keeps its last good value");
            }
            r.config
        }
        Err(e) => {
            let last = LAST_GOOD.lock().ok().and_then(|l| l.clone());
            match last {
                Some((c, _)) => {
                    log::warn!("{e}; the last good config.toml stays in effect");
                    c
                }
                None => {
                    log::error!("{e}; nothing read yet: the defaults are in effect");
                    Config::default()
                }
            }
        }
    }
}

/// The config and its wrong values ("config.toml, line 12: unknown variant `pils`, expected
/// one of `full`, `bubbles`"), or what makes the whole file unreadable. A missing file
/// is the defaults, not an error; one that cannot be read is.
pub fn read() -> Result<Read, String> {
    let p = path();
    let s = match std::fs::read_to_string(&p) {
        Ok(s) => s,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            return Ok(Read {
                config: Config::default(),
                mistakes: Vec::new(),
                unknown: Vec::new(),
            });
        }
        Err(e) => return Err(format!("{}: {e}", p.display())),
    };
    let last = LAST_GOOD
        .lock()
        .ok()
        .and_then(|l| l.as_ref().map(|(_, doc)| doc.clone()));
    let mut parsed = parse::parse("config.toml", &s, last.as_ref())?;
    parsed
        .mistakes
        .extend(crate::hypr_settings::lua_mistakes(&parsed.config.hyprland));
    warn_unknown(parsed.unknown.clone());
    if let Ok(mut l) = LAST_GOOD.lock() {
        *l = Some((parsed.config.clone(), parsed.good));
    }
    Ok(Read {
        config: parsed.config,
        mistakes: parsed.mistakes,
        unknown: parsed.unknown,
    })
}

/// What config.toml's mistakes say, in one form wherever they are said (the shell's notice at
/// boot and on a save, Settings): a title and the lines (`None`: nothing to say). `whole` is a
/// file that cannot be read at all; `mistakes` are keys kept at their last good value;
/// `unknown` keys are ignored.
pub fn notice(
    whole: Option<&str>,
    mistakes: &[String],
    unknown: &[String],
) -> Option<(String, String)> {
    if let Some(e) = whole {
        return Some((
            "Config not applied".into(),
            format!("{e}\nNothing in it applied: the settings in effect stay until it is fixed."),
        ));
    }
    let mut lines: Vec<String> = mistakes.to_vec();
    match mistakes.len() {
        0 => {}
        1 => lines.push("That setting keeps its last good value; the rest applied.".into()),
        _ => lines.push("Those settings keep their last good value; the rest applied.".into()),
    }
    if !unknown.is_empty() {
        lines.push(format!(
            "Not kestrel's, so ignored: {}",
            unknown
                .iter()
                .map(|k| format!("“{k}”"))
                .collect::<Vec<_>>()
                .join(", ")
        ));
    }
    if lines.is_empty() {
        return None;
    }
    let title = if mistakes.is_empty() {
        "Config: keys ignored"
    } else {
        "Config partly applied"
    };
    Some((title.into(), lines.join("\n")))
}

/// `kestrel config check`: every mistake in `text` (the file `name`), each with its line, and
/// the keys kestrel does not know. With no last good read: what a fresh start would say.
pub fn check(name: &str, text: &str) -> (Vec<String>, Vec<String>) {
    match parse::parse(name, text, None) {
        Ok(mut p) => {
            p.mistakes
                .extend(crate::hypr_settings::lua_mistakes(&p.config.hyprland));
            (p.mistakes, p.unknown)
        }
        Err(whole) => (vec![whole], Vec::new()),
    }
}

/// config.toml's text as the config, or its first mistake (the line and why).
#[cfg(test)]
fn parse(s: &str) -> Result<Config, String> {
    let p = parse::parse("config.toml", s, None)?;
    match p.mistakes.into_iter().next() {
        Some(m) => Err(m),
        None => Ok(p.config),
    }
}

/// Keys config.toml has that kestrel does not know are still accepted (a newer file works
/// with an older build), but each is said once: `[idle] lok = 300` was ignored with no word,
/// and the default applied while the user thought it set (QA 2026-12-05).
fn warn_unknown(paths: Vec<String>) {
    static SAID: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());
    let Ok(mut said) = SAID.lock() else { return };
    for p in paths {
        if said.contains(&p) {
            continue;
        }
        log::warn!("config.toml: unknown key `{p}`, ignored");
        said.push(p);
    }
}

/// `accent`: "#rrggbb" (or "rrggbb") or "wallpaper:N". "#fff" read as 0x000fff, a dark blue,
/// and "teal" quietly meant the wallpaper's colours (QA 2026-12-05).
fn accent<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let a = String::deserialize(d)?;
    let ok = match a.strip_prefix("wallpaper:") {
        Some(n) => n.parse::<usize>().is_ok(),
        None => {
            let hex = a.strip_prefix('#').unwrap_or(&a);
            hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit())
        }
    };
    if ok {
        Ok(Some(a))
    } else {
        Err(serde::de::Error::custom(format!(
            "accent {a:?} is not a colour \"#rrggbb\" (six hex digits) or \"wallpaper:N\""
        )))
    }
}

/// `quiet_from` / `quiet_to`: "HH:MM", or "" for off. "22.00" quietly turned quiet hours off.
fn clock_time<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<String>, D::Error> {
    let t = String::deserialize(d)?;
    if t.is_empty() {
        return Ok(None);
    }
    match chrono::NaiveTime::parse_from_str(&t, "%H:%M") {
        Ok(_) => Ok(Some(t)),
        Err(_) => Err(serde::de::Error::custom(format!(
            "{t:?} is not a time \"HH:MM\" (24 h, as \"22:00\")"
        ))),
    }
}

/// Where the package installs config.toml's schema (`schema`); a config.toml Settings creates
/// names it on its first line (`#:schema`, read by TOML language servers such as Taplo), so
/// an editor completes and checks keys while they are typed.
pub const SCHEMA_PATH: &str = "/usr/share/kestrel/config.schema.json";

/// config.toml's JSON Schema (draft 7, the one TOML language servers all read), from `Config`:
/// every key with its doc comment as its description and its default. Unknown top-level keys
/// are allowed (a newer kestrel's file works with an older build, as reading it does); inside
/// a known table they are not, except the open ones (`[hyprland]`, a plugin's settings).
pub fn schema() -> serde_json::Value {
    let mut s = schemars::generate::SchemaSettings::draft07()
        .into_generator()
        .into_root_schema_for::<Config>();
    s.insert("title".into(), "kestrel's config.toml".into());
    s.to_value()
}

/// Saves the wallpaper choice, keeping the rest of the file (and its comments) as it is.
pub fn set_wallpaper(path: &str) {
    set(&[], "wallpaper", toml_edit::value(path));
}

/// Change one setting in config.toml in place (comments and the rest kept as they are).
/// `table` is the path of tables (`&["bar"]`, or `&[]` for a top-level key). The file is
/// watched, so the change applies at once.
/// One change to config.toml: a key in a table (`[]` the top level), and its new value
/// (`Item::None` removes it).
#[derive(Clone, Debug)]
pub struct Edit {
    pub table: Vec<String>,
    pub key: String,
    pub value: toml_edit::Item,
}

impl Edit {
    pub fn new(table: &[&str], key: &str, value: toml_edit::Item) -> Self {
        Self {
            table: table.iter().map(|t| (*t).to_string()).collect(),
            key: key.to_string(),
            value,
        }
    }

    /// Writes it to config.toml, or says why it was not written.
    pub fn write(self) -> Result<(), String> {
        let table: Vec<&str> = self.table.iter().map(String::as_str).collect();
        change(&table, &self.key, self.value)
    }
}

/// `change`, for callers with no one to tell: a failure is logged.
pub fn set(table: &[&str], key: &str, value: toml_edit::Item) {
    if let Err(e) = change(table, key, value) {
        log::error!("config: {e}");
    }
}

/// Sets one key in config.toml (read, changed, written), or says why it was not: a Settings
/// switch flipped against a file that does not parse snapped back with no word (QA
/// 2026-12-05). Only from a job on the disk writer (`crate::disk::write`): two threads doing
/// this at once could each write over the other's change from a stale read.
pub fn change(table: &[&str], key: &str, value: toml_edit::Item) -> Result<(), String> {
    change_file(&self::path(), table, key, value)
}

/// `change`, in the file `p`.
fn change_file(
    p: &std::path::Path,
    table: &[&str],
    key: &str,
    value: toml_edit::Item,
) -> Result<(), String> {
    let new =
        matches!(std::fs::symlink_metadata(p), Err(e) if e.kind() == std::io::ErrorKind::NotFound);
    let text = crate::services::files::text_to_change(p)
        .map_err(|e| format!("{}: {e}; not changing it", p.display()))?;
    let mut changed = edited(&text, table, key, value)
        .map_err(|e| format!("{}: {e}; not changing it", p.display()))?;
    // A file made here names its schema first; a file that is there is never given one.
    if new {
        changed = format!("#:schema {SCHEMA_PATH}\n\n{changed}");
    }
    // Whole or not at all: a crash in the middle never leaves the user's config empty or cut,
    // and the watcher (and the prompt process) never read half of it.
    crate::services::files::write_atomic(p, changed.as_bytes())
        .map_err(|e| format!("{}: {e}", p.display()))
        .map(|()| migrate::written())
}

/// config.toml's `text` with one key set (`Item::None` removes it), its tables made as needed,
/// comments and everything else kept as written. A key set to what it is anyway (its default)
/// goes instead, and so does every table left empty (Noctalia's settings do the same): the file
/// holds only real choices, and a later change of a default reaches it. A file holding such
/// keys or tables keeps them until Settings next writes it, never rewritten on its own.
fn edited(text: &str, table: &[&str], key: &str, value: toml_edit::Item) -> Result<String, String> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "it does not parse".to_string())?;
    // What is written is in today's terms (`migrate`): the file converges on them as Settings
    // writes it, never by a rewrite of its own.
    migrate::run(doc.as_table_mut());
    let mut t = doc.as_table_mut();
    for (i, name) in table.iter().enumerate() {
        if !t.contains_key(name) {
            // A table made only to hold another has no header of its own (`[plugins.disk]`,
            // not `[plugins]` above it).
            let mut new = toml_edit::Table::new();
            new.set_implicit(i + 1 < table.len());
            t.insert(name, toml_edit::Item::Table(new));
        }
        t = t
            .get_mut(name)
            .and_then(toml_edit::Item::as_table_mut)
            .ok_or_else(|| format!("[{name}] is not a table"))?;
    }
    // A value changed in place keeps the comments around it (`insert` made the key anew: the
    // lines above it, the file's `#:schema` among them, and the comment after it went).
    let set = !value.is_none();
    match (t.get_mut(key), value) {
        (_, toml_edit::Item::None) => {
            t.remove(key);
        }
        (Some(old @ toml_edit::Item::Value(_)), toml_edit::Item::Value(mut v)) => {
            if let Some(o) = old.as_value() {
                *v.decor_mut() = o.decor().clone();
            }
            *old = toml_edit::Item::Value(v);
        }
        (_, value) => {
            t.insert(key, value);
        }
    }
    if set && changes_nothing(&doc, table, key) {
        remove(doc.as_table_mut(), table, key);
    }
    drop_empty_tables(doc.as_table_mut());
    Ok(doc.to_string())
}

/// One entry of a top-level array of tables (`[[shortcuts]]`, `[[window_rules]]`,
/// `[[devices]]`) changed in config.toml in place: the entries whose `field` is `id` are
/// replaced by `entry` (appended when there is none), or taken out (`None`). Every other
/// entry, right or wrong, and the comments stay as written. Refused when the entry would not
/// take effect: the array holds a mistake, so the whole array is set aside when the file is
/// read (`present` says whether the typed config has it), said with its line ("fix it first").
///
/// The whole array was written back from the typed list before: after a restart a typo in one
/// shortcut emptied that list, and adding a shortcut in Settings wrote the empty list plus the
/// new one, so every other shortcut was gone (critique A5). Only from the disk writer.
pub fn change_entry(
    array: &str,
    field: &str,
    id: &str,
    entry: Option<toml_edit::Table>,
    present: impl Fn(&Config) -> bool,
) -> Result<(), String> {
    let adding = entry.is_some();
    write_entry_edit(array, adding, present, |text| {
        Ok(edited_entry(text, array, field, id, entry)?)
    })
}

/// One named entry of the array of tables `array` saved in config.toml, in one write: the
/// entry whose `field` is `was` edited in its place (renamed when `id` differs), or, with no
/// `was`, a new one appended. Refused with `taken` ("A snippet named “email” already exists"),
/// nothing written, when another entry is already named `id`; refused as `change_entry` is
/// when it would not take effect. A rename is this one edit: when it is refused or the write
/// fails, the old entry is there as it was.
///
/// Saving went through `change_entry` by name, which replaces the entry of that name: a new
/// snippet or quicklink named as another overwrote it, and a rename took the old entry out in
/// one write and put the new one in with a second, so a refused second write lost it.
pub fn save_named_entry(
    array: &str,
    field: &str,
    was: Option<&str>,
    id: &str,
    entry: toml_edit::Table,
    taken: &str,
    present: impl Fn(&Config) -> bool,
) -> Result<(), String> {
    write_entry_edit(array, true, present, |text| {
        named_entry(text, array, field, was, id, entry, taken)
    })
}

/// config.toml edited by `edit` (its text in, the new text out) and written whole, unless the
/// edit is refused, or (`adding`) the entry would not take effect (`present`: the typed config
/// has it; a mistake in the array sets it aside, said with its line: "fix it first").
fn write_entry_edit(
    array: &str,
    adding: bool,
    present: impl Fn(&Config) -> bool,
    edit: impl FnOnce(&str) -> Result<String, Refused>,
) -> Result<(), String> {
    let p = path();
    let text = crate::services::files::text_to_change(&p)
        .map_err(|e| format!("{}: {e}; not changing it", p.display()))?;
    let changed = edit(&text).map_err(|r| match r {
        Refused::Taken(why) => why,
        Refused::Unreadable(e) => format!("{}: {e}; not changing it", p.display()),
    })?;
    if adding {
        let typed = parse::parse("config.toml", &changed, None)?;
        if !present(&typed.config) {
            let why = typed
                .mistakes
                .first()
                .cloned()
                .unwrap_or_else(|| format!("config.toml: `{array}` can't be read"));
            return Err(format!("{why}; fix it first"));
        }
    }
    crate::services::files::write_atomic(&p, changed.as_bytes())
        .map_err(|e| format!("{}: {e}", p.display()))
        .map(|()| migrate::written())
}

/// Why an entry's edit is not made.
#[derive(Debug, PartialEq)]
enum Refused {
    /// Another entry has the name (said as given).
    Taken(String),
    /// The file or the array can't be read as one.
    Unreadable(String),
}

impl From<String> for Refused {
    fn from(e: String) -> Self {
        Refused::Unreadable(e)
    }
}

/// config.toml's `text` with one named entry saved (`save_named_entry`).
fn named_entry(
    text: &str,
    array: &str,
    field: &str,
    was: Option<&str>,
    id: &str,
    entry: toml_edit::Table,
    taken: &str,
) -> Result<String, Refused> {
    let doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "it does not parse".to_string())?;
    let named =
        |t: &dyn toml_edit::TableLike| t.get(field).and_then(toml_edit::Item::as_str) == Some(id);
    let exists = match doc.get(array) {
        Some(toml_edit::Item::ArrayOfTables(a)) => a.iter().any(|t| named(t)),
        Some(toml_edit::Item::Value(toml_edit::Value::Array(a))) => a
            .iter()
            .any(|v| v.as_inline_table().is_some_and(|t| named(t))),
        _ => false,
    };
    if exists && was != Some(id) {
        return Err(Refused::Taken(taken.to_string()));
    }
    Ok(edited_entry(
        text,
        array,
        field,
        was.unwrap_or(id),
        Some(entry),
    )?)
}

/// config.toml's `text` with one entry of the array of tables `array` changed (`change_entry`).
fn edited_entry(
    text: &str,
    array: &str,
    field: &str,
    id: &str,
    entry: Option<toml_edit::Table>,
) -> Result<String, String> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "it does not parse".to_string())?;
    migrate::run(doc.as_table_mut());
    let is =
        |t: &dyn toml_edit::TableLike| t.get(field).and_then(toml_edit::Item::as_str) == Some(id);
    match doc.get_mut(array) {
        None => {
            if let Some(e) = entry {
                let mut a = toml_edit::ArrayOfTables::new();
                a.push(e);
                doc.insert(array, toml_edit::Item::ArrayOfTables(a));
            }
        }
        Some(toml_edit::Item::ArrayOfTables(a)) => {
            let at = a.iter().position(|t| is(t));
            // Its other copies go (one entry per id); the first keeps its place.
            let mut i = 0;
            a.retain(|t| {
                let keep = !is(t) || Some(i) == at;
                i += 1;
                keep
            });
            match (at, entry) {
                (Some(n), Some(mut e)) => {
                    if let Some(old) = a.get_mut(n) {
                        *e.decor_mut() = old.decor().clone();
                        *old = e;
                    }
                }
                (Some(n), None) => {
                    a.remove(n);
                }
                (None, Some(e)) => a.push(e),
                (None, None) => {}
            }
        }
        // Written inline (`shortcuts = [{ … }]`): the same, entry by entry.
        Some(toml_edit::Item::Value(toml_edit::Value::Array(a))) => {
            let at = a
                .iter()
                .position(|v| v.as_inline_table().is_some_and(|t| is(t)));
            let mut i = 0;
            a.retain(|v| {
                let keep = !v.as_inline_table().is_some_and(|t| is(t)) || Some(i) == at;
                i += 1;
                keep
            });
            match (at, entry) {
                (Some(n), Some(e)) => {
                    a.replace(n, e.into_inline_table());
                }
                (Some(n), None) => {
                    a.remove(n);
                }
                (None, Some(e)) => a.push(e.into_inline_table()),
                (None, None) => {}
            }
        }
        Some(_) => return Err(format!("`{array}` is not a list of tables")),
    }
    drop_empty_tables(doc.as_table_mut());
    Ok(doc.to_string())
}

/// Whether `key` in `table` changes nothing: the file typed with it and without it is the same
/// config, with the same mistakes. Exact by construction, whatever the key's type or how its
/// value is written (`4` or `4.0`, `""` for an unset time), with no list of defaults to keep.
fn changes_nothing(doc: &toml_edit::DocumentMut, table: &[&str], key: &str) -> bool {
    let mut without = doc.clone();
    remove(without.as_table_mut(), table, key);
    let typed = |d: &toml_edit::DocumentMut| parse::parse("config.toml", &d.to_string(), None);
    match (typed(doc), typed(&without)) {
        (Ok(with), Ok(without)) => {
            with.config == without.config && with.mistakes.len() == without.mistakes.len()
        }
        _ => false,
    }
}

/// `key` taken out of `table` (a path of tables from `root`).
fn remove(root: &mut toml_edit::Table, table: &[&str], key: &str) {
    let mut t = root;
    for name in table {
        match t.get_mut(name).and_then(toml_edit::Item::as_table_mut) {
            Some(next) => t = next,
            None => return,
        }
    }
    t.remove(key);
}

/// Every table with nothing in it goes (after its own empty tables), unless a comment sits on
/// it: an empty table means what no table means, and Settings once left 13 `[modules.*]`
/// behind in a real config. An array of tables with none goes too.
fn drop_empty_tables(t: &mut toml_edit::Table) {
    let mut gone = Vec::new();
    for (k, item) in t.iter_mut() {
        let empty = match item {
            toml_edit::Item::Table(sub) => {
                drop_empty_tables(sub);
                let commented = sub
                    .decor()
                    .prefix()
                    .and_then(toml_edit::RawString::as_str)
                    .is_some_and(|p| p.contains('#'));
                sub.is_empty() && !commented
            }
            toml_edit::Item::ArrayOfTables(a) => a.is_empty(),
            _ => false,
        };
        if empty {
            gone.push(k.get().to_string());
        }
    }
    for k in gone {
        t.remove(&k);
    }
}

/// One change to a list of names in config.toml (`change_list`).
#[derive(Clone, Debug)]
pub enum ListEdit {
    /// The name at the list's end (nothing when it is there already).
    Add(String),
    /// The name out of the list, its comments passed to the one after it.
    Remove(String),
    /// Two names trade places (each place keeps its comments).
    Swap(String, String),
}

/// One name added to, taken from or moved in the list `table` › `key` of config.toml, the
/// list edited in place: names kestrel does not know, the other names' order and every
/// comment stay as written. Unset, the list starts as `unset` (what the key means when it is
/// not written). Refused, said with why, while the key holds a mistake (not a list, or
/// something in it that is not a name): writing over it would lose what was meant. Only from
/// the disk writer (`change`'s rule).
pub fn change_list(
    table: &[&str],
    key: &str,
    unset: &[String],
    edit: ListEdit,
) -> Result<(), String> {
    let p = self::path();
    let text = crate::services::files::text_to_change(&p)
        .map_err(|e| format!("{}: {e}; not changing it", p.display()))?;
    let changed = edited_list(&text, table, key, unset, &edit)?;
    crate::services::files::write_atomic(&p, changed.as_bytes())
        .map_err(|e| format!("{}: {e}", p.display()))
        .map(|()| migrate::written())
}

/// Several `change_list` edits in one write, each made on what the one before left, all
/// against the file as it is now: one of them refused (its key holds a mistake) refuses them
/// all, said with why, and nothing is written. A name taken from a list not written is not
/// written either (no empty list made for it). Only from the disk writer (`change`'s rule).
pub fn change_lists(edits: &[(&[&str], &str, &[String], ListEdit)]) -> Result<(), String> {
    let p = self::path();
    let mut text = crate::services::files::text_to_change(&p)
        .map_err(|e| format!("{}: {e}; not changing it", p.display()))?;
    for (table, key, unset, edit) in edits {
        if matches!(edit, ListEdit::Remove(_)) && !has_key(&text, table, key) {
            continue;
        }
        text = edited_list(&text, table, key, unset, edit)?;
    }
    crate::services::files::write_atomic(&p, text.as_bytes())
        .map_err(|e| format!("{}: {e}", p.display()))
        .map(|()| migrate::written())
}

/// Whether `table` › `key` is written in the file's `text` (whatever it holds).
fn has_key(text: &str, table: &[&str], key: &str) -> bool {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        // Not parsed: the edit itself says so.
        return true;
    };
    let mut item = doc.as_item();
    for part in table {
        match item.get(part) {
            Some(i) => item = i,
            None => return false,
        }
    }
    item.get(key).is_some()
}

/// `change_list` on the file's `text`.
fn edited_list(
    text: &str,
    table: &[&str],
    key: &str,
    unset: &[String],
    edit: &ListEdit,
) -> Result<String, String> {
    let mut doc = text
        .parse::<toml_edit::DocumentMut>()
        .map_err(|_| "config.toml does not parse; fix it first".to_string())?;
    migrate::run(doc.as_table_mut());
    let name = format!("[{}] {key}", table.join("."));
    let mut t = doc.as_table_mut();
    for (i, part) in table.iter().enumerate() {
        if !t.contains_key(part) {
            let mut new = toml_edit::Table::new();
            new.set_implicit(i + 1 < table.len());
            t.insert(part, toml_edit::Item::Table(new));
        }
        t = t
            .get_mut(part)
            .and_then(toml_edit::Item::as_table_mut)
            .ok_or_else(|| format!("[{part}] in config.toml is not a table; fix it first"))?;
    }
    if !t.contains_key(key) {
        t.insert(key, list(unset));
    }
    let a = t
        .get_mut(key)
        .and_then(toml_edit::Item::as_array_mut)
        .ok_or_else(|| format!("{name} in config.toml is not a list of names; fix it first"))?;
    if let Some(v) = a.iter().find(|v| v.as_str().is_none()) {
        return Err(format!(
            "{name} in config.toml holds {}, not a name; fix it first",
            v.to_string().trim()
        ));
    }
    let at = |a: &toml_edit::Array, n: &str| a.iter().position(|v| v.as_str() == Some(n));
    match edit {
        ListEdit::Add(n) if at(a, n).is_none() => {
            // On its own line in a list written one to a line, as the last one is.
            match a.len() {
                0 | 1 => a.push(n.as_str()),
                len => {
                    let mut v = toml_edit::Value::from(n.as_str());
                    if let Some(last) = a.get(len - 1) {
                        let prefix = last.decor().prefix().and_then(|p| p.as_str());
                        let indent = prefix
                            .and_then(|p| p.rsplit_once('\n').map(|(_, i)| format!("\n{i}")))
                            .unwrap_or_else(|| " ".into());
                        v.decor_mut().set_prefix(indent);
                    }
                    a.push_formatted(v);
                }
            }
        }
        ListEdit::Add(_) => {}
        ListEdit::Remove(n) => {
            if let Some(i) = at(a, n) {
                let gone = a.remove(i);
                let comments = gone
                    .decor()
                    .prefix()
                    .and_then(|p| p.as_str())
                    .filter(|p| p.contains('#'))
                    .map(str::to_string);
                if let (Some(c), Some(next)) = (comments, a.get_mut(i)) {
                    let rest = next
                        .decor()
                        .prefix()
                        .and_then(|p| p.as_str())
                        .unwrap_or_default()
                        .trim_start_matches([' ', '\n'])
                        .to_string();
                    next.decor_mut().set_prefix(format!("{c}{rest}"));
                }
            }
        }
        ListEdit::Swap(x, y) => {
            if let (Some(i), Some(j)) = (at(a, x), at(a, y)) {
                a.replace(i, y.as_str());
                a.replace(j, x.as_str());
            }
        }
    }
    Ok(doc.to_string())
}

/// A list of strings as a config value.
pub fn list(items: &[String]) -> toml_edit::Item {
    let mut a = toml_edit::Array::new();
    for i in items {
        a.push(i.as_str());
    }
    toml_edit::value(a)
}

pub fn expand(p: &str) -> PathBuf {
    if let Some(rest) = p.strip_prefix("~/")
        && let Some(home) = std::env::var_os("HOME")
    {
        return PathBuf::from(home).join(rest);
    }
    PathBuf::from(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A list of names edited in place loses nothing: names kestrel does not know and the
    /// comments stay, the last name off leaves an empty list (none, not every one), unset it
    /// starts as its meaning, and a list holding a mistake is not written.
    #[test]
    fn a_list_edited_in_place_keeps_what_it_does_not_know() {
        let edit = |text: &str, e: ListEdit| {
            edited_list(text, &["desk"], "tiles", &["wifi".into(), "dnd".into()], &e)
        };
        let text = "[desk]\ntiles = [\n  \"wifi\",\n  # mine\n  \"future\",\n  \"dnd\",\n]\n";
        let out = edit(text, ListEdit::Remove("wifi".into())).unwrap();
        assert_eq!(
            out,
            "[desk]\ntiles = [\n  # mine\n  \"future\",\n  \"dnd\",\n]\n"
        );
        let out = edit(&out, ListEdit::Add("caffeine".into())).unwrap();
        assert!(out.contains("\"dnd\",\n  \"caffeine\""), "{out}");
        let out = edit(&out, ListEdit::Swap("dnd".into(), "caffeine".into())).unwrap();
        assert!(
            out.contains("\"future\",\n  \"caffeine\",\n  \"dnd\""),
            "{out}"
        );
        let one = edit(
            "[desk]\ntiles = [\"dnd\"]\n",
            ListEdit::Remove("dnd".into()),
        )
        .unwrap();
        assert_eq!(one, "[desk]\ntiles = []\n");
        let unset = edit("", ListEdit::Remove("dnd".into())).unwrap();
        assert_eq!(unset, "[desk]\ntiles = [\"wifi\"]\n");
        for mistake in [
            "[desk]\ntiles = 3\n",
            "[desk]\ntiles = [\"wifi\", 5]\n",
            "desk = 2\n",
        ] {
            assert!(
                edit(mistake, ListEdit::Add("dnd".into())).is_err(),
                "{mistake}"
            );
        }
    }

    /// A typo in one hand-written shortcut, a restart (no last good read: the whole list is set
    /// aside), then a shortcut added in Settings: every other shortcut, the wrong one and the
    /// comments stay, and the add is refused while it would not take effect (critique A5: the
    /// whole list written back from the empty read lost them all).
    #[test]
    fn a_typo_a_restart_and_an_added_shortcut_lose_nothing() {
        let text = "# mine\n\
            [[shortcuts]]\nkeys = \"SUPER + T\"\nname = \"Terminal\"\ncommand = \"kitty\"\n\n\
            [[shortcuts]]\nkeys = \"SUPER + B\"\nname = 5 # the typo\ncommand = \"firefox\"\n\n\
            [[shortcuts]]\nkeys = \"SUPER + E\"\nname = \"Files\"\ncommand = \"nautilus\"\n";
        // After a restart: no last good read, the list set aside whole, said once.
        let read = super::parse::parse("config.toml", text, None).unwrap();
        assert!(read.config.shortcuts.is_empty());
        assert_eq!(read.mistakes.len(), 1, "{:?}", read.mistakes);
        let mut t = toml_edit::Table::new();
        t.insert("keys", toml_edit::value("SUPER + N"));
        t.insert("name", toml_edit::value("Notes"));
        t.insert("command", toml_edit::value("zeditor"));
        let out = edited_entry(text, "shortcuts", "keys", "SUPER + N", Some(t)).unwrap();
        for k in ["SUPER + T", "SUPER + B", "SUPER + E", "SUPER + N"] {
            assert!(out.contains(k), "{k} kept:\n{out}");
        }
        assert!(
            out.contains("# mine") && out.contains("# the typo"),
            "{out}"
        );
        // `change_entry` refuses it: typed, the list still holds the typo, so the new one would
        // not take effect (and is not written).
        let typed = super::parse::parse("config.toml", &out, None).unwrap();
        assert!(typed.config.shortcuts.is_empty());
        assert!(typed.mistakes[0].contains("line"), "{:?}", typed.mistakes);
        // Taking one out takes only it.
        let out = edited_entry(&out, "shortcuts", "keys", "SUPER + E", None).unwrap();
        assert!(
            !out.contains("SUPER + E") && out.contains("SUPER + B"),
            "{out}"
        );
    }

    /// A snippet saved under another's name is refused, the file as it was (critique of
    /// 2026-12-14: saving "email" replaced the "email" there); a rename is one edit in place,
    /// and one onto a taken name leaves the old entry whole; an edit keeping its name saves.
    #[test]
    fn a_named_entry_never_overwrites_another() {
        let text = "[[snippets]]\nname = \"email\"\ntext = \"me@example.org\"\n\n\
            # the sign-off\n[[snippets]]\nname = \"sig\"\ntext = \"Cheers\"\n";
        let snippet = |name: &str, body: &str| {
            let mut t = toml_edit::Table::new();
            t.insert("name", toml_edit::value(name));
            t.insert("text", toml_edit::value(body));
            t
        };
        let taken = "A snippet named \u{201c}email\u{201d} already exists";
        let new = named_entry(
            text,
            "snippets",
            "name",
            None,
            "email",
            snippet("email", "x"),
            taken,
        );
        assert_eq!(new, Err(Refused::Taken(taken.into())));
        // Renamed onto a taken name: refused; the entry renamed is untouched.
        let onto = named_entry(
            text,
            "snippets",
            "name",
            Some("sig"),
            "email",
            snippet("email", "Cheers"),
            taken,
        );
        assert_eq!(onto, Err(Refused::Taken(taken.into())));
        // Renamed to a free name: one edit, in its place, its comment kept, nothing doubled.
        let out = named_entry(
            text,
            "snippets",
            "name",
            Some("sig"),
            "thanks",
            snippet("thanks", "Cheers"),
            taken,
        )
        .unwrap();
        assert!(!out.contains("\"sig\""), "{out}");
        assert!(
            out.contains("# the sign-off\n[[snippets]]\nname = \"thanks\""),
            "{out}"
        );
        assert!(out.contains("me@example.org"), "{out}");
        // Its own name kept: an edit.
        let out = named_entry(
            text,
            "snippets",
            "name",
            Some("email"),
            "email",
            snippet("email", "new@example.org"),
            taken,
        )
        .unwrap();
        assert!(
            out.contains("new@example.org") && out.contains("Cheers"),
            "{out}"
        );
        assert_eq!(out.matches("[[snippets]]").count(), 2, "{out}");
        // Inline lists are read for the name too.
        let inline = "quicklinks = [{ key = \"gh\", url = \"https://github.com\" }]\n";
        let mut q = toml_edit::Table::new();
        q.insert("key", toml_edit::value("gh"));
        assert!(matches!(
            named_entry(inline, "quicklinks", "key", None, "gh", q, "taken"),
            Err(Refused::Taken(_))
        ));
    }

    /// A rule changed in place keeps its place and the comment over it; a rule written inline
    /// is changed inline; a key that is no list of tables is refused, never overwritten.
    #[test]
    fn one_entry_changes_in_place() {
        let text = "[[window_rules]]\nclass = \"kitty\"\nfloat = true\n\n\
            # the browser\n[[window_rules]]\nclass = \"firefox\"\nworkspace = 2\n";
        let mut r = toml_edit::Table::new();
        r.insert("class", toml_edit::value("firefox"));
        r.insert("workspace", toml_edit::value(3));
        let out = edited_entry(text, "window_rules", "class", "firefox", Some(r)).unwrap();
        assert!(out.contains("# the browser"), "{out}");
        assert!(
            out.contains("workspace = 3") && out.contains("\"kitty\""),
            "{out}"
        );
        assert!(
            out.find("kitty") < out.find("firefox"),
            "its place kept: {out}"
        );
        let inline = "devices = [{ name = \"mouse\", sensitivity = 0.2 }, { name = \"pad\" }]\n";
        let mut d = toml_edit::Table::new();
        d.insert("name", toml_edit::value("pad"));
        d.insert("sensitivity", toml_edit::value(-0.5));
        let out = edited_entry(inline, "devices", "name", "pad", Some(d)).unwrap();
        assert!(out.contains("\"mouse\"") && out.contains("-0.5"), "{out}");
        assert!(edited_entry("devices = 3\n", "devices", "name", "pad", None).is_err());
    }

    #[test]
    fn accent_and_quiet_hours_are_checked_with_their_line() {
        let c = parse("accent = \"#4c8df6\"\nquiet_from = \"22:00\"\nquiet_to = \"\"\n").unwrap();
        assert_eq!(c.accent.as_deref(), Some("#4c8df6"));
        assert_eq!(c.quiet_from.as_deref(), Some("22:00"));
        assert_eq!(c.quiet_to, None);
        assert!(parse("accent = \"wallpaper:2\"\n").is_ok());
        for bad in ["\"#fff\"", "\"teal\"", "\"wallpaper:x\""] {
            let e = parse(&format!("weather_city = \"x\"\naccent = {bad}\n")).unwrap_err();
            assert!(e.starts_with("config.toml, line 2:"), "{e}");
        }
        let e = parse("quiet_from = \"22.00\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 1:"), "{e}");
    }

    #[test]
    fn a_placeholder_written_wrong_is_said_with_its_line() {
        let c = parse("[[snippets]]\nname = \"sig\"\ntext = \"Hi {argument name=who}\"\n").unwrap();
        assert!(c.snippets[0].text.takes_argument());
        let e =
            parse("[[snippets]]\nname = \"d\"\ntext = \"{date offset=\\\"2x\\\"}\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 3:"), "{e}");
    }

    #[test]
    fn links_are_read_and_a_cursor_in_one_is_a_mistake() {
        let c = parse(
            "[[quicklinks]]\nkey = \"gh\"\nname = \"GitHub\"\nurl = \"https://github.com/search?q={query}\"\n",
        )
        .unwrap();
        assert_eq!(c.quicklinks[0].key, "gh");
        assert!(c.quicklinks[0].url.takes_argument());
        let e = parse("[[quicklinks]]\nname = \"x\"\nurl = \"https://x/{cursor}\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 3:"), "{e}");
    }

    #[test]
    fn the_launchers_always_offered_rows_are_named() {
        use super::Fallback::{Files, Run, Web};
        assert_eq!(Config::default().command.fallbacks, [Run, Web]);
        let c = parse("[launcher]\nfallbacks = [\"web\", \"run\", \"files\"]\n").unwrap();
        assert_eq!(c.command.fallbacks, [Web, Run, Files]);
        let c = parse("[command]\nfallbacks = [\"web\"]\n").unwrap();
        assert_eq!(c.command.fallbacks, [Web]);
        assert!(parse("[launcher]\nfallbacks = []\n").is_ok());
        let e = parse("[launcher]\nfallbacks = [\"google\"]\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 2:"), "{e}");
    }

    #[test]
    fn the_hyprland_tables_are_typed_and_named_with_their_line() {
        let c = parse(concat!(
            "[hyprland.input]\nrepeat_rate = 40\n",
            "[[shortcuts]]\nkeys = \"SUPER + T\"\ncommand = \"kitty\"\n",
            "[[window_rules]]\nclass = \"org.gnome.Calculator\"\nfloat = true\nsize = \"medium\"\n",
            "[[devices]]\nname = \"mouse\"\nsensitivity = -1\n",
        ))
        .unwrap();
        assert_eq!(c.hyprland["input"]["repeat_rate"].as_integer(), Some(40));
        assert_eq!(c.shortcuts[0].keys, "SUPER + T");
        assert_eq!(c.shortcuts[0].name, "");
        assert_eq!(c.window_rules[0].size.as_deref(), Some("medium"));
        assert!(!c.window_rules[0].center);
        assert_eq!(c.devices[0].sensitivity, -1.0);
        // A rule with no class, a size that is none, a shortcut with no command: each a
        // mistake with its line, where each was dropped or ignored without a word.
        let e = parse("[[window_rules]]\nfloat = true\n").unwrap_err();
        assert!(
            e.starts_with("config.toml, line 1:") && e.contains("class"),
            "{e}"
        );
        let e = parse("[[window_rules]]\nclass = \"x\"\nsize = \"huge\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 3:"), "{e}");
        let e = parse("[[shortcuts]]\nkeys = \"SUPER + T\"\n").unwrap_err();
        assert!(e.contains("command"), "{e}");
    }

    #[test]
    fn plugin_settings_are_open_but_enabled_is_typed() {
        let c = parse("[plugins.disk]\nenabled = false\npath = \"/\"\n[plugins.clock]\n").unwrap();
        assert!(!c.plugins["disk"].enabled);
        assert_eq!(c.plugins["disk"].settings["path"].as_str(), Some("/"));
        assert!(!c.plugins["disk"].settings.contains_key("enabled"));
        assert!(c.plugins["clock"].enabled);
        let e = parse("[plugins.disk]\n\nenabled = \"no\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 3:"), "{e}");
    }

    #[test]
    fn the_schema_describes_every_key_open_at_the_top_closed_inside() {
        let s = schema();
        let at = |p: &str| s.pointer(p).unwrap_or_else(|| panic!("{p} in {s:#}"));
        assert_eq!(at("/$schema"), "http://json-schema.org/draft-07/schema#");
        // Unknown top-level keys stay accepted, as reading them does.
        assert!(s.get("additionalProperties").is_none_or(|v| v != false));
        // Known tables are closed, and say what they are, with their defaults.
        assert_eq!(
            at("/properties/bar/allOf/0/$ref"),
            "#/definitions/BarConfig"
        );
        assert_eq!(at("/definitions/BarConfig/additionalProperties"), false);
        assert!(
            at("/definitions/BarConfig/description")
                .as_str()
                .unwrap()
                .contains("[bar]")
        );
        assert_eq!(at("/properties/bar/default/style"), "full");
        assert_eq!(at("/properties/workspaces/default"), 5);
        // The open tables.
        assert_ne!(at("/properties/hyprland/additionalProperties"), false);
        assert_eq!(at("/definitions/PluginSettings/additionalProperties"), true);
        assert_eq!(
            at("/definitions/WindowRule/required"),
            &serde_json::json!(["class"])
        );
        // Every key of the typed config is in it, and every key in it has its words.
        let keys = at("/properties").as_object().unwrap();
        for k in serde_json::to_value(Config::default())
            .unwrap()
            .as_object()
            .unwrap()
            .keys()
        {
            assert!(keys.contains_key(k), "{k} is not in the schema");
        }
        let tables = std::iter::once(("Config", &s)).chain(
            at("/definitions")
                .as_object()
                .unwrap()
                .iter()
                .map(|(n, d)| (n.as_str(), d)),
        );
        for (name, t) in tables {
            for (k, v) in t["properties"].as_object().into_iter().flatten() {
                assert!(v.get("description").is_some(), "{name}.{k} has no words");
            }
        }
    }

    #[test]
    fn a_file_settings_makes_names_its_schema_and_one_there_is_never_given_one() {
        let dir = std::env::temp_dir().join(format!("kestrel-schema-line-{}", std::process::id()));
        let p = dir.join("config.toml");
        change_file(&p, &[], "workspaces", toml_edit::value(4)).unwrap();
        let made = std::fs::read_to_string(&p).unwrap();
        assert!(
            made.starts_with(&format!("#:schema {SCHEMA_PATH}\n")),
            "{made}"
        );
        assert_eq!(parse(&made).unwrap().workspaces, 4);
        change_file(&p, &[], "workspaces", toml_edit::value(3)).unwrap();
        let again = std::fs::read_to_string(&p).unwrap();
        assert_eq!(again.matches("#:schema").count(), 1, "{again}");
        std::fs::write(&p, "workspaces = 2\n").unwrap();
        change_file(&p, &[], "workspaces", toml_edit::value(3)).unwrap();
        assert_eq!(std::fs::read_to_string(&p).unwrap(), "workspaces = 3\n");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn check_says_every_mistake_and_every_unknown_key() {
        let (mistakes, unknown) = check(
            "my.toml",
            "workspaces = \"five\"\nfuture = 1\n[bar]\nstyle = \"pils\"\nshiny = 2\n",
        );
        assert_eq!(mistakes.len(), 2, "{mistakes:?}");
        assert!(mistakes[0].starts_with("my.toml, line 1:"), "{mistakes:?}");
        assert!(mistakes[1].starts_with("my.toml, line 4:"), "{mistakes:?}");
        assert_eq!(unknown, ["future", "bar.shiny"]);
        let (mistakes, _) = check("my.toml", "[bar\n");
        assert_eq!(mistakes.len(), 1);
        assert!(check("my.toml", "workspaces = 3\n").0.is_empty());
    }

    #[test]
    fn unknown_keys_are_accepted() {
        let c = parse("[idle]\nlok = 300\n[plugins.disk]\nenabled = false\n").unwrap();
        assert_eq!(c.idle, IdleConfig::default());
    }

    /// A screen named in `[bar.screens]` has the sections it gives and the others' for the
    /// rest; every other screen has the bar's own; `contains` sees every screen's.
    #[test]
    fn a_screen_has_its_own_sections() {
        let c = parse(
            "[bar]\nleft = [\"workspaces\"]\ncenter = [\"island\"]\nright = [\"power\"]\n\
             [bar.screens.\"DP-1\"]\nright = [\"battery\", \"power\"]\nleft = []\n",
        )
        .unwrap();
        let s = |v: &[&str]| v.iter().map(|x| (*x).to_string()).collect::<Vec<_>>();
        assert_eq!(
            c.bar.sections("DP-1"),
            [
                &s(&[])[..],
                &s(&["island"])[..],
                &s(&["battery", "power"])[..]
            ]
        );
        assert_eq!(
            c.bar.sections("HDMI-A-1"),
            [
                &s(&["workspaces"])[..],
                &s(&["island"])[..],
                &s(&["power"])[..]
            ]
        );
        assert!(c.bar.contains("battery"));
    }

    /// One reach for the volume, 100 to 150 %, whatever `max` says.
    #[test]
    fn the_volume_reaches_100_to_150() {
        let top = |max| {
            SoundConfig {
                max,
                ..SoundConfig::default()
            }
            .top()
        };
        assert_eq!(top(300), 1.5);
        assert_eq!(top(50), 1.0);
        assert_eq!(top(120), 1.2);
    }

    #[test]
    fn an_empty_file_is_the_defaults() {
        assert_eq!(parse("").unwrap(), Config::default());
        assert_eq!(parse("# only a comment\n").unwrap(), Config::default());
    }

    #[test]
    fn a_partial_table_keeps_the_other_defaults() {
        let c = parse("[bar]\nleft = [\"media\"]\n[sound]\nstep = 5\n").unwrap();
        assert_eq!(c.bar.left, ["media"]);
        assert_eq!(c.bar.right, BarConfig::default().right);
        assert_eq!(c.sound.step, 5);
        assert_eq!(c.sound.max, SoundConfig::default().max);
        assert_eq!(c.workspaces, 5);
    }

    #[test]
    fn unknown_keys_are_ignored() {
        let c = parse("future_option = true\n[bar]\nshiny = 3\nstyle = \"bubbles\"\n").unwrap();
        assert_eq!(c.bar.style, BarStyle::Bubbles);
    }

    #[test]
    fn a_wrong_value_names_its_line() {
        let e = parse("workspaces = 3\n\n[bar]\nstyle = \"pils\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 4:"), "{e}");
        assert!(e.contains("pils"), "{e}");
    }

    #[test]
    fn an_error_at_the_start_of_a_line_names_that_line() {
        // The error's span starts at the line's first character.
        let e = parse("workspaces = 3\ntheme_apps = true\n= 5\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 3:"), "{e}");
        let e = parse("[bar]\n[bar]\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 2:"), "{e}");
    }

    #[test]
    fn a_wrong_type_is_an_error_not_a_default() {
        let e = parse("workspaces = \"five\"\n").unwrap_err();
        assert!(e.starts_with("config.toml, line 1:"), "{e}");
    }

    #[test]
    fn glass_reads_as_frosted() {
        assert_eq!(
            parse("material = \"glass\"").unwrap().material,
            Material::Frosted
        );
        assert_eq!(
            parse("material = \"frosted\"").unwrap().material,
            Material::Frosted
        );
    }

    #[test]
    fn a_mistake_after_a_migrated_part_names_its_own_line() {
        // [motion] goes and the status list grows before the file is typed; the lines said
        // are still the file's own.
        let e = parse("[motion]\nspeed = 2.0\n\n[bar]\nright = [\"status\"]\nstyle = \"pils\"\n")
            .unwrap_err();
        assert!(e.starts_with("config.toml, line 6:"), "{e}");
    }

    #[test]
    fn settings_writes_the_file_in_todays_terms() {
        let after = edited(
            "material = \"glass\"\n\n[motion]\nreduce = true\n\n[bar]\nright = [\"status\"]\n",
            &[],
            "workspaces",
            toml_edit::value(3),
        )
        .unwrap();
        assert_eq!(
            after,
            "material = \"frosted\"\nworkspaces = 3\n\n[bar]\nright = [\"network\", \"bluetooth\", \"volume\", \"battery\"]\n"
        );
    }

    #[test]
    fn an_old_layout_is_read_in_todays_terms() {
        let c = parse("[bar]\nright = [\"status\", \"power\"]\n").unwrap();
        assert!(!c.bar.contains("status"));
        // The old button's bell goes beside the island (the centre's default, which holds it).
        assert!(c.bar.contains("network") && !c.bar.contains("notifications"));
        assert_eq!(c.bar.right.last().map(String::as_str), Some("power"));
    }

    #[test]
    fn module_and_notification_tables_are_read() {
        let c = parse(
            "[modules.clock]\nmiddle = \"kitty\"\n[notifications]\nmuted = [\"Discord\"]\nbanner = 8\n",
        )
        .unwrap();
        assert_eq!(c.modules["clock"].middle.as_deref(), Some("kitty"));
        assert_eq!(c.notifications.muted, ["Discord"]);
        assert_eq!(c.notifications.banner, 8);
        assert!(c.notifications.sound, "unset keys keep their default");
    }

    #[test]
    fn an_edit_keeps_comments_and_other_keys() {
        let before =
            "# my config\nworkspaces = 3 # three\n\n[bar]\n# the left side\nleft = [\"app\"]\n";
        let after = edited(before, &[], "theme_apps", toml_edit::value(false)).unwrap();
        assert!(after.contains("# my config"));
        assert!(after.contains("workspaces = 3 # three"));
        assert!(after.contains("# the left side"));
        // The changed key's own comments stay too.
        let own = edited(before, &[], "workspaces", toml_edit::value(6)).unwrap();
        assert!(
            own.starts_with("# my config\nworkspaces = 6 # three\n"),
            "{own}"
        );
        let c = parse(&after).unwrap();
        assert!(!c.theme_apps);
        assert_eq!(c.workspaces, 3);
        assert_eq!(c.bar.left, ["app"]);
    }

    #[test]
    fn a_key_set_to_its_default_goes_and_so_does_its_table_left_empty() {
        assert_eq!(
            edited("workspaces = 3\n", &[], "workspaces", toml_edit::value(5)).unwrap(),
            ""
        );
        assert_eq!(
            edited(
                "[sound]\nstep = 5\n",
                &["sound"],
                "step",
                toml_edit::value(2)
            )
            .unwrap(),
            ""
        );
        // Written another way, still the default: 4 is 4.0, "" is an unset time.
        let after = edited(
            "[frame]\nradius = 9\n",
            &["frame"],
            "thickness",
            toml_edit::value(4),
        )
        .unwrap();
        assert_eq!(after, "[frame]\nradius = 9\n");
        assert_eq!(
            edited("", &[], "quiet_from", toml_edit::value("")).unwrap(),
            ""
        );
        // A plugin left on with nothing else set: nothing to say.
        assert_eq!(
            edited(
                "[plugins.disk]\nenabled = false\n",
                &["plugins", "disk"],
                "enabled",
                toml_edit::value(true)
            )
            .unwrap(),
            ""
        );
        // Not the default: kept; Hyprland's options are Hyprland's, always kept.
        assert_eq!(
            edited("", &["sound"], "step", toml_edit::value(3)).unwrap(),
            "[sound]\nstep = 3\n"
        );
        assert_eq!(
            edited(
                "",
                &["hyprland", "input"],
                "repeat_rate",
                toml_edit::value(25)
            )
            .unwrap(),
            "[hyprland.input]\nrepeat_rate = 25\n"
        );
    }

    #[test]
    fn a_write_takes_the_empty_tables_with_it_but_not_a_commented_one() {
        let before = concat!(
            "workspaces = 4\n\n",
            "[modules]\n\n[modules.media]\n\n[modules.clock]\n\n",
            "# kept for later\n[modules.tray]\n\n",
            "[power]\non_battery = \"performance\"\n",
        );
        let after = edited(before, &[], "theme_apps", toml_edit::value(false)).unwrap();
        assert!(
            !after.contains("[modules.media]") && !after.contains("[modules.clock]"),
            "{after}"
        );
        assert!(
            after.contains("# kept for later\n[modules.tray]"),
            "{after}"
        );
        assert!(
            after.contains("[power]\non_battery = \"performance\""),
            "{after}"
        );
        assert_eq!(parse(&after).unwrap().workspaces, 4);
        // A mouse action taken away leaves no table behind.
        let after = edited(
            "[modules.clock]\nright = \"kitty\"\n",
            &["modules", "clock"],
            "right",
            toml_edit::Item::None,
        )
        .unwrap();
        assert_eq!(after, "");
    }

    #[test]
    fn an_edit_replaces_a_value_in_place() {
        let before = "[sound]\nstep = 2\nmax = 150\n";
        let after = edited(before, &["sound"], "step", toml_edit::value(5)).unwrap();
        assert_eq!(after, "[sound]\nstep = 5\nmax = 150\n");
    }

    #[test]
    fn an_edit_makes_the_tables_it_needs() {
        let after = edited("", &["plugins", "disk"], "enabled", toml_edit::value(false)).unwrap();
        let t: toml::Table = after.parse().unwrap();
        assert_eq!(t["plugins"]["disk"]["enabled"].as_bool(), Some(false));
    }

    #[test]
    fn an_edit_of_none_removes_the_key() {
        let after = edited(
            "cursor_size = 32\nworkspaces = 4\n",
            &[],
            "cursor_size",
            toml_edit::Item::None,
        )
        .unwrap();
        assert!(!after.contains("cursor_size"), "{after}");
        assert_eq!(parse(&after).unwrap().workspaces, 4);
    }

    #[test]
    fn an_edit_never_rewrites_a_broken_file() {
        assert!(edited("[bar\nleft = 1", &[], "workspaces", toml_edit::value(3)).is_err());
        // A table in the way that is a value: nothing is changed.
        assert!(edited("bar = 3\n", &["bar"], "left", toml_edit::value(1)).is_err());
    }

    #[test]
    fn a_bar_list_round_trips() {
        let ids = ["clock".to_string(), "media".to_string()];
        let after = edited("", &["bar"], "center", list(&ids)).unwrap();
        assert_eq!(parse(&after).unwrap().bar.center, ids);
        let after = edited(&after, &["bar"], "center", list(&[])).unwrap();
        assert!(parse(&after).unwrap().bar.center.is_empty());
    }

    #[test]
    fn groups_and_membership() {
        let b = BarConfig::default();
        assert_eq!(b.group_of("volume"), Some(0));
        assert_eq!(b.group_of("workspaces"), None);
        assert!(b.contains("workspaces") && b.contains("island") && b.contains("power"));
        assert!(
            !b.contains("tray"),
            "a group member that is not in the bar is not in it"
        );
    }

    #[test]
    fn temperatures_and_alert_volume() {
        let s = SoundConfig {
            alerts: 250,
            ..SoundConfig::default()
        };
        assert_eq!(s.alert_volume(), 1.0);
        assert!((SoundConfig::default().alert_volume() - 0.7).abs() < 1e-6);
    }

    #[test]
    fn only_a_leading_tilde_slash_is_home() {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap();
        assert_eq!(expand("~/Pictures"), home.join("Pictures"));
        assert_eq!(expand("/srv/x"), PathBuf::from("/srv/x"));
        assert_eq!(expand("~other/x"), PathBuf::from("~other/x"));
        assert_eq!(expand("a/~/b"), PathBuf::from("a/~/b"));
    }

    #[test]
    fn tests_never_see_his_folders() {
        let tmp = std::env::temp_dir();
        assert!(path().starts_with(&tmp));
        assert!(state_dir().starts_with(&tmp));
    }
}
