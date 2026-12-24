//! The application: per-monitor surfaces, shared state, and the message loop.

// A sound is played only where `App::say`'s table decides it (src/app/say.rs, clippy.toml), in
// every file of the shell's state; the kit's own rules in clippy.toml hold here too.
#![deny(clippy::disallowed_methods)]

use crate::config::{self, Config};
use crate::panels::PanelSpec;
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
    set_input_region, set_keyboard_interactivity, set_layer,
};
use kestrel_runtime::{
    Anchor, KeyboardInteractivity, Layer, LayerShellSettings, OutputEvent, OutputId, Subscription,
    SurfaceId, Task,
};
use kestrel_runtime::{Rectangle, Size};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

pub(crate) mod agent_sessions;
mod alerts;
pub(crate) mod attention;
pub(crate) mod back;
mod bar_keys;
mod capture;
mod change;
mod clocks;
pub(crate) mod commands;
pub(crate) mod cx;
mod dispatch;
mod floating;
mod frames;
mod listen;
pub(crate) mod live;
mod markup;
mod panel_flow;
mod paste;
mod power_source;
pub(crate) mod query;
mod reload;
pub(crate) mod route;
mod say;
mod surfaces;
mod system;
#[cfg(test)]
pub(crate) mod tests;
pub(crate) mod undo;
pub(crate) mod wallpaper;
pub(crate) mod watch;
pub(crate) use crate::clocks::unix_now;
use crate::panels::action::Change;
pub use back::Back;
pub(crate) use commands::*;
use dispatch::*;
pub(crate) use listen::*;
use panel_flow::*;
use reload::*;
pub(crate) use say::{Notice, Ring, Said};
use wallpaper::*;

/// A panel surface's size and margins (top, right, bottom, left).
pub type PanelGeom = ((u32, u32), (i32, i32, i32, i32));

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    Wallpaper,
    Frame(Edge),
    Reserve,
    Bar,
    /// Panels, toasts and pop-ups (full output; input only where they are).
    Overlay,
    /// An open panel on its own surface, exactly its size (floating style).
    Panel,
    /// The same for a panel that never goes into a screen share
    /// (`services::hyprland::PRIVATE_LAYER`, `App::panel_private`).
    Private,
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
    /// The bar surface's input and keyboard as last told (`App::sync_bar_keyboard`).
    bar_plan: Option<(bar_keys::BarInput, u8)>,
    /// Its bar and overlay surfaces are on the top layer, under a fullscreen window that has
    /// the screen to itself (`App::sync_layers`).
    under: bool,
    /// The island's content width, as the bar last laid it out (what the banner hangs from).
    pub island_w: f32,
    /// The same at rest (no pop-up or flash in it): the room it keeps in the bar while one
    /// shows, so nothing beside it moves (`shell::core_bar`).
    pub island_rest: f32,
}

impl Output {
    /// This screen as the bar's modules see it (`modules::Screen`).
    pub fn screen(&self) -> crate::modules::Screen<'_> {
        crate::modules::Screen {
            id: self.id,
            name: &self.name,
            island_rest: self.island_rest,
        }
    }
}

/// A panel hanging from the bar of one output.
pub struct Panel {
    pub kind: PanelKind,
    pub output: OutputId,
    pub open: bool,
    /// What it hangs under (`shell::hang::place`): the bar item it was opened from, or its own
    /// place when a key opened it, as that item's left edge and width on the screen
    /// (`App::item_of`: in the floating styles, the item's bubble).
    pub item: (f32, f32),
    /// Its last known height (corrected when measured).
    pub h: f32,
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

/// kestrel's own last screenshot, until its copy is announced: when, where it was saved (if it
/// was), and its card's preview.
pub(crate) type ShotKept = (
    Instant,
    Option<std::path::PathBuf>,
    Option<crate::ui::Picture>,
);

// The island's moments (its pop-up, a flash and its card, what needs you) are what the bar
// shows: they live with the bar's modules (`modules::moment`), named here as before.
pub use crate::modules::island::moment::{Dictating, Flash, FlashCard, Osd, PopUp, QrCard, Shows};

/// In `panel_surface`'s keyboard byte: the surface was just made and not yet laid out.
const FRESH: u8 = 0x80;

/// The banner's width: the Desk's, so a banner is the card it becomes in the Desk's list
/// (DESIGN-SYSTEM §14, `panels::notifications::banner_core`).
pub const TOAST_WIDTH: f32 = tok::PANEL_M;

/// A surface's input region: x, y, width, height.
pub(crate) type Region = (i32, i32, i32, i32);
/// The shortcuts strip's width (the pill is centred in it, as wide as its keys).
pub const KEYS_WIDTH: f32 = 720.0;
/// The island's pop-up grown into its card (the volume's outputs, a screenshot).
pub const EXPANDED_WIDTH: f32 = 340.0;
/// The narrowest the island's pop-up card is (a "Copied" pill is far narrower).
pub const EXPANDED_MIN: f32 = 300.0;

pub use crate::shell::Wallpaper;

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
    /// The cards: the open panel, the banner, the island's card.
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

/// The notifications the shell holds, one part of its state (STRUCTURE-AUDIT 2026-12-17 #7:
/// `App` had 167 fields side by side; each domain becomes its own part).
#[derive(Default)]
pub struct Notes {
    pub list: Vec<notifications::Notification>,
    /// Transient notifications (the spec's hint) while their banners show: never in the list
    /// or the history, each gone with its banner (`sync`) and its app told it expired.
    pub passing: Vec<notifications::Notification>,
    /// The history's fingerprint as last saved (`history`).
    pub saved: u64,
    pub unread: bool,
    /// Notifications that arrived since the Desk's list was last seen (the bell's badge).
    pub unseen: usize,
    /// Notifications on their way in (pictures being prepared), id -> the newest update's
    /// number (only that one shows: an older one finishing first used to win and drop the
    /// newer, QA 2026-12-05); one closed meanwhile is dropped.
    pub pending: std::collections::HashMap<u32, u64>,
    /// Updates numbered so far (`pending`).
    pub seq: u64,
}

/// The coding agents the shell follows and their repositories' checks, one part of its state
/// (STRUCTURE-AUDIT 2026-12-17 #7).
#[derive(Default)]
pub struct Coding {
    /// The sessions (`services::agents`, tracked whatever the bar shows).
    pub sessions: Vec<services::agents::Session>,
    /// What else is known of each session (context, plan limits), by its id.
    pub details: HashMap<services::agents::SessionId, services::agents::Detail>,
    /// The repositories' checks on GitHub (`services::ci`): Desk › Agents lists their last runs,
    /// a failure on the user's own branch is the island's (`app::attention`).
    pub ci: services::ci::Snapshot,
    /// The plan-limit notification shown per account (`App::limits_changed`; which notice was
    /// told, for which window, is kept in state.toml's `[agents]`, across restarts).
    pub limit_notes: HashMap<String, u32>,
    /// The "needs you" notification shown per session: the status it is about, its id
    /// (`App::agents_changed`).
    pub notes: HashMap<services::agents::SessionId, (services::agents::Status, u32)>,
    /// The status and its start each session was last told about (told once per entry into
    /// it, also when no notification could show then).
    pub told:
        HashMap<services::agents::SessionId, (services::agents::Status, std::time::SystemTime)>,
}

/// Dictation as the island shows it, one part of the shell's state (STRUCTURE-AUDIT #7).
#[derive(Default)]
pub struct Dictation {
    /// What dictation is doing, and its daemon (shown by the island's dictation pop-up).
    pub status: crate::services::dictation::Status,
    /// While dictation listens: how loud the microphone is, 0 to 1, as voxtype hears it.
    pub level: f32,
    /// Its levels heard since it began listening, the newest last, at most `DICTATION_WAVE`
    /// (the island's waveform: what was heard, kept while the words are written).
    pub wave: std::collections::VecDeque<f32>,
    /// When it began listening (the island's elapsed time).
    pub since: Option<std::time::Instant>,
}

/// What uses the camera, the microphone and the screen, as the bar's privacy item and the
/// Desk's Privacy page show it, one part of the shell's state (STRUCTURE-AUDIT #7).
#[derive(Default)]
pub struct Privacy {
    /// The apps using a camera.
    pub camera: Vec<String>,
    /// The apps the screen is shared with (PipeWire's picture: exactly while they have it).
    pub screen: Vec<String>,
    /// The in-use capsule: what it last showed (kept while it narrows away, `on`).
    pub glyphs: Vec<Icon>,
    /// Whether the capsule shows (`glyphs`: what it shows).
    pub on: bool,
    /// Nothing is in use any more, but the indicator stays until then: an app that opens the
    /// microphone for a moment (a browser listing devices) made it blink in and out.
    pub hold: Option<Instant>,
    /// Camera and microphone use that ended in the last 10 minutes: (device, app, when).
    pub recent: Vec<(Icon, String, Instant)>,
    /// The notice that apps record from a muted microphone, while it stands.
    pub muted_notice: Option<u32>,
    /// The apps told so while the microphone has been muted (each once, as KDE's reminder).
    pub muted_told: Vec<String>,
    /// The sound server's picture had its microphones last time: before it (kestrel just
    /// started, or PipeWire came back) an app already recording did not just begin.
    pub mics_known: bool,
}

/// The still wallpaper, one part of the shell's state (STRUCTURE-AUDIT #7): the picture and
/// where it stands (the live one is `live`).
#[derive(Default)]
pub struct Wall {
    pub picture: Option<Arc<Wallpaper>>,
    /// The first wallpaper is being read: its surface waits for it (no empty first frame, which
    /// cost a second full-screen buffer for good).
    pub pending: bool,
    /// When the wallpaper changes to the folder's next (`wallpaper_every`; counted again from
    /// any wallpaper set).
    pub(crate) next: Option<Instant>,
    /// Which wallpaper is up (counts each new picture; 0: none yet). The still surfaces are
    /// keyed by it, not by the picture in memory, which is let go once every screen shows it.
    pub id: u64,
    /// The picture was let go after every screen showed it (8 MB of RGBA, a second copy of
    /// what the surfaces already hold: the largest part of kestrel's heap, measured
    /// 2026-11-28). A screen that must be drawn again reads it back from its screen-sized
    /// cache file, off the UI thread (`Message::ReloadWallpaper`).
    pub released: bool,
    /// That read is under way.
    pub restoring: bool,
}

/// Pasting, one part of the shell's state (STRUCTURE-AUDIT #7).
#[derive(Default)]
pub struct Pasting {
    /// Clipboard entries queued to paste one after another (`kestrel paste next`).
    pub stack: crate::paste::Stack,
    /// A paste kestrel is making (`app::paste`), and what the island says when its copy lands
    /// ("Pasted 2 of 5") in "Copied"'s place.
    pub said: Option<(Instant, String)>,
    /// The paste being made now (one at a time, until `Message::PasteDone`), and the paste
    /// stack's entry it is, if it is one.
    pub making: Option<crate::paste::Making>,
}

/// The system's switches kestrel holds, one part of the shell's state (STRUCTURE-AUDIT #7):
/// what the Desk's tiles show and the verbs and `kestrel q switches` say.
#[derive(Default)]
pub struct Switches {
    pub dnd: bool,
    pub night_light: bool,
    pub caffeine: bool,
    pub game_mode: bool,
    /// What the night light schedule last decided (it acts only when that changes, so a
    /// switch by hand holds until the next sunset or sunrise).
    pub night_auto: Option<bool>,
    /// What the quiet hours last decided (same rule as `night_auto`).
    pub quiet_auto: Option<bool>,
}

pub struct App {
    /// The system's switches (`Switches`).
    pub switches: Switches,
    /// Pasting (`Pasting`).
    pub paste: Pasting,
    /// The still wallpaper (`Wall`).
    pub wall: Wall,
    /// Dictation as the island shows it (`Dictation`).
    pub dictation: Dictation,
    /// What uses the camera, the microphone and the screen (`Privacy`).
    pub privacy: Privacy,
    /// The config in effect: the file's (`config_file`), plainer in game mode (`game_look`).
    pub config: Config,
    /// The config as the file has it (what Settings changes; game mode never writes it).
    pub config_file: Config,
    pub scheme: Scheme,
    /// The wallpaper's colour seed (the accent comes from it unless one is chosen).
    pub seed: crate::theme::Seed,
    /// The wallpaper's lightest blurred region, the shell's frost is set over
    /// (`theme::material::frost_tint`); none for a live wallpaper with no still.
    pub backdrop: Option<crate::theme::material::Backdrop>,
    pub outputs: Vec<Output>,
    /// Until systemd is told the shell is ready (READY=1, `Type=notify`): the outputs whose
    /// bar's first frame has lit (`latency::tag`). None once told.
    pub first_light: Option<HashMap<u64, std::time::Instant>>,
    roles: HashMap<SurfaceId, (OutputId, Role)>,
    /// Settings, an ordinary window (moved, tiled, closed like any app) while open.
    pub settings_window: Option<SurfaceId>,
    /// What is left of a volume scroll short of a whole notch (`commands::notches`).
    pub volume_scroll: f32,
    pub hypr: hyprland::State,
    pub now: chrono::DateTime<chrono::Local>,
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
    /// A QR code's text kestrel is copying: when, and the text (`copied` announces it as
    /// that code, with Open or Join).
    pub(crate) qr: Option<(Instant, String)>,
    /// The network a QR code's Join is joining: how it ended is said in the island (its card
    /// is gone by then).
    pub(crate) qr_join: Option<String>,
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
    /// When the expanded card closes, the pointer having left it and the island.
    pub expand_grace: Option<Instant>,
    /// The ports this user's programs listen on (the ports module).
    pub ports: Vec<crate::services::ports::Port>,
    /// How many containers run (the containers module).
    pub containers_running: usize,
    /// The coding agents and their repositories' checks (`Coding`).
    pub coding: Coding,
    /// Where `kestrel agent next` came from, while its jump stands (`App::agent_next`).
    /// Where the last jump kestrel made left from (`back.rs`): `kestrel back`, `agent next`
    /// again, the Command surface's "Back to" row. Only a jump that has landed.
    pub back: Option<Back>,
    /// A jump made and not landed yet (Hyprland still shows the window it left): it takes
    /// `back`'s place once it lands (`App::landed`).
    pub jump: Option<Back>,
    /// Windows by recent use, most recent first: a window counts only once it has kept the focus
    /// `DWELL` (`note_focus`), so the pointer crossing windows with `follow_mouse` never
    /// reorders the switcher (niri's 750 ms; LINUX-SHELLS-DEEP top 1).
    pub mru: Vec<String>,
    /// The window focused now and since when (`note_focus`).
    pub focus_since: Option<(String, std::time::Instant)>,
    /// A window kestrel was asked to focus (Alt+Tab let go, a click in the overview, a Command
    /// result): chosen, it counts as used the moment it has the focus, with no dwell
    /// (`note_focus`).
    pub focus_chosen: Option<String>,
    /// The agent triage run under way (`attention::Run`: Super+Enter walking every waiting
    /// agent), none at rest.
    pub(crate) run: Option<attention::Run>,
    /// The wake whose heavy sleep the island said and was pressed (`modules::island::slept`):
    /// not said again.
    pub(crate) sleep_told: Option<std::time::SystemTime>,
    /// Away (idle or locked) and back: the time away the island's return digest sums up
    /// (`attention::Away`, `App::return_digest`).
    pub(crate) away: attention::Away,
    /// Bytes per second down and up (the network speed module).
    pub net_rate: (u64, u64),
    /// How long each app was in front (Settings › Screen time).
    pub screentime: crate::screentime::Tracker,
    /// Break reminders' count of use (`[screentime] break_after_minutes`).
    pub breaks: crate::screentime::Breaks,
    /// A Bluetooth mode switch the user asked for (card, mode, when): until that card's output is
    /// back and in use, the Sound page keeps showing it (see `audio_changed`).
    pub mode_switch: Option<(u32, String, Instant)>,
    /// A level set here last (a slider dragged, a key): the device, the level and when. The
    /// sound server's readings of the steps before it come back behind it; until it has
    /// settled they are not shown, or the slider jumped back and forth under the pointer (the user's
    /// report 2026-11-26). `App::audio_changed`.
    pub level_set: Option<(String, f32, Instant)>,
    /// Players' web cover addresses that could not be fetched: not asked again this session.
    pub art_failed: std::collections::HashSet<String>,
    pub panel: Option<Panel>,
    /// The open panel's own surface (floating style), its kind, and the keyboard mode last
    /// given to it.
    pub panel_surface: Option<(SurfaceId, PanelKind, u8)>,
    /// The size and margins last given to it.
    pub panel_geom: Option<PanelGeom>,
    /// The wheel over the workspaces: lines gathered toward the next step (a touchpad's
    /// pixels come in fractions of a line), and the workspace last asked for and when, so
    /// notches that come before Hyprland answers each go one further.
    pub ws_scroll: (f32, Option<(i32, std::time::Instant)>),
    /// Where its input region was last set (x, y, width, height on the surface).
    pub panel_region: Option<(i32, i32, i32, i32)>,
    /// Where the open panel's card is, as last told to the render thread.
    pub panel_card: Option<crate::render::Card>,
    /// Closed card surfaces, hidden, until `PanelGone` destroys them or keeps them.
    pub closing_panels: Vec<(SurfaceId, crate::render::Card)>,
    /// Panel surfaces another panel took the place of, kept until the new one shows
    /// (`App::hand_over_panel_surface`), and since when.
    pub(crate) handing: Vec<(SurfaceId, Instant)>,
    /// Closed panels' surfaces kept for the next panel, one per output at most
    /// (`App::park_panel_surface`): hidden, taking no input and no keyboard.
    pub(crate) parked: Vec<surfaces::Parked>,
    /// A kept surface given to the open panel: shown once its new place, size, input and
    /// keyboard have gone to the compositor (`Message::PanelReady`); until then it stays as it
    /// was kept (this card).
    pub(crate) panel_waiting: Option<(SurfaceId, crate::render::Card)>,
    /// The notification banner's own card surface on the core (under the island).
    pub(crate) banner: Option<surfaces::CardSurface>,
    /// The island's card surface: its flash grown into what can be done with it
    /// (`shell::bar::island_card`), hung from the island.
    pub(crate) expanded_card: Option<surfaces::CardSurface>,
    /// The island's pop-up over a fullscreen window, on its own surface above the window
    /// (`modules::island::over_fullscreen`, `sync_pop_up_over`).
    pub(crate) pop_up_over: bool,
    /// The shortcuts on screen (`shell::keys`): on (never kept over a restart: a keyboard
    /// reader starting by itself is not wanted), the last shortcut and when, and the strip
    /// that shows them.
    pub keys_on: bool,
    pub keys_shown: Option<(String, Instant)>,
    pub(crate) keys_card: Option<surfaces::CardSurface>,
    /// Capture's floating cards: pinned pictures and the scrolling capture (`floating`).
    pub(crate) floating: floating::Floating,
    /// The island's card's height, measured from its view.
    pub(crate) osd_h: f32,
    /// The panels' surfaces drawn by the render thread.
    pub(crate) panel_host: crate::render::Panels,
    /// A panel was hung on a bar's surface at the last sync (`App::chrome_panel`): its closing
    /// redraws the bar too.
    pub(crate) chrome_was: bool,
    /// Ordinary windows drawn on kestrel's own core (Settings).
    pub(crate) windows: crate::render::Windows,
    /// Settings scrolls its page to the end at its next frame (a rule opened from the
    /// switcher sits there).
    pub(crate) settings_to_end: bool,
    /// The bars drawn on kestrel's own core (`shell::core_bar`).
    pub(crate) bar_host: crate::render::Bars,
    /// The open core panel's height as its view measured in this update (built once per
    /// update: `panels::registry::height` reads it, the same view is committed).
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
    /// When the brightness keys last asked for a level (`brightness`): while their changes
    /// are on the way, the next step goes on from the level asked, not from a reading of an
    /// earlier step (held keys never lose a step).
    pub brightness_asked: Option<Instant>,
    pub media: mpris::State,
    /// Players whose reported length grows while the same thing plays (a browser streaming in
    /// pieces reports the buffered length): their timeline is not shown, being wrong.
    pub length_unreliable: std::collections::HashSet<String>,
    pub tray: tray::State,
    /// The notifications: the list, the passing ones, what is unread (`Notes`).
    pub notes: Notes,
    /// Timers and alarms that rang and wait to be dismissed (the island's slot, `attention`):
    /// glyph, name, what it was.
    pub rung: Vec<(crate::ui::Icon, String, String)>,
    /// The radios switched here, held against their services' older reports (`change::hold`).
    pub asked: change::Asked,
    /// The low-battery warning shown (its id), withdrawn when the charger is plugged in.
    pub battery_note: Option<u32>,
    /// Bluetooth devices warned about a low battery: name -> (the level warned at, 20 or 10;
    /// its notification).
    pub device_low: HashMap<String, (u8, u32)>,
    /// System health (`alerts::low_space`, `alerts::failed_units`): the disk-space notice shown;
    /// the failed units as last read (None until the first reading, which is only remembered),
    /// and the notice shown for each.
    pub disk_note: Option<u32>,
    pub failed: Option<Vec<services::housekeeping::Failed>>,
    pub failed_notes: HashMap<String, u32>,
    /// The restart-needed notice shown after a kernel upgrade (`alerts::restart_needed`).
    pub restart_note: Option<u32>,
    /// The sign-in notification for a network held at its sign-in page: the connection it is
    /// about, and its id while it is shown (`App::captive_portal`).
    pub portal_note: Option<(String, Option<u32>)>,
    /// Software dimming of screens without a settable backlight, 0.3 to 1.
    pub dim: f32,
    /// External monitors that answer DDC/CI, and their brightness (0 to 1) by i2c bus.
    pub ddc: Vec<services::ddc::Display>,
    pub ddc_level: HashMap<u32, f32>,
    pub vpn: vpn::State,
    /// EasyEffects while it runs (`services::easyeffects`): the control centre's tile.
    pub effects: Option<services::easyeffects::State>,
    /// EasyEffects' stream has spoken: it is installed (its tile shows).
    pub effects_seen: bool,
    pub system: services::system::State,
    /// When the island last said the machine ran hot, and that memory was nearly full.
    pub system_told: (Option<Instant>, Option<Instant>),
    /// What the user asked to be told of when it comes (`watch`: a process ending, a port freeing).
    pub watches: Vec<watch::When>,
    pub updates: services::updates::State,
    pub weather: Option<services::web::Weather>,
    /// The last recording announced as saved (each file once).
    pub saved_recording: Option<String>,
    /// The connected AirPods' charge and fit (Apple's accessory protocol).
    pub pods: Option<services::airpods::Pods>,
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
    /// When the main player paused (None while it plays or there is none): the island lets it
    /// go `tok::HOLD_PAUSED` after (`modules::island::music_shown`).
    pub paused_since: Option<std::time::Instant>,
    /// How many tray states arrived (`Message::Tray`).
    pub tray_seen: u64,
    /// How many sound states arrived (`Message::Audio`).
    pub audio_seen: u64,
    pub icons_ready: std::collections::HashSet<String>,
    pub reported_art: HashMap<String, Option<String>>,
    /// The last config.toml mistake reported (so it is said once).
    pub config_error: Option<String>,
    /// `[plugins]` in config.toml as last seen (plugins reload when it changes).
    pub plugin_settings: std::collections::BTreeMap<String, config::PluginSettings>,
    /// config.toml reads asked for, and the newest one applied: a read that answers after a
    /// newer one is dropped.
    pub config_reads: u64,
    pub config_applied: u64,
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
    /// What can be undone (Ctrl+Z, the island's Undo, the Desk's Restore), newest last: the
    /// one stack (`app::undo`). In memory only.
    pub undo: undo::Stack,
    /// The banner's card height, measured from its view (`sync_banner_surface`).
    pub banner_h: f32,
    /// The banners wait for the open surface over their lane, their time still
    /// (`App::banner_waits`, as of the last update).
    pub banner_waiting: bool,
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

/// A still picture read: its seed, the picture, and the colours it gives (seed, scheme).
pub type StillRead = (Seed, Arc<Wallpaper>, (Seed, Scheme));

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
    /// The folder's next wallpaper, chosen off the UI thread (`App::turn_wallpaper`).
    NextWallpaper(std::path::PathBuf),
    /// A still read; or nothing to show, with why when it is a failure to say (none: already
    /// said, a missing file's notice).
    WallpaperLoaded(Result<StillRead, Option<String>>),
    /// Colours worked out off the UI thread (`App::recolour`): the seed used and the scheme.
    Recoloured(Option<(Seed, Scheme)>),
    /// A surface may now be drawn: a panel's is taken over by the render
    /// thread in this update's sync, not at some later one.
    Configured,
    /// A closed card surface's time is up (its card hidden): it is destroyed, or kept for the
    /// next panel after a handover (`App::handed_over`).
    PanelGone(SurfaceId),
    /// A kept panel surface's new place, size, input and keyboard were sent: the open panel
    /// shows on it now (`App::panel_waiting`).
    PanelReady(SurfaceId),
    /// A pointer or key event on one of kestrel's surfaces, and
    /// where the pointer is on it.
    CoreInput(
        SurfaceId,
        kestrel_runtime::Event,
        Option<kestrel_runtime::Point>,
    ),
    /// A bar item pressed: where it leads (`modules::Info::opens`), opened under the item
    /// (its box on output `OutputId`'s bar), or closed when it shows there already
    /// (`App::open_route`).
    Open(panels::registry::Route, OutputId, Rectangle),
    /// A key while the bar has the keyboard: the arrows and Tab move along it, Esc leaves.
    BarKey(Option<panels::Key>),
    /// Opens Settings > Windows on the rule for an app (its window class).
    RuleFor(String),
    Close,
    Dispatch(crate::services::compositor::Action),
    /// The window Alt+Tab chose (`kestrel switch done`), focused: no jump (app/back.rs).
    Switched(String),
    /// The wheel or touchpad over the workspaces (lines, touchpad pixels at 40 a line).
    WorkspaceScroll(f32),
    /// A device connected, disconnected, paired or forgotten as asked, or why not.
    DeviceDone(String, Result<(), String>),
    /// A change to the system (panels, the bar's buttons, Settings, IPC all ask this way).
    Change(Change),
    /// A join ended: the network and how.
    NetDone(String, Result<(), String>),
    /// Ends the screen recording shown (the recorder in Hyprland's state when pressed).
    StopRecording,
    CancelDictation,
    /// A recording to start (what: screen, region, window) with this sound source, once it is
    /// known (`App::record`).
    RecordWith(crate::api::Area, Option<String>),
    /// A screenshot taken (`App::screenshot`): its PNG, and where it was saved if it was.
    Shot(Result<capture::Taken, String>),
    /// The picker's screen and windows read (`App::pick`).
    Picked(std::sync::Arc<crate::panels::picker::Ready>),
    /// The screen-share dialog's pictures are in (`App::share_pick`).
    ShareReady(ShareReady),
    /// Open this picture in the screenshot editor (the island card's "Edit").
    EditPicture(std::path::PathBuf),
    /// The picture is read for the editor (`App::markup_open`), or why not.
    MarkupReady(Result<std::sync::Arc<crate::panels::markup::Loaded>, String>),
    /// The editor's picture made (`App::markup_message`): its PNG, and where it was saved
    /// (none: to be copied), or why not.
    MarkupMade(Result<(Vec<u8>, Option<std::path::PathBuf>), String>),
    /// A part of a screen chosen in the picker, the picker gone from it: its picture taken
    /// (`App::shoot_area`): the output, the part, the screen's logical size, and what it is
    /// for (`Purpose::Shot` or `Purpose::Portal`).
    ShootArea(
        String,
        crate::panels::picker::Area,
        (f32, f32),
        crate::panels::picker::Purpose,
    ),
    /// The part chosen for its text (or its QR code: `true`), the picker gone: read it
    /// (`App::read_area`).
    ReadArea(String, crate::panels::picker::Area, (f32, f32), bool),
    /// The text read off the screen, or why there is none.
    TextRead(Result<String, String>),
    /// The QR code read off the screen (its text), or why there is none.
    QrRead(Result<String, String>),
    /// Join the Wi-Fi network a QR code read gives (its card's Join).
    JoinCode(services::qr::Wifi),
    /// The screen captured for picking a colour (`App::pick_colour`).
    PickAt(std::sync::Arc<capture::PickAt>),
    /// The live colour picker's newest picture of the screen around the pointer.
    ColourSample(services::screenshot::Sample),
    /// Copy a colour as this text (one of its formats), announced as that colour
    /// (`App::copy_colour`).
    CopyColour(crate::panels::picker::colour::Rgb, String),
    /// The break reminder answered: Snooze (`true`, asked again in ten minutes) or Done.
    Break(bool),
    Panel(panels::Message),
    /// A command line that came as text: a `kestrel:` mouse action from config.toml, or one
    /// the user typed (the launcher), read by `api::parse` (`App::ipc`). The shell's own
    /// buttons send `Command`.
    Ipc(String),
    /// A command, read (from the socket, or a typed one of the shell's own).
    Command(crate::api::Command),
    /// A question from the socket, by its number (`ipc::answer`).
    Asked(u64, crate::api::Question),
    /// `kestrel subscribe`: a client that hears the events of its topics (`api::event`).
    Subscribe(crate::api::event::Subscriber),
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
    /// The running kernel replaced by an upgrade, or not (`services::upgrade`).
    RestartNeeded(Option<services::upgrade::Kernel>),
    /// The keyboard backlight's key changed it: level, top.
    KeyboardLight(i32, i32),
    /// The laptop screen's backlight changed, by anyone: its level read back (0..1).
    Backlight(f32),
    Media(mpris::State),
    /// A player state whose covers were decoded off the UI thread (`Media`), with the number
    /// of the `Media` it came from: applied only if no newer one arrived meanwhile.
    MediaReady(u64, mpris::State),
    Tray(tray::State),
    Notification(notifications::Event),
    /// A new notification whose icon and picture are prepared (`App::notification`).
    /// A notification prepared, as update number `.0` (`App::notes_pending`).
    NotificationReady(u64, Box<notifications::Notification>),
    /// Open a tray item's menu (under the icon, when its bounds are known).
    /// Open the tray panel on an item's menu, or (None) on the list of every item.
    TrayMenu(Option<tray::Item>, OutputId, Option<Rectangle>),
    /// Scroll on the status cluster.
    VolumeStep(f32),
    Expire(Instant),
    /// The ports listened on changed.
    Ports(Vec<crate::services::ports::Port>),
    /// How many containers run changed.
    Containers(usize),
    /// Asked to be told once when something comes (a process ends, a port frees: `watch`).
    TellWhen(watch::Ask),
    /// It came, or never will (`watch::Came`).
    Told(watch::Came),
    /// The agents' sessions as they are now.
    Agents(services::agents::Snapshot),
    /// The repositories' checks as they are now (`services::ci`).
    Ci(services::ci::Snapshot),
    /// Go to the window agent session `id` runs in (its bar item, its notification, the
    /// Desk), keeping the window it leaves to come back to (`kestrel back`, app/back.rs).
    FocusAgent(services::agents::SessionId),
    /// The island's word on the last sleep's drain pressed: not said again
    /// (`modules::island::slept`).
    SleepTold,
    /// The island's return digest pressed: read, not said again (`modules::island::digest`).
    DigestRead,
    /// The network's speed now (down, up).
    NetRate((u64, u64)),
    /// Away from the computer (no input for a while), or back.
    Away(bool),
    /// Caffeine as `kestrel idle` holds it (None: it is not running, so nothing holds it).
    CaffeineHeld(Option<bool>),
    /// A change to the screen's tint (night light, its warmth, dimming) answered. On a failure
    /// the tint's values went back (`toggles`), so does what is shown, and `what` and why are
    /// said: before, night light showed on while nothing was tinted.
    TintDone(&'static str, Result<(), String>),
    /// Memory is short (`services::pressure`): caches let go.
    Pressure,
    /// The pointer arrived over the island (true) or left it.
    IslandHover(bool),
    /// The pointer arrived over the island's expanded card (true) or left it.
    CardHover(bool),
    /// A click on the island's pop-up: opens it into its card, or closes the card.
    ExpandOsd,
    /// Something asked of the timer, stopwatch or alarms (`crate::clocks`).
    Clock(crate::clocks::Ask),
    /// The timer, stopwatch or alarm in the island pressed: their home, Desk › Now, opens.
    ClockCard(crate::clocks::Which),
    /// The wall clock reached a timer's end or an alarm.
    ClocksDue,
    /// A time shown moved on (the recording's, a timer's, the stopwatch's, an agent's): what
    /// shows it is drawn again.
    Tick,
    /// The system's fonts are in (`kestrel_scene::text`): everything is laid out and drawn
    /// again, text that needed a fallback font getting it.
    FontsReady,
    /// An app the system closed because memory ran out (`housekeeping::apps_killed`).
    AppKilled(String),
    /// The machine went to sleep or woke, or its lid closed or opened (`logind::changes`):
    /// told to the scripts (`api::Event::Session`).
    Session(services::logind::Change),
    /// A program of the user's crashed (`housekeeping::apps_crashed`).
    AppCrashed(services::housekeeping::Crash),
    /// Several messages in order (e.g. focus a window, then close the panel).
    Batch(Vec<Message>),
    /// Ctrl+V in a field on surface `.0`: the clipboard asked off the UI thread.
    Paste(SurfaceId),
    /// Its text came (none: nothing to paste, said in the log by the clipboard).
    Pasted(SurfaceId, Option<String>),
    /// The text selected in the app in front, read for `kestrel open command --selection` (or
    /// why it was not).
    Selected(
        Result<String, String>,
        Option<crate::panels::command::Scope>,
    ),
    /// What runs, read whole for Command to open on it (`command::running::read_all`).
    RunningRead(Box<crate::panels::command::running::Read>),
    /// The machine, read for the Desk to open on its System page under that button
    /// (`desk::system::ask`).
    MachineRead(Box<crate::services::system::Detail>, OutputId, Rectangle),
    /// `kestrel paste queue` with no entry named: the newest one, found off the UI thread
    /// (none: the history is empty).
    PasteQueue(Option<u64>),
    /// kestrel's paste (`app::paste`) has ended: done, or why not. Only then is the next one
    /// made, and a paste stack's entry counted as pasted.
    PasteDone(Result<(), crate::paste::NotPasted>),
    /// Something asked for could not be done: what, and why, said on the island where the
    /// user acted (never a silent nothing, never a second way: QA 2026-12-05).
    Failed(String, String),
    /// A change the system refused: what was shown before it is put back (`change::Was`;
    /// its service says nothing when nothing changed, so the switch stood wrong), and what
    /// failed and why is said as `Failed` says it.
    Refused(change::Was, String, String),
    /// Something to say that came from work done off the shell's turn (an agent's notice,
    /// planned before it is carried out): `App::say`.
    Say(Box<Said>),
    /// Ctrl+Z on a kestrel surface, or the island's Undo: the last thing done put back
    /// (`app::undo`).
    Undo,
    /// An undo ended: None done, or why it stopped and what is left of it to undo again.
    Undone(Option<(String, undo::Undo)>),
    /// systemd's watchdog: the update loop is alive (watchdog.rs).
    Alive,
    /// A bar's first frame lit (`latency::first_lit`): its output's tag, and when.
    FirstLit(u64, std::time::Instant),
    /// A command from the socket whose sender said when it started (`kestrel-msg`'s stamp):
    /// handled as `Command`, and a panel it opens is measured to the screen from then.
    Sent(std::time::Instant, crate::api::Command),
    Vpn(vpn::State),
    /// EasyEffects started, quit or changed (None: not running).
    Effects(Option<services::easyeffects::State>),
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
    /// The keyring gave the history key (`services::vault::keys`), or why it did not.
    HistoryKey(Result<services::vault::Key, String>),
    /// The notification history as saved, read with the key (or why it can't be).
    HistoryRead(Result<Option<crate::history::Kept>, String>),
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
    /// An app asks for a screenshot or a colour off the screen (the portal's Screenshot), or
    /// took its question back.
    ScreenshotAsk(services::screenshot_portal::Event),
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
    /// Dictation started listening, began turning speech into text, or ended; its microphone's
    /// level while it listens; a session ended in a way worth saying.
    Dictation(services::dictation::Event),
    /// The apps the screen is shared with changed.
    ScreenShared(Vec<String>),
    /// The visualiser's listener is alive (its stream yields nothing: the bars read
    /// `services::level::latest` each frame).
    Level,
    ReloadWallpaper,
    /// The live wallpaper (`app::live`): loaded, its clip opened, its threads' news.
    Live(live::Msg),
    /// A shortcut pressed (`services::keys`), shown on screen.
    Key(String),
    /// The shortcut's time on screen checked (it goes after `shell::keys::HOLD`).
    KeysTick,
}

/// The config in effect in game mode: nothing but what is needed, drawn plainly (the user's call
/// 2026-11-25): the whole bar (no pills or bubbles floating over the game), the black look (no
/// frost), square corners (`[look] radius` 0; `compositor::set_square` squares the pills and
/// circles too) and no visualiser. Out of game mode, the file's config as it is.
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
    // Read as a save is: its mistakes are said once the shell is up (`say_config`), not only
    // in the journal.
    let read = config::read();
    let config_file = match &read {
        Ok(r) => r.config.clone(),
        Err(_) => config::load(),
    };
    // Game mode survives a shell restart (Hyprland keeps its effects off meanwhile). Never in
    // the tests: the flag is the live session's, and it turned the look's globals plain for
    // every test run while the user played.
    let game = !cfg!(test) && game_mode_flag().is_some_and(|f| f.is_file());
    let config = game_look(config_file.clone(), game);
    crate::look::apply(&config);
    let mut app = App {
        // Kestrel's own switches come back as they were (state.toml); see `boot`.
        switches: Switches {
            dnd: crate::state::get(|s| s.toggles.dnd),
            night_light: toggles::night_light() || crate::state::get(|s| s.toggles.night_light),
            caffeine: crate::state::get(|s| s.toggles.caffeine),
            game_mode: {
                kestrel_scene::compositor::set_square(game);
                game
            },
            ..Switches::default()
        },
        paste: Pasting::default(),
        wall: Wall {
            pending: config.wallpaper.is_some(),
            ..Wall::default()
        },
        dictation: Dictation::default(),
        privacy: Privacy::default(),
        scheme: Scheme::default(),
        seed: crate::theme::Seed::default(),
        backdrop: None,
        outputs: Vec::new(),
        first_light: Some(HashMap::new()),
        roles: HashMap::new(),
        hypr: hyprland::State::default(),
        now: chrono::Local::now(),
        settings_window: None,
        volume_scroll: 0.0,
        saved_recording: None,
        panel: None,
        panel_surface: None,
        panel_geom: None,
        ws_scroll: (0.0, None),
        panel_region: None,
        panel_card: None,
        handing: Vec::new(),
        parked: Vec::new(),
        panel_waiting: None,
        closing_panels: Vec::new(),
        banner: None,
        expanded_card: None,
        pop_up_over: false,
        keys_on: false,
        keys_shown: None,
        keys_card: None,
        floating: floating::Floating::default(),
        osd_h: 0.0,
        panel_host: crate::render::Panels::default(),
        chrome_was: false,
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
        brightness_asked: None,
        media: mpris::State::default(),
        length_unreliable: std::collections::HashSet::new(),
        tray: tray::State::default(),
        // Read once the keyring gives the history key (`Message::HistoryKey`).
        notes: Notes::default(),
        rung: Vec::new(),
        asked: Default::default(),
        battery_note: None,
        device_low: HashMap::new(),
        disk_note: None,
        failed: None,
        failed_notes: HashMap::new(),
        restart_note: None,
        portal_note: None,
        dim: toggles::dim_level(),
        ddc: Vec::new(),
        ddc_level: HashMap::new(),
        vpn: vpn::State::default(),
        effects: None,
        effects_seen: false,
        system: services::system::State::default(),
        system_told: (None, None),
        watches: Vec::new(),
        updates: services::updates::State::default(),
        weather: services::web::cached_weather(),
        pods: None,
        panel_keys: true,
        bar_keys: None,
        settled_art: HashMap::new(),
        media_seen: 0,
        paused_since: None,
        tray_seen: 0,
        audio_seen: 0,
        icons_ready: Default::default(),
        reported_art: HashMap::new(),
        config_error: None,
        plugin_settings: config_file.plugins.clone(),
        config_reads: 0,
        config_applied: 0,
        lua_bar: crate::lua::Bar::default(),
        chips: HashMap::new(),
        flash: None,
        touched: Touched::ALL,
        dirty: Touched::ALL,
        last_kind: crate::guard::Kind::of(&format_args!("Boot")),
        syncs: 0,
        measured: Default::default(),
        toasts: Vec::new(),
        undo: undo::Stack::default(),
        banner_h: 0.0,
        banner_waiting: false,
        toast_last: None,
        osd: None,
        live: live::State::default(),
        lives: crate::render::Lives::default(),
        stills: crate::render::Stills::default(),
        after_close: None,
        shot: None,
        colour: None,
        qr: None,
        qr_join: None,
        toast_hover: None,
        island_hover: false,
        card_hover: false,
        osd_expanded: false,
        clocks: crate::state::get(|s| s.clocks.clone()),
        expand_grace: None,
        ports: Vec::new(),
        containers_running: 0,
        coding: Coding::default(),
        back: None,
        jump: None,
        mru: Vec::new(),
        focus_since: None,
        focus_chosen: None,
        run: None,
        sleep_told: None,
        away: attention::Away::default(),
        net_rate: (0, 0),
        screentime: crate::screentime::Tracker::default(),
        breaks: crate::screentime::Breaks::default(),
        mode_switch: None,
        level_set: None,
        art_failed: Default::default(),
        config,
        config_file,
    };
    let load = load_wallpaper(&app.config);
    // Monitors whose brightness can really be set (DDC/CI), found once.
    let ddc = Task::perform(services::ddc::displays(), Message::Ddc);
    let emoji = panels::command::warm_emoji();
    // Put back what was on before the restart: the tint runs as its own service and is only
    // told again (or started, if it was not). Caffeine is kestrel idle's own (it outlives the
    // shell), and its answer is shown (`Message::CaffeineHeld`).
    let night = if app.switches.night_light {
        let k = app.config.night_light_temperature;
        Task::perform(toggles::set_night_light(true, k), |r| {
            Message::TintDone("Night light not on", r)
        })
    } else {
        Task::none()
    };
    // The clipboard history, read once now so its panel opens on it at once.
    let clips = Task::perform(panels::clipboard::clip_list(), |c| {
        Message::Panel(panels::Message::Command(panels::command::Message::Clips(c)))
    });
    // A cursor size chosen in Settings: put back over the session's own (set before kestrel).
    let cursor = match app.config.cursor_size {
        Some(n) => Task::future(crate::hypr_settings::apply_cursor(n)).discard(),
        None => Task::none(),
    };
    // Hyprland's settings.lua from the config in effect, at start too: a new kestrel's own
    // lines (its errors said in the island, not Hyprland's red bar) reached it only after the
    // next config.toml change. Written only when its text changes; Hyprland reloads it itself.
    crate::hypr_settings::write_lua();
    // The wallpaper picker's thumbnails and the shortcuts list, read now so their first open
    // is already full.
    let warm = Task::batch([
        panels::wallpaper::preload(&app.config)
            .map(|m| Message::Panel(panels::Message::Wallpaper(m))),
        // The launcher's apps read once at start, so even its first open is instant.
        panels::command::reload().map(|m| Message::Panel(panels::Message::Command(m))),
    ]);
    // config.toml's mistakes at start, said as a save's are (critique A21: journal-only).
    match &read {
        Ok(r) => app.say_config(None, &r.mistakes, &r.unknown),
        Err(e) => app.say_config(Some(e), &[], &[]),
    }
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
            load,
            ddc,
            night,
            clips,
            cursor,
            warm,
            emoji,
            // Hyprland's version, said once when kestrel is not made for it (`kestrel health`
            // shows it either way).
            Task::perform(services::hyprland::version::check(), |r| match r {
                Ok(_) => Message::Batch(Vec::new()),
                Err(why) => Message::Failed("Hyprland".into(), why),
            }),
            // The power menu's one-time restarts (into Windows, the BIOS setup), known before
            // it first opens.
            Task::future(services::logind::boot_choices_read()).discard(),
            crate::render::priority(true),
        ]),
    )
}

/// The bar surface's height: the bar and room for the frame's corners under it.
pub(crate) const BAR_SURFACE: f32 = tok::BAR + 32.0;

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
///
/// The render threads it commits to are woken once it is done (`kestrel_scene::deferred_wakes`):
/// woken mid-sync on a busy machine, one took this thread's CPU for its frame while the rest
/// of the sync waited.
pub fn sync(app: &mut App) -> Task<Message> {
    let kind = crate::guard::Kind::of(&format_args!("Sync({}", app.last_kind.as_str()));
    kestrel_scene::deferred_wakes(|| crate::guard::timed(&kind, || sync_measured(app)))
}

/// When the input `msg` carries happened, if it is one measured to the screen: a command
/// whose sender stamped it, a press on one of the shell's surfaces (`kestrel_runtime::last_press`).
fn input_time(msg: &Message) -> Option<Instant> {
    use kestrel_runtime::{Event, keyboard, mouse};
    match msg {
        Message::Sent(at, _) => Some(*at),
        Message::CoreInput(
            _,
            Event::Mouse(mouse::Event::ButtonPressed(_))
            | Event::Keyboard(keyboard::Event::KeyPressed { repeat: false, .. }),
            _,
        ) => Some(kestrel_runtime::last_press().unwrap_or_else(Instant::now)),
        _ => None,
    }
}

impl App {
    /// The panel open now, if one is.
    fn panel_shown(&self) -> Option<PanelKind> {
        self.panel.as_ref().filter(|p| p.open).map(|p| p.kind)
    }
}

fn update_measured(app: &mut App, msg: Message) -> Task<Message> {
    // A failure is told once, as what it did: only a part switched off needs a restart.
    for f in crate::guard::take_unreported() {
        use crate::guard::Fault;
        let (title, after) = match f.fault {
            Fault::SwitchedOff => (
                "Part of kestrel stopped",
                "The rest keeps working; restart kestrel to try it again.",
            ),
            Fault::EventDropped => (
                "An event was dropped",
                "That one event was not handled; everything keeps running.",
            ),
            Fault::SurfaceKept => (
                "A view could not be drawn",
                "It keeps what it showed and is drawn again at the next change.",
            ),
            Fault::NotStarted => (
                "A surface could not start",
                "It stays blank; kestrel tries it again a few times a minute.",
            ),
        };
        app.say(Said::Fault(
            f.fault,
            Notice::new(title, format!("{}. {after}", f.what)),
        ));
    }
    let before = [
        app.privacy.camera.clone(),
        app.audio.recording.clone(),
        app.privacy.screen.clone(),
    ];
    // An input that opens a panel: the card's first frame is measured to the screen from the
    // input's own time (`latency`: the key's or button's, or kestrel-msg's start).
    let input = input_time(&msg);
    let open = app.panel_shown();
    let update = Instant::now();
    app.touched = Touched::ALL;
    let task = crate::guard::isolate("Handling an event", || update_inner(app, msg), Task::none);
    crate::guard::phase("handler");
    if let Some(at) = input
        && app.panel_shown().is_some_and(|k| Some(k) != open)
    {
        app.panel_host.mark_opening(kestrel_scene::Mark {
            what: crate::latency::PANEL_OPEN,
            tag: 0,
            input: at,
            update,
        });
    }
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
    // A new song's lyrics, ready before Desk › Now opens (`panels::media::prefetch`).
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
    let fp = crate::history::fingerprint(&app.notes.list);
    if fp != app.notes.saved {
        if app.notes.saved != 0 {
            crate::history::save(&app.notes.list);
        }
        app.notes.saved = fp;
    }
    let before = app.toasts.len();
    let (notes, passing) = (&app.notes.list, &app.notes.passing);
    // While the screen is shared, only urgent ones stay out: a banner already showing when the
    // sharing started goes back into the list (`App::sharing_quiet`).
    let sharing = app.sharing_quiet();
    app.toasts.retain(|t| {
        notes
            .iter()
            .chain(passing)
            .any(|n| n.id == t.id && (!sharing || n.urgency >= 2))
    });
    if app.toasts.len() != before || app.toasts.is_empty() {
        app.settle_toasts();
    }
    // A banner whose lane an open surface covers waits in the queue (`registry::Yields::Lane`):
    // its time stands still (`App::expire`), and starts again whole once the lane is clear.
    let waits = app.banner_waits();
    if app.banner_waiting && !waits {
        let now = std::time::Instant::now();
        for t in &mut app.toasts {
            t.until = now + t.secs;
        }
    }
    app.banner_waiting = waits;
    // A transient notification lives only as long as its banner, however the banner went (its
    // time, hidden, the cap of three, a sharing screen, or never shown at all): its app is told
    // it expired, as the spec asks of every notification that goes.
    let toasts = &app.toasts;
    let mut expired = Vec::new();
    app.notes.passing.retain(|n| {
        let shown = toasts.iter().any(|t| t.id == n.id);
        if !shown {
            expired.push(n.id);
        }
        shown
    });
    let task = if expired.is_empty() {
        task
    } else {
        app.notes_changed();
        Task::batch(std::iter::once(task).chain(expired.into_iter().map(|id| {
            Task::future(notifications::closed(id, notifications::Reason::Expired)).discard()
        })))
    };
    // With the last notification gone, the Desk's Notifications page stays and shows its
    // plainly empty state (the Desk holds more than the list).
    task
}

fn sync_measured(app: &mut App) -> Task<Message> {
    let touched = std::mem::replace(&mut app.dirty, Touched::NONE);
    // The live wallpaper's surfaces follow the pause policy's sources after every turn (a
    // window gone fullscreen, the charger, the lock), whatever the update touched.
    let live = app.sync_live();
    app.tell_wallpaper_state();
    // The reads' rows to whoever listens to them (nothing when nobody does).
    app.publish();
    // The selection is read only as private reads are allowed now (the session unlocked, the
    // screen not shared): the one place it is read holds the policy (`clipboard::selection_text`).
    services::clipboard::refuse_selection(app.agents_refused());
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
    // A bar laid out again with its island at another width: what hangs from the island (a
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
        .filter(|p| cards && p.open)
        .map(|p| p.kind);
    let built = open.and_then(|kind| {
        crate::guard::surface(crate::render::Shown::Panel(kind), || {
            let view = crate::app::route::core_view(app, kind);
            app.core_height = Some((kind, app.measured.0.measure(&view, kind.spec().width())));
            // Measured as it is; shown as it stands where it is drawn (its height decides its
            // place): on its own surface (`placed_view`) or on the bar's (`shell::core_bar`).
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
                let v = app.banner_view()?;
                app.banner_h = app.measured.1.measure(&v, TOAST_WIDTH);
                // Measured as it is; shown as it hangs from the island where it is drawn.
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
    // The island's card's view, likewise.
    let mut island_card = cards
        .then(|| {
            crate::guard::surface(crate::render::Shown::IslandCard, || {
                let v = app.island_card_view()?;
                app.osd_h = app.measured.2.measure(&v, app.card_width());
                Some(v)
            })
        })
        .flatten()
        .flatten();
    let (card_surface, keys_surface, panel_surface, surfaces, bar_keyboard) = if shape {
        app.sync_pop_up_over();
        (
            app.sync_island_card(),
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
    let floating_surfaces = if shape {
        app.sync_floating()
    } else {
        Task::none()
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
            .filter_map(|(id, (output, role))| {
                let mut h = std::collections::hash_map::DefaultHasher::new();
                match role {
                    // The live wallpaper's surfaces are its threads' (`render::Lives`).
                    Role::Wallpaper if app.live.current.is_some() => return None,
                    Role::Wallpaper => {
                        // Nothing until the first wallpaper is read (no empty first frame).
                        if app.wall.picture.is_none() && app.wall.pending {
                            return None;
                        }
                        // The plain colour shows only while there is no picture.
                        if app.wall.id == 0 {
                            colour.hash(&mut h);
                        }
                        app.wall.id.hash(&mut h);
                    }
                    Role::Frame(edge) => {
                        // Its material: the colour and whether it is glass (`App::card_look`).
                        let (fill, glass) = app.card_look();
                        (fill.map(f32::to_bits), glass, *edge as u8).hash(&mut h);
                        // The bottom's corners a hung panel lies over.
                        if *edge == crate::ui::shape::Edge::Bottom {
                            app.covers(*output).hash(&mut h);
                        }
                        app.frame().thickness.to_bits().hash(&mut h);
                        app.frame().radius.to_bits().hash(&mut h);
                    }
                    Role::Reserve | Role::Overlay => {}
                    Role::Bar | Role::Panel | Role::Private => return None,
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
            Some(Role::Wallpaper) if app.wall.picture.is_none() && app.wall.released => None,
            // Drawn under a guard: a panic keeps what it shows (None).
            Some(Role::Wallpaper) => crate::guard::surface("The wallpaper", || {
                crate::render::Still::plain(shell::wallpaper(
                    app.wall.picture.as_deref(),
                    app.scheme.base,
                    w,
                    h,
                ))
            }),
            Some(Role::Frame(edge)) => {
                let covers = app
                    .roles
                    .get(&id)
                    .map(|r| app.covers(r.0))
                    .unwrap_or_default();
                crate::guard::surface("The screen frame", || {
                    shell::frame(app.card_look(), app.frame(), edge, covers, w, h)
                })
                .map(|f| f.unwrap_or(crate::render::Still::plain(None)))
            }
            _ => Some(crate::render::Still::plain(None)),
        });
        app.stills = stills;
        // And a surface a still one let go of in this sync becomes live now.
        live_task = app.sync_live();
        // Every screen shows the picture: the copy in memory goes. A screen still waiting for it (plugged in later, resized) has it read
        // back first.
        let walls: Vec<(SurfaceId, u64)> = live
            .iter()
            .filter(|(id, _)| app.roles.get(id).map(|r| r.1) == Some(Role::Wallpaper))
            .copied()
            .collect();
        let all_shown = walls
            .iter()
            .all(|(id, k)| app.stills.shown(*id) == Some(*k));
        if app.wall.picture.is_some() && all_shown && !walls.is_empty() {
            app.wall.picture = None;
            app.wall.released = true;
        } else if app.wall.released
            && app.wall.picture.is_none()
            && !all_shown
            && !app.wall.restoring
        {
            app.wall.restoring = true;
            wallpaper_restore = Task::done(Message::ReloadWallpaper);
        }
    }
    // The panels' cards, on the render thread; a panel on the core with its view. (A closing
    // one is already started: it keeps what it is.)
    let card_surfaces: Vec<_> = app
        .panel_surface
        .zip(app.panel_card)
        .map(|((id, kind, _), m)| match app.panel_waiting {
            // A kept surface given to the panel stays as it was kept until its new place has
            // gone to the compositor (`Message::PanelReady`).
            Some((w, kept)) if w == id => (id, kept, None),
            _ => (id, m, Some(crate::render::Shown::Panel(kind))),
        })
        .into_iter()
        .chain(
            app.banner
                .as_ref()
                .map(|c| (c.id, c.card, Some(crate::render::Shown::Banner))),
        )
        .chain(
            app.expanded_card
                .as_ref()
                .map(|c| (c.id, c.card, Some(crate::render::Shown::IslandCard))),
        )
        .chain(
            app.keys_card
                .as_ref()
                .map(|c| (c.id, c.card, Some(crate::render::Shown::Keys))),
        )
        .chain(app.floating_cards())
        .chain(app.closing_panels.iter().map(|&(id, m)| (id, m, None)))
        // Kept panel surfaces: hidden, their render threads waiting for the next panel.
        .chain(app.parked.iter().map(|p| (p.id, p.card, None)))
        .collect();
    crate::guard::phase("surfaces");
    let mut host = std::mem::take(&mut app.panel_host);
    // The view this sync already built, else (another surface, or one marked by its own
    // input) built now.
    let mut built = built;
    let marked = if !cards && !host.marked() {
        Vec::new()
    } else {
        host.sync_changed(&card_surfaces, cards, |shown| match shown {
            crate::render::Shown::Panel(kind) => match built.take() {
                Some((k, v)) if k == kind => app.placed_view(kind, v),
                _ => app.placed_view(kind, crate::app::route::core_view(app, kind)),
            },
            crate::render::Shown::Banner => banner
                .take()
                .or_else(|| app.banner_view())
                .map(|v| app.hung_from_island(app.banner_hang(), v))
                .unwrap_or_else(kestrel_ui::el),
            crate::render::Shown::IslandCard => island_card
                .take()
                .or_else(|| app.island_card_view())
                .map(|v| app.hung_from_island(app.island_card_hang(), v))
                .unwrap_or_else(kestrel_ui::el),
            crate::render::Shown::Keys => crate::shell::keys::view(
                app.keys_shown.as_ref().map(|(k, _)| k.as_str()),
                app.scheme,
            ),
            crate::render::Shown::Pin(n) => floating::pin_view(app, n),
            crate::render::Shown::Scrolling => floating::scroll_view(app),
        })
    };
    app.panel_host = host;
    // The panel that took another's place shows now: the one it replaced goes, in the same
    // update (kept longer, the two showed together, the overview under the launcher: the user's
    // recording 2026-11-26).
    // Except under a picker drawn on a picture taken with the panel open (a screenshot over a
    // panel): that panel is in the picture, so it stays beneath until the handover's end,
    // while the picker's first frame (a whole screen) is still being drawn. Let go at once,
    // the screen showed a frame without it before the picture came (the user's recording).
    let frozen_picker = app
        .panel_surface
        .is_some_and(|(_, k, _)| k == PanelKind::Picker)
        && app.panels.picker.area().is_some_and(|p| p.frozen.is_some());
    let handed = match app.panel_surface {
        Some((id, ..)) if !app.handing.is_empty() && !frozen_picker && app.panel_host.shows(id) => {
            let gone = std::mem::take(&mut app.handing);
            Task::batch(gone.into_iter().map(|(s, _)| app.handed_over(s)))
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
            let (p, cx) = crate::app::cx::of(app);
            crate::panels::settings::core_window(&p.settings, &cx, w, h)
        });
        app.windows = windows;
    }
    crate::guard::phase("settings");
    // The bars, on the core: each output's bar surface with its view.
    let mut island_moved = false;
    // A panel hung from the bar is drawn on the bar's surface: what changes it changes the bar.
    let chrome_open = app
        .outputs
        .iter()
        .any(|o| app.chrome_panel(o.id).is_some() || !app.chrome_sheets(o.id).is_empty());
    let bars_all = touched.has(Touched::BARS)
        || (touched.has(Touched::PANELS | Touched::SURFACES) && (chrome_open || app.chrome_was))
        || chrome_open != app.chrome_was;
    app.chrome_was = chrome_open;
    if bars_all || app.bar_host.marked() {
        let live: Vec<(SurfaceId, OutputId)> = app.outputs.iter().map(|o| (o.bar, o.id)).collect();
        let mut bars = std::mem::take(&mut app.bar_host);
        // The views this sync built already (measured above), drawn on the bar's surface where
        // they hang from it: never built a second time (a clock tick with the Desk open built
        // it twice, ~8 ms each).
        let mut prebuilt = crate::shell::core_bar::Built {
            panel: built.take().map(|(_, v)| v),
            banner: banner.take(),
            card: island_card.take(),
        };
        let islands = bars.sync_changed(
            &live,
            bars_all,
            |out| app.chrome_of(out),
            |out, w, h| {
                app.output(out)
                    .map(|o| app.bar_view(o, w, h, &mut prebuilt))
            },
        );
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
            card_surface,
            keys_surface,
            floating_surfaces,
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
