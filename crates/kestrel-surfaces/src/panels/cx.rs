//! What a panel may see of the shell: a read-only context (`Cx`), handed to every panel with
//! its own state. A panel changes nothing but its own state; anything else it wants (close,
//! open another panel, change a setting the shell holds) it asks for with a message, which
//! the shell carries out in one place (docs/ARCHITECTURE.md, "Panels are components").
//!
//! `split` hands out a panel's state and the context together: the borrow checker sees two
//! separate parts of the shell, so a panel cannot reach the shell or another panel's state.

use crate::config::Config;
use crate::services::{
    airpods, audio, bluetooth, hyprland, meters, mpris, network, power, tray, vpn, web,
};
use crate::theme::Scheme;

/// A network or device being connected or disconnected right now (a network's name, a
/// device's path), whether it should end up connected, and since when: shown as in progress
/// until the system says it is so, or for at most `Connecting::LIMIT`. The shell's, not a
/// panel's: the control centre, Settings and the AirPods panel all show it.
#[derive(Clone, Debug)]
pub struct Connecting {
    key: String,
    want: bool,
    since: std::time::Instant,
}

impl Connecting {
    const LIMIT: std::time::Duration = std::time::Duration::from_secs(25);

    pub fn new(key: impl Into<String>, want: bool) -> Self {
        Self {
            key: key.into(),
            want,
            since: std::time::Instant::now(),
        }
    }

    /// Whether this is about `key`.
    pub fn is(&self, key: &str) -> bool {
        self.key == key
    }

    /// Whether `key` is still on its way (and to connected or not), by the system's state.
    pub fn in_progress(
        &self,
        key: &str,
        bt: &bluetooth::State,
        net: &network::State,
    ) -> Option<bool> {
        if self.key != key || self.since.elapsed() > Self::LIMIT {
            return None;
        }
        let done = if let Some(d) = bt.devices.iter().find(|d| d.path == self.key) {
            d.connected == self.want
        } else {
            // A network: connected to it (or, when leaving, to nothing).
            let on = net.ssid.as_deref() == Some(self.key.as_str()) && !net.connecting;
            on == self.want
        };
        (!done).then_some(self.want)
    }
}

/// The shell, read-only, as panels see it.
#[derive(Clone, Copy)]
pub struct Cx<'a> {
    pub scheme: Scheme,
    /// The wallpaper's colours (its accent choices).
    pub seed: crate::theme::Seed,
    pub config: &'a Config,
    pub hypr: &'a hyprland::State,
    pub audio: &'a audio::State,
    pub bt: &'a bluetooth::State,
    pub net: &'a network::State,
    pub connecting: Option<&'a Connecting>,
    /// The last device that could not be connected or paired, and why.
    pub device_error: Option<&'a (String, String)>,
    pub media: &'a mpris::State,
    /// Players whose track length is not to be trusted (no progress bar for them).
    pub length_unreliable: &'a std::collections::HashSet<String>,
    pub weather: Option<&'a web::Weather>,
    pub tray: &'a tray::State,
    pub pods: Option<&'a airpods::Pods>,
    /// The apps using a camera now.
    pub camera_apps: &'a [String],
    /// The apps the screen is shared with.
    pub screen_apps: &'a [String],
    /// How long each app was in front (Settings › Screen time).
    pub screentime: &'a crate::screentime::Tracker,
    /// What used the camera, microphone or screen lately: (device, app, when).
    pub privacy_recent: &'a [(crate::ui::Icon, String, std::time::Instant)],
    /// The notifications, oldest first.
    pub notifications: &'a [crate::services::notifications::Notification],
    /// The size of the screen the open panel is on.
    pub screen: Option<kestrel_runtime::Size>,
    pub power: &'a power::State,
    pub vpn: &'a vpn::State,
    /// EasyEffects while it runs; whether it is installed at all (its tile shows then).
    pub effects: Option<&'a crate::services::easyeffects::State>,
    pub effects_installed: bool,
    /// Sound levels as heard now (output and input).
    pub meters: &'a meters::Meters,
    /// The quick toggles.
    pub dnd: bool,
    pub night_light: bool,
    pub caffeine: bool,
    pub game_mode: bool,
    /// What the brightness slider sets.
    pub light: Light,
    /// The device being paired (its path).
    pub pairing: Option<&'a str>,
    /// A network whose last join failed, and why.
    pub net_error: Option<&'a (String, String)>,
    /// Clipboard entries queued to paste (their place shown on their rows).
    pub paste_stack: &'a crate::paste::Stack,
    /// Where the last jump kestrel made left from (`App::jumped`): the Command surface's
    /// "Back to" row.
    pub back: Option<&'a crate::panels::cx::Back>,
    /// The coding agents' sessions (the selection is sent to one).
    pub agents: &'a [crate::services::agents::Session],
    /// Why nothing may be sent to an agent now (`App::agents_refused`: locked, or shared).
    pub agents_refused: Option<&'static str>,
    /// The screen frame in effect (`App::frame`: game mode takes it away).
    pub frame: crate::config::Frame,
    /// The system's readings (the system pop-up's, the bar's slowdowns).
    pub system: &'a crate::services::system::State,
    /// The shortcuts strip shows the keys pressed (`[look]`'s, the capture's options).
    pub keys_on: bool,
}

/// What the brightness slider sets, and its level (0 to 1).
#[derive(Clone, Copy, Debug)]
pub enum Light {
    /// The laptop panel's backlight, while that screen is on.
    Backlight(f32),
    /// An external monitor that answers DDC/CI: its own backlight.
    Monitor(f32),
    /// Neither: the picture is dimmed instead (night light's tool).
    Dim(f32),
}

impl<'a> Cx<'a> {
    /// The same, in other colours (Settings' window draws solid).
    pub fn with_scheme(&self, scheme: Scheme) -> Cx<'a> {
        Cx { scheme, ..*self }
    }

    /// Whether `key` (a network's name or a device's path) is being connected (Some(true)) or
    /// disconnected (Some(false)).
    pub fn in_progress(&self, key: &str) -> Option<bool> {
        self.connecting?.in_progress(key, self.bt, self.net)
    }

    /// The reason the last join of `ssid` failed, if it did.
    pub fn net_error(&self, ssid: &str) -> Option<&str> {
        self.net_error
            .filter(|(k, _)| k == ssid)
            .map(|(_, e)| e.as_str())
    }

    /// How far the output's volume may go (1.5 = 150 %): `[sound] max`, 100 to 150 %
    /// (`SoundConfig::top`, the keys' reach too).
    pub fn boost_top(&self) -> f32 {
        self.config.sound.top()
    }

    /// Airplane mode, as the radios are: Wi-Fi off (NetworkManager's, which follows rfkill)
    /// and Bluetooth off (BlueZ's), whoever turned them off; never kestrel's memory of it.
    pub fn airplane(&self) -> bool {
        !self.net.wifi_enabled && !self.bt.powered
    }
}

/// Where a jump left from: the window focused before it, and the window it landed on once
/// Hyprland says so (`Back::follow`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Back {
    pub before: String,
    pub landed: Option<String>,
}

/// The window the Command surface's "Back to" row offers: only after a jump kestrel made, while
/// the window it left is open and not the one in front.
pub fn after_jump<'a>(
    back: Option<&Back>,
    hypr: &'a crate::services::hyprland::State,
) -> Option<&'a crate::services::hyprland::Window> {
    let b = back?;
    hypr.windows
        .iter()
        .find(|w| w.address == b.before && w.address != hypr.window_address)
}

impl Back {
    /// A jump made from window `focused` (none when no window had the focus).
    pub fn jumped(focused: &str) -> Option<Back> {
        (!focused.is_empty()).then(|| Back {
            before: focused.to_string(),
            landed: None,
        })
    }

    /// After every Hyprland state, with window `focused` focused: the jump landed on the first
    /// window focused after it other than the one it left; once the focus leaves that window
    /// (another window, or none), the way back is gone.
    pub fn follow(back: &mut Option<Back>, focused: &str) {
        let Some(b) = back.as_mut() else {
            return;
        };
        match &b.landed {
            None if !focused.is_empty() && focused != b.before => {
                b.landed = Some(focused.to_string());
            }
            Some(landed) if landed != focused => *back = None,
            _ => {}
        }
    }

    /// Whether window `focused` is the one this jump landed on (`agent next` pressed there
    /// goes back instead of to the next agent).
    pub fn went_back_from(&self, focused: &str) -> bool {
        !focused.is_empty() && self.landed.as_deref() == Some(focused)
    }
}
