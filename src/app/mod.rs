//! The application: per-monitor surfaces, shared state, and the message loop.

use crate::config::{self, Config};
use crate::panels::{self, PanelKind};
use crate::services::{
    self, audio, bluetooth, hyprland, mpris, network, notifications, power, toggles, tray, vpn,
};
use crate::shell;
use crate::theme::{Scheme, Seed, tok};
use crate::ui::Icon;
use crate::ui::shape::Edge;
use kestrel_runtime::task::{
    InputRegionRect, destroy_layer_surface, new_layer_surface, set_exclusive_zone,
    set_input_region, set_keyboard_interactivity, set_margin, set_size,
};
use kestrel_runtime::{
    Anchor, KeyboardInteractivity, Layer, LayerShellSettings, OutputEvent, OutputId, Subscription,
    SurfaceId, Task,
};
use kestrel_runtime::{Rectangle, Size};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

mod alerts;
mod bar_keys;
mod capture;
mod change;
mod clocks;
pub(crate) mod commands;
mod dispatch;
mod frames;
mod listen;
pub(crate) mod live;
mod panel_flow;
mod power_source;
mod reload;
mod surfaces;
mod system;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod wallpaper;
#[allow(unused_imports)]
use alerts::*;
pub use change::Change;
#[allow(unused_imports)]
pub(crate) use commands::*;
#[allow(unused_imports)]
use dispatch::*;
#[allow(unused_imports)]
use frames::*;
#[allow(unused_imports)]
pub(crate) use listen::*;
#[allow(unused_imports)]
use panel_flow::*;
#[allow(unused_imports)]
use reload::*;
#[allow(unused_imports)]
use surfaces::*;
#[allow(unused_imports)]
use system::*;
#[allow(unused_imports)]
use wallpaper::*;

/// A panel surface's size and margins (top, right, bottom, left).
pub type PanelGeom = ((u32, u32), (i32, i32, i32, i32));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Wallpaper,
    /// The wallpaper before the one fading in over it (`WallpaperFade`): kept as it is, under
    /// the new one, until covered.
    WallpaperOld,
    Frame(Edge),
    Reserve,
    Bar,
    /// Panels, toasts and pop-ups (full output; input only where they are).
    Overlay,
    /// An open panel on its own surface, exactly its size (floating style): Hyprland animates
    /// it in and out with its blur, as macOS and Windows animate their layers.
    Panel,
}

pub struct Output {
    pub id: OutputId,
    info: kestrel_runtime::OutputInfo,
    pub name: String,
    pub size: Size,
    pub overlay: SurfaceId,
    surfaces: Vec<SurfaceId>,
    /// Space reservations: top, left, right, bottom. Their exclusive zones follow the frame
    /// in effect, so game mode and the pill style change them in place.
    reserves: Vec<SurfaceId>,
    /// Size, input region and keyboard mode last applied to the bar surface.
    plan: Option<Plan>,
    /// The bar's own surface, and whether it was last given the keyboard (`App::bar_keys`).
    pub bar: SurfaceId,
    bar_keyboard: bool,
    /// The island's content width, as the bar last laid it out (what the banner grows from).
    pub island_w: f32,
    /// The same at rest (no pop-up or flash in it): the room it keeps in the bar while one
    /// shows, so nothing beside it moves (`shell::core_bar`).
    pub island_rest: f32,
}

/// A panel hanging from the bar of one output.
pub struct Panel {
    pub kind: PanelKind,
    pub output: OutputId,
    pub open: bool,
    /// Its left edge and width on the screen.
    pub x: f32,
    pub w: f32,
    /// Its last known height (corrected when measured).
    pub h: f32,
    /// The button it was opened from (screen coordinates; empty when opened by a key): its
    /// card grows out of it and shrinks back into it.
    pub from: Rectangle,
}

#[derive(Clone, Debug, PartialEq)]
struct Plan {
    region: Option<Vec<(i32, i32, i32, i32)>>,
    keyboard: u8,
}

/// A notification shown briefly under the bar.
pub struct Toast {
    pub id: u32,
    pub until: Instant,
    /// How long it shows (its time starts again in full after the pointer leaves it).
    pub secs: Duration,
}

/// On-screen display for a level change.
#[derive(Clone, Debug)]
pub struct Osd {
    pub icon: Icon,
    /// The sound output's level: read live from the sound server, and it grows into its card
    /// with the outputs. Said, not guessed from the icon (a headphones icon made it not a
    /// volume: no card, a recording 2026-11-24).
    pub volume: bool,
    pub value: f32,
    /// A state instead of a level (e.g. "Caps Lock on").
    pub text: Option<String>,
    /// A second line under the text (e.g. "Connected · 80%").
    pub sub: Option<String>,
    pub until: Instant,
    /// What a click on it in the island does (opens where the level is set, say).
    pub action: Option<Message>,
}

/// What a pop-up or flash is about, so each kind can be turned off (Settings › Notifications,
/// `[notifications] pop_ups_off`). A reply to something just done (a capture that failed, the
/// countdown) always shows.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopUp {
    /// Volume, brightness, the microphone.
    Levels,
    /// Caps and Num Lock, the keyboard layout and backlight.
    Keyboard,
    /// Bluetooth devices connecting and leaving, AirPods' charge.
    Devices,
    /// Sound moving to another output.
    Output,
    /// The charger plugged in or out.
    Power,
    /// Something copied, a screenshot.
    Copied,
    /// A recording started or saved.
    Recording,
    /// Do not disturb, airplane mode, Caffeine or the power mode changed from a key or from
    /// outside kestrel.
    Modes,
    /// A new song playing.
    Music,
    Reply,
}

impl PopUp {
    /// The kinds Settings lists: id (in the config) and name.
    pub const CHOICES: [(PopUp, &'static str, &'static str); 9] = [
        (PopUp::Levels, "levels", "Volume and brightness"),
        (PopUp::Keyboard, "keyboard", "Keyboard"),
        (PopUp::Devices, "devices", "Devices"),
        (PopUp::Output, "output", "Sound output"),
        (PopUp::Power, "power", "Charger"),
        (PopUp::Copied, "copied", "Copied and screenshots"),
        (PopUp::Recording, "recording", "Recording"),
        (
            PopUp::Modes,
            "modes",
            "Do not disturb, airplane mode and power mode",
        ),
        (PopUp::Music, "music", "New song"),
    ];

    pub fn id(self) -> &'static str {
        Self::CHOICES
            .iter()
            .find(|(k, ..)| *k == self)
            .map_or("reply", |(_, id, _)| id)
    }
}

/// A moment the island shows instead of its usual content (something was copied, a
/// screenshot taken), then springs back.
pub struct Flash {
    pub icon: Icon,
    pub title: String,
    pub detail: String,
    pub until: Instant,
    /// What a click on it does: open the screenshot or recording, open the clipboard, stop
    /// the recording.
    pub action: Option<Message>,
    /// What it grows into under the island while the pointer is on it.
    pub card: Option<FlashCard>,
}

/// kestrel's own last screenshot, until its copy is announced: when, where it was saved (if it
/// was), and its card's preview.
pub(crate) type ShotKept = (
    Instant,
    Option<std::path::PathBuf>,
    Option<crate::ui::Picture>,
);

/// A flash's expanded card (`shell::bar::expanded_core`).
#[derive(Clone, Debug)]
pub enum FlashCard {
    /// A screenshot: its picture and what can be done with it, through its entry in the
    /// notification list (`note`: Open, Copy, and Save unless it is saved).
    Shot {
        note: u32,
        file: String,
        saved: bool,
        preview: Option<crate::ui::Picture>,
    },
    /// Text copied: its first lines, and the clipboard's history a click away.
    Copied { text: String },
    /// A recording under way: its time, and Stop.
    Recording,
    /// A colour picked (`kestrel pick colour`): its swatch, and its other formats to copy.
    Colour {
        rgb: crate::panels::picker::colour::Rgb,
    },
}

/// In `panel_surface`'s keyboard byte: the surface was just made and not yet laid out.
const FRESH: u8 = 0x80;

pub const TOAST_WIDTH: f32 = 380.0;

/// A surface's input region: x, y, width, height.
pub(crate) type Region = (i32, i32, i32, i32);
pub const OSD_WIDTH: f32 = 248.0;
/// The shortcuts strip's width (the pill is centred in it, as wide as its keys).
pub const KEYS_WIDTH: f32 = 720.0;
/// The island's pop-up grown into its card (the volume's outputs, a screenshot).
pub const EXPANDED_WIDTH: f32 = 340.0;
/// The narrowest the island's pop-up card is (a "Copied" pill is far narrower).
pub const EXPANDED_MIN: f32 = 300.0;

pub struct Wallpaper {
    /// The screen-sized picture, premultiplied, as its surface shows it (`shell::wallpaper`).
    pub pixels: Arc<kestrel_scene::tiny_skia::Pixmap>,
}

/// What an update changed on screen, by kind of surface (Zed's GPUI marks a view changed with
/// `cx.notify()` and draws only those). Every update touches everything unless its handler
/// says less (`App::touched`), so no view can go stale by being forgotten; only frequent
/// messages that change one thing narrow it (the visualiser's 30 ticks a second rebuilt the
/// open Settings window each time: 84 % of 1.4 ms per tick, measured 2026-11-22). What the
/// updates of one turn touched adds up (`App::dirty`) until that turn's one `sync`.
///
/// What only one surface's own view state changed (the pointer over another button, a press,
/// the keyboard's place, a scroll) is not app state: that surface marks itself (`render::Bars`,
/// `Panels`, `Windows`) and its handler touches nothing here.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Touched(u8);

impl Touched {
    pub const NONE: Touched = Touched(0);
    /// The bars.
    pub const BARS: Touched = Touched(1);
    /// The cards: the open panel, the banner, the drop-down pop-up.
    pub const PANELS: Touched = Touched(2);
    /// Ordinary windows (Settings).
    pub const WINDOWS: Touched = Touched(4);
    /// The surfaces themselves: which exist, their sizes, input regions and keyboard, and the
    /// still surfaces (wallpaper, frame). Any update that touches a view touches these too
    /// (`App::update`); one that touches no view can still ask for them alone.
    pub const SURFACES: Touched = Touched(8);
    pub const ALL: Touched = Touched(15);

    pub fn has(self, t: Touched) -> bool {
        self.0 & t.0 != 0
    }
}

impl std::ops::BitOr for Touched {
    type Output = Touched;
    fn bitor(self, o: Touched) -> Touched {
        Touched(self.0 | o.0)
    }
}

pub struct App {
    /// The config in effect: the file's (`config_file`), plainer in game mode (`game_look`).
    pub config: Config,
    /// The config as the file has it (what Settings changes; game mode never writes it).
    pub config_file: Config,
    pub scheme: Scheme,
    /// The wallpaper's colour seed (the accent comes from it unless one is chosen).
    pub seed: crate::theme::Seed,
    pub outputs: Vec<Output>,
    roles: HashMap<SurfaceId, (OutputId, Role)>,
    /// Settings, an ordinary window (moved, tiled, closed like any app) while open.
    pub settings_window: Option<SurfaceId>,
    /// What is left of a volume scroll short of a whole notch (`commands::notches`).
    pub volume_scroll: f32,
    pub hypr: hyprland::State,
    pub now: chrono::DateTime<chrono::Local>,
    pub wallpaper: Option<Arc<Wallpaper>>,
    /// The still surfaces: wallpaper, frame, space reservations, click catcher (`render::Stills`).
    pub(crate) stills: crate::render::Stills,
    /// What to do once the open panel's surface is gone (a window to focus after the
    /// overview: `panels::action::Action::CloseThen`).
    pub(crate) after_close: Option<Message>,
    /// kestrel's own screenshot, just copied: when, and where it was saved (`copied` announces
    /// it as a screenshot, with that file).
    pub(crate) shot: Option<ShotKept>,
    /// A colour kestrel is copying: when, the colour and the text copied (`copied` announces
    /// that text as this colour).
    pub(crate) colour: Option<(Instant, crate::panels::picker::colour::Rgb, String)>,
    /// The first wallpaper is being read: its surface waits for it (no empty first frame, which
    /// cost a second full-screen buffer for good).
    pub wallpaper_pending: bool,
    /// Which wallpaper is up (counts each new picture; 0: none yet). The still surfaces are
    /// keyed by it, not by the picture in memory, which is let go once every screen shows it.
    pub wallpaper_id: u64,
    /// The picture was let go after every screen showed it (8 MB of RGBA, a second copy of
    /// what the surfaces already hold: the largest part of kestrel's heap, measured
    /// 2026-11-28). A screen that must be drawn again reads it back from its screen-sized
    /// cache file, off the UI thread (`Message::ReloadWallpaper`).
    pub wallpaper_released: bool,
    /// That read is under way.
    pub wallpaper_restoring: bool,
    /// A new wallpaper fading in over the old one.
    pub(crate) wallpaper_fade: Option<wallpaper::WallpaperFade>,
    /// The live wallpaper (a video or a shader): its clip, pause policy and still (`live`).
    pub(crate) live: live::State,
    /// The live wallpaper's surfaces, each on a thread of its own (`render::Lives`).
    pub(crate) lives: crate::render::Lives,
    /// The pop-up under the pointer: its ✕ shows and its time stands still.
    pub toast_hover: Option<u32>,
    /// The pointer is over the island: its pop-up or flash stays while it is.
    pub island_hover: bool,
    /// The pointer is over the island's expanded card.
    pub card_hover: bool,
    /// The island's pop-up or flash is grown into its card.
    pub osd_expanded: bool,
    /// The timer, stopwatch and alarms (kept in state.toml).
    pub clocks: crate::clocks::Clocks,
    /// Which of them the island's card is about (the one the pointer went on).
    pub clock_card: Option<crate::clocks::Which>,
    /// When the expanded card closes, the pointer having left it and the island.
    pub expand_grace: Option<Instant>,
    /// The apps using a camera (shown by the privacy indicator).
    pub camera_apps: Vec<String>,
    /// The ports this user's programs listen on (the ports module).
    pub ports: Vec<crate::services::ports::Port>,
    /// How many containers run (the containers module).
    pub containers_running: usize,
    /// Bytes per second down and up (the network speed module).
    pub net_rate: (u64, u64),
    /// How long each app was in front (Settings › Screen time).
    pub screentime: crate::screentime::Tracker,
    /// The apps the screen is shared with (PipeWire's picture: exactly while they have it).
    pub screen_apps: Vec<String>,
    /// The in-use capsule: what it last showed (kept while it narrows away, `privacy_on`).
    pub privacy_glyphs: Vec<Icon>,
    /// A Bluetooth mode switch the user asked for (card, mode, when): until that card's output is
    /// back and in use, the Sound page keeps showing it (see `audio_changed`).
    pub mode_switch: Option<(u32, String, Instant)>,
    /// A level set here last (a slider dragged, a key): the device, the level and when. The
    /// sound server's readings of the steps before it come back behind it; until it has
    /// settled they are not shown, or the slider jumped back and forth under the pointer (a
    /// report 2026-11-26). `App::audio_changed`.
    pub level_set: Option<(String, f32, Instant)>,
    /// Players' web cover addresses that could not be fetched: not asked again this session.
    pub art_failed: std::collections::HashSet<String>,
    /// Whether the capsule shows (`privacy_glyphs` stay while it narrows away).
    pub privacy_on: bool,
    /// Nothing is in use any more, but the indicator stays until then: an app that opens the
    /// microphone for a moment (a browser listing devices) made it blink in and out.
    pub privacy_hold: Option<Instant>,
    /// When the shell started: what is on the bar at start is there at once, never animated
    /// in.
    pub born: Instant,
    /// How many notifications have come (the bell wiggles at each: `modules::notifications`).
    pub rang: u64,
    /// When Wi-Fi last connected: its bars light up one by one from then (SF Symbols'
    /// variable colour, `modules::network`), for `tok::WIFI_LIGHT`.
    pub wifi_lit: Option<Instant>,
    /// Camera and microphone use that ended in the last 10 minutes: (device, app, when).
    pub privacy_recent: Vec<(Icon, String, Instant)>,
    pub panel: Option<Panel>,
    /// The open panel's own surface (floating style), its kind, and the keyboard mode last
    /// given to it.
    pub panel_surface: Option<(SurfaceId, PanelKind, u8)>,
    /// The size and margins last given to it.
    pub panel_geom: Option<PanelGeom>,
    /// Where its input region was last set (x, y, width, height on the surface).
    pub panel_region: Option<(i32, i32, i32, i32)>,
    /// Where the open panel's card goes, as last told to the render thread.
    pub panel_morph: Option<crate::render::Morph>,
    /// Closed panels' surfaces shrinking back into their buttons, until `PanelGone`.
    pub closing_panels: Vec<(SurfaceId, crate::render::Morph)>,
    /// Panel surfaces another panel took the place of, kept until the new one shows
    /// (`App::hand_over_panel_surface`).
    pub(crate) handing: Vec<SurfaceId>,
    /// The notification banner's own card surface on the core (it grows out of the island).
    pub(crate) banner: Option<surfaces::CardSurface>,
    /// The drop-down pop-up's card surface (where the island does not host it).
    pub(crate) osd_card: Option<surfaces::CardSurface>,
    /// The shortcuts on screen (`shell::keys`): on (never kept over a restart: a keyboard
    /// reader starting by itself is not wanted), the last shortcut and when, and the strip
    /// that shows them.
    pub keys_on: bool,
    pub keys_shown: Option<(String, Instant)>,
    pub(crate) keys_card: Option<surfaces::CardSurface>,
    /// The drop-down pop-up's height, measured from its view.
    pub(crate) osd_h: f32,
    /// The panels' surfaces drawn by the render thread.
    pub(crate) panel_host: crate::render::Panels,
    /// Ordinary windows drawn on kestrel's own core (Settings).
    pub(crate) windows: crate::render::Windows,
    /// Settings scrolls its page to the end at its next frame (a rule opened from the
    /// switcher sits there).
    pub(crate) settings_to_end: bool,
    /// The bars drawn on kestrel's own core (`shell::core_bar`).
    pub(crate) bar_host: crate::render::Bars,
    /// The open core panel's height as its view measured in this update (built once per
    /// update: `PanelKind::height_for` reads it, the same view is committed).
    pub(crate) core_height: Option<(PanelKind, f32)>,
    pub natural: HashMap<PanelKind, Size>,
    pub panels: panels::State,
    pub audio: audio::State,
    /// Live levels while the Sound page is open.
    pub meters: crate::services::meters::Meters,
    pub net: network::State,
    pub bt: bluetooth::State,
    /// A network or device being connected or disconnected (panels show it in progress).
    pub connecting: Option<panels::cx::Connecting>,
    /// The last device that could not be connected or paired, and why (shown beside it).
    pub device_error: Option<(String, String)>,
    /// The device being paired (its path).
    pub pairing: Option<String>,
    /// Who asked kestrel's own file question (`Action::AskFile`): the chosen file goes there.
    pub file_answer: Option<Box<dyn Fn(std::path::PathBuf) -> Message>>,
    /// A network whose last join failed, and why (shown under its name).
    pub net_error: Option<(String, String)>,
    pub power: power::State,
    pub brightness: Option<f32>,
    pub media: mpris::State,
    /// Players whose reported length grows while the same thing plays (a browser streaming in
    /// pieces reports the buffered length): their timeline is not shown, being wrong.
    pub length_unreliable: std::collections::HashSet<String>,
    pub tray: tray::State,
    pub notifications: Vec<notifications::Notification>,
    /// The history's fingerprint as last saved (`history`).
    pub notes_saved: u64,
    pub unread: bool,
    /// Notifications that arrived since the centre was last opened (the bell's badge).
    pub unseen: usize,
    /// The low-battery warning shown (its id), withdrawn when the charger is plugged in.
    pub battery_note: Option<u32>,
    /// System health (`alerts::low_space`, `alerts::failed_units`): the disk-space notice shown;
    /// the failed units as last read (None until the first reading, which is only remembered),
    /// and the notice shown for each.
    pub disk_note: Option<u32>,
    pub failed: Option<Vec<services::housekeeping::Failed>>,
    pub failed_notes: HashMap<String, u32>,
    /// The sign-in notification for a network held at its sign-in page: the connection it is
    /// about, and its id while it is shown (`App::captive_portal`).
    pub portal_note: Option<(String, Option<u32>)>,
    /// Start of the shell's life, for time-based pulses.
    pub dnd: bool,
    pub night_light: bool,
    /// Software dimming of screens without a settable backlight, 0.3 to 1.
    pub dim: f32,
    /// External monitors that answer DDC/CI, and their brightness (0 to 1) by i2c bus.
    pub ddc: Vec<services::ddc::Display>,
    pub ddc_level: HashMap<u32, f32>,
    pub caffeine: bool,
    pub game_mode: bool,
    pub vpn: vpn::State,
    pub system: services::system::State,
    pub updates: services::updates::State,
    pub weather: Option<services::web::Weather>,
    /// What the night light schedule last decided (it acts only when that changes, so a
    /// switch by hand holds until the next sunset or sunrise).
    pub night_auto: Option<bool>,
    /// What the quiet hours last decided (same rule as `night_auto`).
    pub quiet_auto: Option<bool>,
    /// The last recording announced as saved (each file once).
    pub saved_recording: Option<String>,
    /// The recording whose start was announced (each once).
    pub started_recording: Option<String>,
    /// The connected AirPods' charge and fit (Apple's accessory protocol).
    pub pods: Option<services::airpods::Pods>,
    /// AirPods just connected: show their charge in the island when it first arrives.
    pub pods_fresh: bool,
    /// The open panel was opened from the keyboard, so it takes the keys.
    pub panel_keys: bool,
    /// The bar has the keyboard on this output (`kestrel focus bar`): the arrows move along
    /// its buttons, Enter opens one, Esc gives the keyboard back.
    pub bar_keys: Option<OutputId>,
    /// Each player's artwork as shown (settled), and as it last reported it.
    pub settled_art: HashMap<String, Option<String>>,
    /// How many player states arrived (`Message::Media`): a state held back for its covers
    /// is dropped when a newer one came.
    pub media_seen: u64,
    /// How many Hyprland states arrived (`Message::Hypr`), and the apps whose workspace icon
    /// is prepared.
    pub hypr_seen: u64,
    /// How many tray states arrived (`Message::Tray`).
    pub tray_seen: u64,
    /// How many sound states arrived (`Message::Audio`).
    pub audio_seen: u64,
    /// Notifications on their way in (pictures being prepared): one closed meanwhile is dropped.
    pub notes_pending: std::collections::HashSet<u32>,
    pub icons_ready: std::collections::HashSet<String>,
    pub reported_art: HashMap<String, Option<String>>,
    /// The last config.toml mistake reported (so it is said once).
    pub config_error: Option<String>,
    /// `[plugins]` in config.toml as last seen (plugins reload when it changes).
    pub plugin_settings: String,
    /// config.toml reads asked for, and the newest one applied: a read that answers after a
    /// newer one is dropped.
    pub config_reads: u64,
    pub config_applied: u64,
    /// The tray's hidden apps are slid out in the bar.
    pub tray_expanded: bool,
    /// The Lua layer: its bar layout and what each of its widgets shows.
    pub lua_bar: crate::lua::Bar,
    pub chips: HashMap<String, crate::lua::Chip>,
    pub flash: Option<Flash>,
    /// What this update changed on screen (`Touched`): everything unless the handler narrowed it.
    pub touched: Touched,
    /// What the updates since the last `sync` changed, added up: what it builds again.
    pub dirty: Touched,
    /// The last message handled (the slow-update log names a slow sync after it).
    pub(crate) last_kind: crate::guard::Kind,
    /// How many syncs did any work (the measurements' and the tests' count).
    pub syncs: u64,
    /// The heights of the open panel's, the banner's and the pop-up's views, each kept while
    /// nothing that sizes it changes (`kestrel_ui::Measurer`).
    pub measured: (
        kestrel_ui::Measurer,
        kestrel_ui::Measurer,
        kestrel_ui::Measurer,
    ),
    pub toasts: Vec<Toast>,
    /// The banner's card height, measured from its view (`sync_banner_surface`).
    pub banner_h: f32,
    /// The notification the grown island shows last: it stays drawn while the island shrinks
    /// back (the box went blank for its last frames).
    pub toast_last: Option<u32>,
    pub osd: Option<Osd>,
}

/// The screen-share dialog's question and pictures (`App::share_pick`): its number, whether
/// the app may keep it, the screen's picture, the windows' pictures, the portal's windows
/// (handle, class, title, address). Taken once, by the update that opens it.
pub type ShareReady = std::sync::Arc<
    std::sync::Mutex<
        Option<(
            u64,
            bool,
            Option<crate::ui::Picture>,
            Vec<crate::services::previews::Frame>,
            Vec<(u32, String, String, u64)>,
        )>,
    >,
>;

#[derive(Clone, Debug)]
pub enum Message {
    Output(OutputEvent),
    Hypr(hyprland::State),
    /// Hyprland's state read through its request socket (`hyprland::snapshot`): shown as a
    /// `Hypr` with what only the event socket knows kept from the last full state.
    HyprRead(hyprland::State),
    /// A media state whose players' web covers were fetched (`Media`), with the number of the
    /// `Media` it came from.
    MediaFetched(u64, services::mpris::State),
    /// A Hyprland state whose new apps' icons were prepared off the UI thread (`Hypr`), with
    /// the number of the `Hypr` it came from: shown only if no newer one came meanwhile.
    HyprReady(u64, hyprland::State),
    /// A tray state whose new items' pictures were prepared off the UI thread (`Tray`), with
    /// the number of the `Tray` it came from: shown only if no newer one came meanwhile.
    TrayReady(u64, tray::State),
    /// The desktop entries and icons were read again after a package change (on a thread of
    /// their own, `services::stale`): the icons shown are prepared again, then `EntriesReady`.
    Entries,
    /// The icons shown prepared from the new entries: everything drawn again with them.
    EntriesReady,
    Minute,
    /// A whole second (only while the clock shows seconds): the time, nothing else.
    Second,
    /// The wallpaper read, with its seed and the colours worked out from it (the seed used and
    /// the scheme), so picture and colours arrive in one update.
    WallpaperLoaded(Option<(Seed, Arc<Wallpaper>, (Seed, Scheme))>),
    /// Colours worked out off the UI thread (`App::recolour`): the seed used and the scheme.
    Recoloured(Option<(Seed, Scheme)>),
    /// A surface may now be drawn: a panel's is taken over by the render
    /// thread in this update's sync, not at some later one.
    Configured,
    /// A closed panel's surface has finished shrinking back into its button.
    PanelGone(SurfaceId),
    /// A pointer or key event on one of kestrel's surfaces, and
    /// where the pointer is on it.
    CoreInput(
        SurfaceId,
        kestrel_runtime::Event,
        Option<kestrel_runtime::Point>,
    ),
    /// Open (or close, if already open) a panel under the given button.
    Toggle(PanelKind, OutputId, Rectangle),
    /// A key while the bar has the keyboard: the arrows and Tab move along it, Esc leaves.
    BarKey(Option<panels::Key>),
    /// A bar button for one part of the control centre: opens it on that page (or closes it,
    /// when it is open there already).
    ControlAt(panels::control::Page, OutputId, Rectangle),
    /// Opens Settings on a page.
    SettingsAt(panels::settings::Page),
    /// Opens Settings > Windows on the rule for an app (its window class).
    RuleFor(String),
    Close,
    Dispatch(crate::services::compositor::Action),
    /// A device connected, disconnected, paired or forgotten as asked, or why not.
    DeviceDone(String, Result<(), String>),
    /// A change to the system (panels, the bar's buttons, Settings, IPC all ask this way).
    Change(Change),
    /// A join ended: the network and how.
    NetDone(String, Result<(), String>),
    /// Ends the screen recording shown (the recorder in Hyprland's state when pressed).
    StopRecording,
    /// A screenshot taken (`App::screenshot`): its PNG, and where it was saved if it was.
    Shot(Result<capture::Taken, String>),
    /// The picker's screen and windows read (`App::pick`).
    Picked(std::sync::Arc<crate::panels::picker::Ready>),
    /// The screen-share dialog's pictures are in (`App::share_pick`).
    ShareReady(ShareReady),
    /// A part of a screen chosen in the picker, the picker gone from it: its picture taken
    /// (`App::shoot_area`): the output, the part, the screen's logical size, clipboard only.
    ShootArea(String, crate::panels::picker::Area, (f32, f32), bool),
    /// The part chosen for its text, the picker gone: read it (`App::read_area`).
    ReadArea(String, crate::panels::picker::Area, (f32, f32)),
    /// The text read off the screen, or why there is none.
    TextRead(Result<String, String>),
    /// The screen captured for picking a colour (`App::pick_colour`).
    PickAt(std::sync::Arc<capture::PickAt>),
    /// The live colour picker's newest picture of the screen around the pointer.
    ColourSample(services::screenshot::Sample),
    /// Copy a colour as this text (one of its formats), announced as that colour
    /// (`App::copy_colour`).
    CopyColour(crate::panels::picker::colour::Rgb, String),
    Panel(panels::Message),
    Ipc(String),
    Audio(audio::State),
    /// A sound state whose new apps' icons were prepared off the UI thread (`Audio`), with the
    /// number of the `Audio` it came from: shown only if no newer one came meanwhile.
    AudioReady(u64, audio::State),
    Net(Box<network::State>),
    Bt(bluetooth::State),
    Power(power::State),
    /// Filesystems nearly full, and the failed user units (`services::housekeeping`).
    LowSpace(Vec<services::housekeeping::Low>),
    FailedUnits(Vec<services::housekeeping::Failed>),
    /// The keyboard backlight's key changed it: level, top.
    KeyboardLight(i32, i32),
    Media(mpris::State),
    /// A player state whose covers were decoded off the UI thread (`Media`), with the number
    /// of the `Media` it came from: applied only if no newer one arrived meanwhile.
    MediaReady(u64, mpris::State),
    Tray(tray::State),
    Notification(notifications::Event),
    /// A new notification whose icon and picture are prepared (`App::notification`).
    NotificationReady(Box<notifications::Notification>),
    /// Open a tray item's menu (under the icon, when its bounds are known).
    /// Open the tray panel on an item's menu, or (None) on the list of every item.
    /// Slide the tray's hidden apps out in the bar, or tuck them away.
    TrayExpand,
    TrayMenu(Option<tray::Item>, OutputId, Option<Rectangle>),
    /// Scroll on the status cluster.
    VolumeStep(f32),
    Expire(Instant),
    /// A drive was plugged in.
    Plugged(crate::services::disks::Volume),
    /// The ports listened on changed.
    Ports(Vec<crate::services::ports::Port>),
    /// How many containers run changed.
    Containers(usize),
    /// The network's speed now (down, up).
    NetRate((u64, u64)),
    /// Away from the computer (no input for a while), or back.
    Away(bool),
    /// Caffeine as `kestrel idle` holds it (None: it is not running; hypridle is in charge).
    CaffeineHeld(Option<bool>),
    /// Memory is short (`services::pressure`): caches let go.
    Pressure,
    /// Its pop-up pressed: the drive opened (mounted first when it is not).
    OpenDrive(String, Option<String>),
    /// The pointer arrived over the island (true) or left it.
    IslandHover(bool),
    /// The pointer arrived over the island's expanded card (true) or left it.
    CardHover(bool),
    /// A click on the island's pop-up: grows it into its card, or back.
    ExpandOsd,
    /// Something asked of the timer, stopwatch or alarms (`crate::clocks`).
    Clock(crate::clocks::Ask),
    /// The pointer on (or a click on) the timer, stopwatch or alarm in the island: its card.
    ClockCard(crate::clocks::Which),
    /// The wall clock reached a timer's end or an alarm.
    ClocksDue,
    /// The screen recording's timer: once a second while it records.
    Breathe,
    /// The system's fonts are in (`kestrel_scene::text`): everything is laid out and drawn
    /// again, text that needed a fallback font getting it.
    FontsReady,
    /// Several messages in order (e.g. focus a window, then close the panel).
    Batch(Vec<Message>),
    /// systemd's watchdog: the update loop is alive (watchdog.rs).
    Alive,
    Vpn(vpn::State),
    /// Caps Lock / Num Lock state after the key: (caps, num), and which key it was.
    Locks(bool, bool, bool),
    System(services::system::State),
    Updates(services::updates::State),
    Weather(services::web::Weather),
    Pods(Option<services::airpods::Pods>),
    /// config.toml or init.lua was saved.
    ConfigFile(crate::subs::ConfigFile),
    /// config.toml as read off the UI thread (after every change queued before it).
    ConfigRead(Box<ConfigRead>),
    Lua(crate::lua::Event),
    LuaClick(String),
    Copied(services::clipboard::Copied),
    Meters(crate::services::meters::Meters),
    Ddc(Vec<services::ddc::Display>),
    DdcLevel(u32, Option<f32>),
    /// A kept picture (a screenshot's notification) was saved there.
    PictureSaved(u32, std::path::PathBuf),
    /// A player's new artwork has stayed put long enough to show.
    ArtSettled(String, Option<String>),
    /// An app asks which program should open something ("Open with…").
    OpenWith(services::appchooser::Event),
    /// An app asks for a file (the portal's file chooser).
    FileRequest(services::filechooser::Request),
    /// The app took its file request back (it gave up, or quit).
    FileGone(u64),
    Polkit(services::polkit::Event),
    /// A window was closed by the user (Settings).
    WindowClosed(kestrel_runtime::SurfaceId),
    /// A Bluetooth pairing question (or its end), from kestrel's BlueZ agent.
    BtAsk(services::bluetooth::Ask),
    /// NetworkManager needs a Wi-Fi password (kestrel is its secret agent).
    WifiAsk(services::network::Ask),
    /// A keyring's password question (or its end), from kestrel's system prompter.
    KeyringAsk(services::keyring::Ask),
    /// The apps using a camera changed.
    Camera(Vec<String>),
    /// The apps the screen is shared with changed.
    ScreenShared(Vec<String>),
    Level(#[allow(dead_code)] crate::services::level::Bands),
    ReloadWallpaper,
    /// The live wallpaper (`app::live`): loaded, its clip opened, its threads' news.
    Live(live::Msg),
    /// A frame of the wallpaper's fade (`WallpaperFade`).
    WallpaperFade,
    /// A step of the Wi-Fi bars lighting up (`App::wifi_lit`).
    WifiLight,
    /// A shortcut pressed (`services::keys`), shown on screen.
    Key(String),
    /// The shortcut's time on screen checked (it goes after `shell::keys::HOLD`).
    KeysTick,
}

impl std::fmt::Debug for Wallpaper {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Wallpaper")
    }
}

/// The config in effect in game mode: nothing but what is needed, drawn plainly (the owner's call
/// 2026-11-25): the whole bar (no pills or bubbles floating over the game), the black look (no
/// frost), square corners (`[look] radius` 0; `compositor::set_square` squares the pills and
/// circles too) and no visualiser. Motion is already off (`motion::set_still`). Out of game
/// mode, the file's config as it is.
pub(crate) fn game_look(mut c: Config, game: bool) -> Config {
    if game {
        c.bar.style = config::BarStyle::Full;
        c.material = config::Material::Black;
        c.look.radius = Some(0.0);
        c.bar.visualiser = false;
    }
    c
}

pub fn boot() -> (App, Task<Message>) {
    // The fonts first: the system's are indexed on their own thread while the rest starts.
    crate::render::fonts();
    let config_file = config::load();
    // Game mode survives a shell restart (Hyprland keeps its effects off meanwhile). Never in
    // the tests: the flag is the live session's, and it turned the look's globals plain for
    // every test run while music played.
    let game = !cfg!(test) && game_mode_flag().is_file();
    let config = game_look(config_file.clone(), game);
    crate::theme::apply(&config);
    let mut app = App {
        scheme: Scheme::default(),
        seed: crate::theme::Seed::default(),
        outputs: Vec::new(),
        roles: HashMap::new(),
        hypr: hyprland::State::default(),
        now: chrono::Local::now(),
        night_auto: None,
        settings_window: None,
        volume_scroll: 0.0,
        quiet_auto: None,
        saved_recording: None,
        started_recording: None,
        wallpaper: None,
        panel: None,
        panel_surface: None,
        panel_geom: None,
        panel_region: None,
        panel_morph: None,
        handing: Vec::new(),
        closing_panels: Vec::new(),
        banner: None,
        osd_card: None,
        keys_on: false,
        keys_shown: None,
        keys_card: None,
        osd_h: 0.0,
        panel_host: crate::render::Panels::default(),
        bar_host: crate::render::Bars::default(),
        windows: crate::render::Windows::default(),
        settings_to_end: false,
        core_height: None,
        natural: HashMap::new(),
        panels: panels::State::default(),
        audio: audio::State::default(),
        meters: crate::services::meters::Meters::default(),
        net: network::State::default(),
        bt: bluetooth::State::default(),
        connecting: None,
        device_error: None,
        pairing: None,
        file_answer: None,
        net_error: None,
        power: power::State::default(),
        brightness: None,
        media: mpris::State::default(),
        length_unreliable: std::collections::HashSet::new(),
        tray: tray::State::default(),
        notifications: crate::history::load(),
        notes_saved: 0,
        unread: false,
        unseen: 0,
        battery_note: None,
        disk_note: None,
        failed: None,
        failed_notes: HashMap::new(),
        portal_note: None,
        // Kestrel's own switches come back as they were (state.toml); see `boot`.
        dnd: crate::state::get(|s| s.toggles.dnd),
        night_light: toggles::night_light() || crate::state::get(|s| s.toggles.night_light),
        dim: toggles::dim_level(),
        ddc: Vec::new(),
        ddc_level: HashMap::new(),
        caffeine: crate::state::get(|s| s.toggles.caffeine),
        game_mode: {
            crate::motion::set_still(game);
            kestrel_scene::compositor::set_square(game);
            game
        },
        vpn: vpn::State::default(),
        system: services::system::State::default(),
        updates: services::updates::State::default(),
        weather: services::web::cached_weather(),
        pods: None,
        pods_fresh: false,
        panel_keys: true,
        bar_keys: None,
        settled_art: HashMap::new(),
        media_seen: 0,
        hypr_seen: 0,
        tray_seen: 0,
        audio_seen: 0,
        notes_pending: Default::default(),
        icons_ready: Default::default(),
        reported_art: HashMap::new(),
        config_error: None,
        plugin_settings: config::plugin_settings(),
        config_reads: 0,
        config_applied: 0,
        tray_expanded: false,
        lua_bar: crate::lua::Bar::default(),
        chips: HashMap::new(),
        flash: None,
        touched: Touched::ALL,
        dirty: Touched::ALL,
        last_kind: crate::guard::Kind::of(&format_args!("Boot")),
        syncs: 0,
        measured: Default::default(),
        toasts: Vec::new(),
        banner_h: 0.0,
        toast_last: None,
        osd: None,
        wallpaper_pending: config.wallpaper.is_some(),
        wallpaper_id: 0,
        wallpaper_released: false,
        wallpaper_restoring: false,
        wallpaper_fade: None,
        live: live::State::default(),
        lives: crate::render::Lives::default(),
        stills: crate::render::Stills::default(),
        after_close: None,
        shot: None,
        colour: None,
        toast_hover: None,
        island_hover: false,
        card_hover: false,
        osd_expanded: false,
        clocks: crate::state::get(|s| s.clocks.clone()),
        clock_card: None,
        expand_grace: None,
        camera_apps: Vec::new(),
        ports: Vec::new(),
        containers_running: 0,
        net_rate: (0, 0),
        screentime: crate::screentime::Tracker::default(),
        screen_apps: Vec::new(),
        privacy_glyphs: Vec::new(),
        mode_switch: None,
        level_set: None,
        art_failed: Default::default(),
        privacy_on: false,
        privacy_hold: None,
        born: Instant::now(),
        rang: 0,
        wifi_lit: None,
        privacy_recent: Vec::new(),
        config,
        config_file,
    };
    let load = load_wallpaper(&app.config);
    // Monitors whose brightness can really be set (DDC/CI), found once.
    let ddc = Task::perform(services::ddc::displays(), Message::Ddc);
    let emoji = panels::emoji::warm();
    // Put back what was on before the restart: the inhibitor belonged to the old process (with
    // kestrel idle running it kept Caffeine itself, and its answer is shown); the tint runs as
    // its own service and is only told again (or started, if it was not).
    let night = if app.night_light {
        let k = app.config.night_light_temperature;
        Task::future(toggles::set_night_light(true, k)).discard()
    } else {
        Task::none()
    };
    let caffeine = Task::future(toggles::restore_caffeine(app.caffeine)).discard();
    // The clipboard history, read once now so its panel opens on it at once.
    let clips = Task::perform(panels::clipboard::clip_list(), |c| {
        Message::Panel(panels::Message::Clipboard(
            panels::clipboard::Message::Loaded(c),
        ))
    });
    // A cursor size chosen in Settings: put back over the session's own (set before kestrel).
    let cursor = match app.config.cursor_size {
        Some(n) => Task::future(crate::hypr_settings::apply_cursor(n)).discard(),
        None => Task::none(),
    };
    // The wallpaper picker's thumbnails and the shortcuts list, read now so their first open
    // is already full.
    let warm = Task::batch([
        panels::wallpaper::preload(&app.config)
            .map(|m| Message::Panel(panels::Message::Wallpaper(m))),
        // The launcher's apps read once at start, so even its first open is instant.
        panels::launcher::reload().map(|m| Message::Panel(panels::Message::Launcher(m))),
        panels::action::perform(&mut app, panels::keys::open(), |m| {
            Message::Panel(panels::Message::Keys(m))
        }),
    ]);
    // The notification history's icons and pictures prepared off the UI thread, so the list's
    // first open after a start finds them (it read them from disk while drawing).
    let history: Vec<_> = app.notifications.clone();
    let notes = Task::future(async move {
        let _ = tokio::task::spawn_blocking(move || {
            for n in &history {
                crate::panels::notifications::warm(n);
            }
        })
        .await;
    })
    .discard();
    // Drawn with the shell's own fonts until the system's are indexed, then again with all.
    let fonts = Task::perform(
        async {
            let _ = tokio::task::spawn_blocking(kestrel_scene::text::wait_for_system_fonts).await;
        },
        |()| Message::FontsReady,
    );
    (
        app,
        Task::batch([
            fonts,
            notes,
            load,
            ddc,
            caffeine,
            night,
            clips,
            cursor,
            warm,
            emoji,
            crate::render::priority(true),
        ]),
    )
}

impl App {}

/// The bar surface's height: the bar and room for the frame's corners under it.
const BAR_SURFACE: f32 = tok::BAR + 32.0;

/// Handles one message: the state follows it, and what it changed on screen is marked
/// (`App::dirty`) for the turn's `sync`, which builds and commits the views once for every
/// message the turn handled. Every update is measured: one that keeps the UI thread long enough
/// to delay a frame is logged by its message's kind (`guard::timed`), so a handler that does
/// slow work in place shows in the journal.
pub fn update(app: &mut App, msg: Message) -> Task<Message> {
    let kind = crate::guard::Kind::of(&msg);
    log::debug!("msg {}", kind.as_str());
    let task = crate::guard::timed(&kind, || update_measured(app, msg));
    app.last_kind = kind;
    task
}

/// After the messages of one turn of the loop (`kestrel_runtime::Application::on_sync`): the
/// surfaces follow the state, and the views the turn's updates touched, or whose own state
/// changed (hover, press, focus, scroll), are built and committed, each once. Measured as one
/// update named after the turn's last message ("Sync(Configured").
pub fn sync(app: &mut App) -> Task<Message> {
    let kind = crate::guard::Kind::of(&format_args!("Sync({}", app.last_kind.as_str()));
    crate::guard::timed(&kind, || sync_measured(app))
}

fn update_measured(app: &mut App, msg: Message) -> Task<Message> {
    // A part that failed while drawing is reported once.
    for failure in crate::guard::take_unreported() {
        app.notify(notifications::Event::Added(own_notification(
            "Part of kestrel stopped",
            &format!("{failure}. The rest keeps working; restart kestrel to try it again."),
        )));
    }
    let before = [
        app.camera_apps.clone(),
        app.audio.recording.clone(),
        app.screen_apps.clone(),
    ];
    let modes = app.modes();
    let song = app.song();
    app.touched = Touched::ALL;
    let task = crate::guard::isolate("Handling an event", || update_inner(app, msg), Task::none);
    crate::guard::phase("handler");
    // What this message changed, for the turn's sync: a view touched means its surfaces may
    // have to follow too; a message that touched nothing asks for nothing.
    let touched = app.touched;
    app.dirty = app.dirty
        | touched
        | if touched == Touched::NONE {
            Touched::NONE
        } else {
            Touched::SURFACES
        };
    app.track_privacy(&before);
    app.modes_changed(modes);
    app.song_changed(song);
    // A new song's lyrics, ready before the media panel opens (`panels::media::prefetch`).
    let lyrics = crate::panels::media::prefetch(&mut app.panels.media, &app.media)
        .map(|t| t.map(|m| Message::Panel(crate::panels::Message::Media(m))));
    let task = match lyrics {
        Some(l) => Task::batch([task, l]),
        None => task,
    };
    // Screen time follows the app in front (a compare when it is the same).
    let class = app.hypr.window_class.clone();
    app.screentime.focus(&class);
    // Banners are views of notifications: one whose notification went (dismissed, cleared,
    // closed by its app, pushed out by the cap of 50) goes with it, and with none left the sheet
    // closes. Each removal path had to remember this; three did not, and an empty banner frame
    // stayed under the bar.
    // The history kept across restarts: saved whenever it changed.
    let fp = crate::history::fingerprint(&app.notifications);
    if fp != app.notes_saved {
        if app.notes_saved != 0 {
            crate::history::save(&app.notifications);
        }
        app.notes_saved = fp;
    }
    let before = app.toasts.len();
    let notes = &app.notifications;
    // While the screen is shared, only urgent ones stay out: a banner already showing when the
    // sharing started goes back into the list (`App::sharing_quiet`).
    let sharing = app.sharing_quiet();
    app.toasts.retain(|t| {
        notes
            .iter()
            .any(|n| n.id == t.id && (!sharing || n.urgency >= 2))
    });
    if app.toasts.len() != before || app.toasts.is_empty() {
        app.settle_toasts();
    }
    // The list of notifications is never shown empty: with the last one gone, however it went
    // (dismissed here, or closed by its app: that path left the open list empty), it closes in
    // this same update (a frame later drew it empty first: a flicker).
    let empty_list = app.notifications.is_empty()
        && app
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Notifications);
    if empty_list {
        Task::batch([task, app.close()])
    } else {
        task
    }
}

fn sync_measured(app: &mut App) -> Task<Message> {
    let touched = std::mem::replace(&mut app.dirty, Touched::NONE);
    // The live wallpaper's surfaces follow the pause policy's sources after every turn (a
    // window gone fullscreen, the charger, the lock), whatever the update touched.
    let live = app.sync_live();
    app.tell_wallpaper_state();
    // The surfaces' own marks (the pointer over another button): only those views again.
    let views = app.bar_host.marked() || app.panel_host.marked() || app.windows.marked();
    if touched == Touched::NONE && !views {
        return live;
    }
    app.syncs += 1;
    let (task, island_moved) = sync_pass(app, touched);
    let task = Task::batch([task, live]);
    // The visualiser's bars move on the bars' render threads; they are told only whether the
    // music plays (bars made by this sync included).
    app.bar_host.set_playing(app.vis_playing());
    // A bar laid out again with its island at another width: what grows out of the island (a
    // banner, the pop-up's card) and the surfaces placed by it follow in this same sync, not
    // at whatever message comes next (a layout pass run again until it holds, as GTK's and
    // Mutter's do when an allocation changes a size they depend on).
    let task = if island_moved {
        let (again, _) = sync_pass(app, Touched::SURFACES | Touched::PANELS);
        Task::batch([task, again])
    } else {
        task
    };
    // KESTREL_TRACE: every sync that built something, and the views committed so far by kind
    // (what a pointer moving over nothing must leave unchanged).
    if kestrel_scene::tracing() {
        log::info!(
            "{:.1} sync {} after {}: views committed so far: bars {}, cards {}, windows {}",
            kestrel_scene::trace_ms(),
            app.syncs,
            app.last_kind.as_str(),
            app.bar_host.commits(),
            app.panel_host.commits(),
            app.windows.commits(),
        );
    }
    task
}

/// One pass of `sync`: the surfaces (if `touched` says so), then each host's views, all of
/// them for the kinds `touched` names and only the marked ones otherwise. Also returns whether
/// an island's measured width moved.
#[allow(clippy::too_many_lines)]
fn sync_pass(app: &mut App, touched: Touched) -> (Task<Message>, bool) {
    let cards = touched.has(Touched::PANELS);
    let shape = touched.has(Touched::SURFACES);
    // The open panel's own surface follows the state after every update, whatever path opened,
    // moved or ended the panel (paths that set `panel = None` left their surface behind).
    // The open core panel's view, built once for this sync: measured here (its surface's size
    // follows) and committed below. Each view built and measured under a guard (as each
    // surface's commit is): a panic keeps the surface as it was, with its last size
    // (`guard::surface`).
    let open = app
        .panel
        .as_ref()
        .filter(|p| cards && p.open && crate::panels::on_core(p.kind))
        .map(|p| p.kind);
    let built = open.and_then(|kind| {
        crate::guard::surface(crate::render::Shown::Panel(kind), || {
            let view = crate::panels::core_view(app, kind);
            app.core_height = Some((kind, app.measured.0.measure(&view, kind.width())));
            (kind, view)
        })
    });
    if cards && open.is_none() {
        app.core_height = None;
    }
    // The banner's view, built once for this sync: measured here (its card's height) and
    // committed below.
    let mut banner = cards
        .then(|| {
            crate::guard::surface(crate::render::Shown::Banner, || {
                let v = crate::panels::notifications::banner_core(app)?;
                app.banner_h = app.measured.1.measure(&v, TOAST_WIDTH);
                Some(v)
            })
        })
        .flatten()
        .flatten();
    let banner_surface = if shape {
        app.sync_banner_surface()
    } else {
        Task::none()
    };
    // The drop-down pop-up's view, likewise.
    let mut osd = cards
        .then(|| {
            crate::guard::surface(crate::render::Shown::Osd, || {
                let v = crate::shell::bar::osd_core(app)?;
                let w = if crate::modules::island::hosts_osd(app) {
                    app.card_width()
                } else {
                    OSD_WIDTH
                };
                app.osd_h = app.measured.2.measure(&v, w);
                Some(v)
            })
        })
        .flatten()
        .flatten();
    let (osd_surface, keys_surface, panel_surface, surfaces, bar_keyboard) = if shape {
        (
            app.sync_osd_surface(),
            app.sync_keys_surface(),
            app.sync_panel_surface(),
            app.sync_surfaces(),
            app.sync_bar_keyboard(),
        )
    } else {
        (
            Task::none(),
            Task::none(),
            Task::none(),
            Task::none(),
            Task::none(),
        )
    };
    let mut wallpaper_restore = Task::none();
    let mut live_task = Task::none();
    // The still surfaces, each with a number for what it shows.
    if shape {
        use std::hash::{Hash, Hasher};
        let base = app.scheme.base;
        let colour = [base.r, base.g, base.b, base.a].map(f32::to_bits);
        let live: Vec<(SurfaceId, u64)> = app
            .roles
            .iter()
            .filter_map(|(id, (_, role))| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                match role {
                    // The live wallpaper's surfaces are its threads' (`render::Lives`).
                    Role::Wallpaper if app.live.current.is_some() => return None,
                    Role::WallpaperOld if app.lives.has(*id) => return None,
                    Role::Wallpaper => {
                        // Nothing until the first wallpaper is read (no empty first frame).
                        if app.wallpaper.is_none() && app.wallpaper_pending {
                            return None;
                        }
                        // The plain colour shows only while there is no picture.
                        if app.wallpaper_id == 0 {
                            colour.hash(&mut h);
                        }
                        app.wallpaper_id.hash(&mut h);
                    }
                    // Never drawn again: what it shows stays until it goes.
                    Role::WallpaperOld => return app.stills.shown(*id).map(|k| (*id, k)),
                    Role::Frame(edge) => {
                        (colour, *edge as u8).hash(&mut h);
                        app.frame().thickness.to_bits().hash(&mut h);
                        app.frame().radius.to_bits().hash(&mut h);
                    }
                    Role::Reserve | Role::Overlay => {}
                    Role::Bar | Role::Panel => return None,
                }
                Some((*id, h.finish()))
            })
            .collect();
        // Live surfaces no longer live are let go first: a surface may go from a live one to
        // a still one in this sync.
        app.retain_live();
        let mut stills = std::mem::take(&mut app.stills);
        stills.sync(&live, |id, w, h| match app.roles.get(&id).map(|r| r.1) {
            // Its picture let go and being read back: it keeps what it shows meanwhile.
            Some(Role::Wallpaper) if app.wallpaper.is_none() && app.wallpaper_released => None,
            // Drawn under a guard: a panic keeps what it shows (None).
            Some(Role::Wallpaper) => {
                crate::guard::surface("The wallpaper", || shell::wallpaper(app, w, h))
            }
            Some(Role::Frame(edge)) => {
                crate::guard::surface("The screen frame", || shell::frame(app, edge, w, h))
            }
            _ => Some(None),
        });
        app.stills = stills;
        // And a surface a still one let go of in this sync becomes live now.
        live_task = app.sync_live();
        // Every screen shows the picture (and no cross-fade still needs it): the copy in
        // memory goes. A screen still waiting for it (plugged in later, resized) has it read
        // back first.
        let walls: Vec<(SurfaceId, u64)> = live
            .iter()
            .filter(|(id, _)| app.roles.get(id).map(|r| r.1) == Some(Role::Wallpaper))
            .copied()
            .collect();
        let all_shown = walls
            .iter()
            .all(|(id, k)| app.stills.shown(*id) == Some(*k));
        if app.wallpaper.is_some() && all_shown && !walls.is_empty() && app.wallpaper_fade.is_none()
        {
            app.wallpaper = None;
            app.wallpaper_released = true;
        } else if app.wallpaper_released
            && app.wallpaper.is_none()
            && !all_shown
            && !app.wallpaper_restoring
        {
            app.wallpaper_restoring = true;
            wallpaper_restore = Task::done(Message::ReloadWallpaper);
        }
    }
    // The panels' cards, on the render thread; a panel on the core with its view. (A closing
    // one is already started: it keeps what it is.)
    let morphs: Vec<_> = app
        .panel_surface
        .zip(app.panel_morph)
        .map(|((id, kind, _), m)| {
            (
                id,
                m,
                crate::panels::on_core(kind).then_some(crate::render::Shown::Panel(kind)),
            )
        })
        .into_iter()
        .chain(
            app.banner
                .as_ref()
                .map(|c| (c.id, c.morph, Some(crate::render::Shown::Banner))),
        )
        .chain(
            app.osd_card
                .as_ref()
                .map(|c| (c.id, c.morph, Some(crate::render::Shown::Osd))),
        )
        .chain(
            app.keys_card
                .as_ref()
                .map(|c| (c.id, c.morph, Some(crate::render::Shown::Keys))),
        )
        .chain(app.closing_panels.iter().map(|&(id, m)| (id, m, None)))
        .collect();
    crate::guard::phase("surfaces");
    let mut host = std::mem::take(&mut app.panel_host);
    // The view this sync already built, else (another surface, or one marked by its own
    // input) built now.
    let mut built = built;
    let marked = if !cards && !host.marked() {
        Vec::new()
    } else {
        host.sync_changed(&morphs, cards, |shown| match shown {
            crate::render::Shown::Panel(kind) => match built.take() {
                Some((k, v)) if k == kind => v,
                _ => crate::panels::core_view(app, kind),
            },
            crate::render::Shown::Banner => banner
                .take()
                .or_else(|| crate::panels::notifications::banner_core(app))
                .unwrap_or_else(kestrel_ui::el),
            crate::render::Shown::Osd => osd
                .take()
                .or_else(|| crate::shell::bar::osd_core(app))
                .unwrap_or_else(kestrel_ui::el),
            crate::render::Shown::Keys => crate::shell::keys::view(app),
        })
    };
    app.panel_host = host;
    // The panel that took another's place shows now: the one it replaced goes, in the same
    // update (kept longer, the two showed together, the overview under the launcher: a
    // recording 2026-11-26).
    // Except under a picker drawn on a picture taken with the panel open (a screenshot over a
    // panel): that panel is in the picture, so it stays beneath until the handover's end,
    // while the picker's first frame (a whole screen) is still being drawn. Let go at once,
    // the screen showed a frame without it before the picture came (a recording).
    let frozen_picker = app
        .panel_surface
        .is_some_and(|(_, k, _)| k == PanelKind::Picker)
        && app.panels.picker.area().is_some_and(|p| p.frozen.is_some());
    let handed = match app.panel_surface {
        Some((id, ..)) if !app.handing.is_empty() && !frozen_picker && app.panel_host.shows(id) => {
            let gone = std::mem::take(&mut app.handing);
            app.closing_panels.retain(|(s, _)| !gone.contains(s));
            Task::batch(gone.into_iter().map(|s| {
                app.roles.remove(&s);
                destroy_layer_surface(s)
            }))
        }
        _ => Task::none(),
    };
    crate::guard::phase("panels");
    // Settings, on the core: its window with its view.
    let windows_all = touched.has(Touched::WINDOWS);
    if windows_all || app.windows.marked() {
        let live: Vec<SurfaceId> = app.settings_window.into_iter().collect();
        let mut windows = std::mem::take(&mut app.windows);
        if app.settings_to_end && windows.scroll_end(&live) {
            app.settings_to_end = false;
        }
        windows.sync_changed(&live, windows_all, |_, w, h| {
            let (p, cx) = crate::panels::cx::of(app);
            crate::panels::settings::core_window(&p.settings, &cx, w, h)
        });
        app.windows = windows;
    }
    crate::guard::phase("settings");
    // The bars, on the core: each output's bar surface with its view.
    let mut island_moved = false;
    let bars_all = touched.has(Touched::BARS);
    if bars_all || app.bar_host.marked() {
        let live: Vec<(SurfaceId, OutputId)> = app.outputs.iter().map(|o| (o.bar, o.id)).collect();
        let mut bars = std::mem::take(&mut app.bar_host);
        let islands = bars.sync_changed(&live, bars_all, |out, w, h| {
            app.output(out)
                .map(|o| crate::shell::core_bar::view(app, o, w, h))
        });
        app.bar_host = bars;
        for (out, w) in islands {
            island_moved |= app.output(out).is_some_and(|o| o.island_w != w);
            app.island_measured(out, w);
        }
    }
    crate::guard::phase("bars");
    let task = Task::batch(
        [
            banner_surface,
            osd_surface,
            keys_surface,
            panel_surface,
            surfaces,
            bar_keyboard,
            handed,
            wallpaper_restore,
            live_task,
        ]
        .into_iter()
        .chain(marked.into_iter().map(Task::done)),
    );
    (task, island_moved)
}
