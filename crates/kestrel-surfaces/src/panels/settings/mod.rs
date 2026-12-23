//! Settings: kestrel's config.toml without opening it. Every change is written into the file
//! in place (comments kept) and applies at once through the live reload, so this panel and the
//! file never disagree. Opened from the Desk, from Command, or `kestrel toggle
//! settings`.

use super::action::Action as Act;
use super::cx::Cx;
/// Settings' pages are the API's names (`api::names::SettingsPage`), with its sidebar's groups.
pub use crate::api::names::{GROUPS, SettingsPage as Page};
use crate::config;
use crate::panels::action::Change;
use crate::theme::Color;
use crate::theme::Scheme;
use crate::theme::tok;
use crate::ui::{self, Icon};
use kestrel_runtime::Task;

// One file per page (its view and the helpers only it uses); this file keeps the state,
// messages, update, the window's frame and the pieces every page shares.
mod about;
mod access;
mod account;
mod agents;
mod appearance;
mod apps;
mod bar;
mod command;
mod datetime;
mod desk;
mod developer;
mod displays;
mod keyboard;
mod kit;
mod load;
mod mouse;
mod network;
mod notifications;
mod own;
mod plugins;
mod power;
mod privacy;
mod schema;
mod shortcuts;
mod sound;
mod storage;
mod system;
mod update;
mod updates;
mod usage;
mod view;
mod windows;
use about::*;
use access::*;
use account::*;
use agents::*;
use appearance::*;
use apps::*;
use bar::*;
use command::*;
use datetime::*;
use desk::*;
use developer::*;
use displays::*;
use keyboard::*;
pub use load::*;
use mouse::*;
use network::*;
use notifications::*;
use own::*;
#[cfg(any(test, feature = "testing"))]
pub use plugins::shot_plugins;
use plugins::*;
use power::*;
use privacy::*;
use shortcuts::*;
use sound::*;
use storage::*;
use system::*;
pub use update::*;
use updates::*;
use usage::*;
pub use view::*;
use windows::*;

type Action = Act<Message>;

/// The sidebar's width: the longest page name ("Mouse and touchpad") after its icon, and the
/// longest group's name, at their roles.
const SIDEBAR: f32 = 208.0;
/// The pages' reading width, however wide the window (rows stretched over a screen read badly).
const READING_W: f32 = 760.0;

/// Every page, in the sidebar's order (the screen checks draw each).
#[cfg(any(test, feature = "testing"))]
pub fn every_page() -> Vec<Page> {
    Page::all().collect()
}

/// A table of config.toml and its keys shown as generated rows (`schema`).
pub(super) type Keys = (&'static [&'static str], &'static [&'static str]);

/// Every generated table of keys, by where it shows; `schema`'s test checks each key has a
/// control and a title. A key of config.toml not named here has no row: set by hand only (the
/// frame, the corners' scale, a live wallpaper's pauses and rate, the GPU: docs/CUSTOMIZE.md).
pub(super) const BAR_KEYS: Keys = (&["bar"], &["style"]);
pub(super) const WORKSPACES: Keys = (&[], &["workspaces"]);
pub(super) const LOOK_KEYS: Keys = (&[], &["material", "wallpaper_every", "theme_apps"]);
pub(super) const WEATHER_KEYS: Keys = (&[], &["weather_units"]);
pub(super) const CLOCK: Keys = (
    &["clock"],
    &["format", "date", "seconds", "week_starts_sunday"],
);
pub(super) const NOTIFY: Keys = (
    &["notifications"],
    &["sound", "banner", "quiet_while_sharing", "health"],
);
pub(super) const SOUND_KEYS: Keys = (
    &["sound"],
    &["step", "max", "alerts", "feedback", "screenshot"],
);
pub(super) const SAVER: Keys = (&["power"], &["saver_at"]);
pub(super) const IDLE: Keys = (
    &["idle"],
    &["lock", "screen_off", "suspend", "dim", "lock_before_sleep"],
);
pub(super) const IDLE_BATTERY: Keys = (&["idle", "on_battery"], &["lock", "screen_off", "suspend"]);
pub(super) const BREAKS: Keys = (&["screentime"], &["break_after_minutes", "break_minutes"]);
pub(super) const AGENTS: Keys = (
    &["agents"],
    &["allow_notifications", "allow_clipboard", "projects_dir"],
);
pub(super) const AGENT_TELL: Keys = (&["agents"], &["waiting", "failed", "done"]);
pub(super) const COMMAND_KEYS: Keys = (&["command"], &["fallbacks"]);
#[cfg(test)]
pub(super) const GENERATED: [Keys; 14] = [
    BAR_KEYS,
    WORKSPACES,
    LOOK_KEYS,
    WEATHER_KEYS,
    CLOCK,
    NOTIFY,
    SOUND_KEYS,
    SAVER,
    IDLE,
    IDLE_BATTERY,
    BREAKS,
    AGENTS,
    AGENT_TELL,
    COMMAND_KEYS,
];

/// The app icons in Settings' lists: notifications (an app per row) and window rules.
pub const NOTIFIER_ICON: f32 = 18.0;
pub const RULE_ICON: f32 = 20.0;
/// An app beside its name: Default apps and Startup apps (`defaults::app_chip_core`).
pub const APP_CHIP_ICON: f32 = 18.0;
/// An app playing or recording sound, in the Sound page's lists.
pub const AUDIO_APP_ICON: f32 = 20.0;

/// A level of Settings (docs/ARCHITECTURE-FRONTEND-2026-12-15.md §1.2), holding what it is: a
/// page (a sidebar entry is the root, a page under it one level up), the search typed over the
/// pages, and what is opened in a page over its rows, newest last. Esc and a sub-page's ‹ pop it
/// (`Message::Back`); with only the page left, the window stays (a window, not a panel).
#[derive(Clone, Debug, PartialEq)]
pub(super) enum Route {
    Page(Page),
    /// The search typed: the pages found and every searched page's matching settings.
    Search(String),
    /// A list to choose from, open under its row.
    Choose(Choice),
    /// About: the computer's new name being typed.
    Rename(String),
    /// Account: the full name being typed.
    FullName(String),
    /// Command: the quicklink or snippet being edited (`command::Editing`).
    Entry(command::Editing),
    /// Windows: an app's rule open for editing.
    Rule(crate::hypr_settings::WindowRule),
    /// Windows: choosing an app for a new rule, and the search typed for it.
    RuleApp(String),
    /// The bar editor: the module whose options show under it.
    Module(String),
    /// The bar editor: a lane's "+" list.
    BarAdd(usize),
    /// The bar editor: a module card being dragged, and where it would land (lane, place).
    Drag(String, Option<(usize, usize)>),
}

impl Default for Route {
    fn default() -> Self {
        Route::Page(Page::default())
    }
}

/// A list to choose from, open under its row (its dropdown).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Choice {
    /// A generated chooser (`schema`, a plugin's setting), by its dotted path.
    Key(String),
    /// Appearance: the font (0), the monospace font (1) or the pointer (2).
    Look(u8),
    /// Default apps: a kind's apps (by `defaults::KINDS`).
    Default(usize),
    /// Displays: a display's modes.
    Mode(usize),
    /// Quiet hours: the times of its start (0) or its end (1).
    Quiet(u8),
    /// Date and time: the time zones, and the region formats.
    Zone,
    Region,
    /// Keyboard: a layout to add.
    Layout,
    /// Startup apps: an app to add.
    Startup,
}

/// Whether `a` and `b` are levels of one kind (one of each is open at a time: the font list
/// in place of the pointer list, each display's modes in place of another's).
fn same_kind(a: &Route, b: &Route) -> bool {
    use std::mem::discriminant as d;
    match (a, b) {
        (Route::Choose(x), Route::Choose(y)) => d(x) == d(y),
        _ => d(a) == d(b),
    }
}

impl State {
    /// The page shown (the newest page on the back stack).
    pub fn page(&self) -> Page {
        self.nav
            .iter()
            .rev()
            .find_map(|r| match r {
                Route::Page(p) => Some(*p),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// Shown on `page` as if reached by hand: a page under an entry has its entry under it
    /// (`Page::parent`).
    pub fn seed(&mut self, page: Page) {
        self.nav = crate::ui::nav::Stack::seeded(Route::Page(page), |r| match r {
            Route::Page(p) => p.parent().map(Route::Page),
            _ => None,
        });
    }

    /// To `page` from inside the window: what was open over the page left goes with it.
    fn to(&mut self, page: Page) {
        while !matches!(self.nav.top(), Route::Page(_)) && self.nav.pop().is_some() {}
        self.nav.go(Route::Page(page));
    }

    /// `r` opened: in place of the open one of its kind, else over what is open.
    fn put(&mut self, r: Route) {
        match self.nav.find_mut(|x| same_kind(x, &r)) {
            Some(x) => *x = r,
            None => self.nav.go(r),
        }
    }

    /// The newest level `f` picks closed; what it held.
    fn shut(&mut self, f: impl Fn(&Route) -> bool) -> Option<Route> {
        self.nav.remove(f)
    }

    /// List `c` opened under its row (in place of another of its kind).
    pub(super) fn open_list(&mut self, c: Choice) {
        self.put(Route::Choose(c));
    }

    /// The list `f` picks closed.
    pub(super) fn close_list(&mut self, f: impl Fn(&Choice) -> bool) {
        self.shut(|r| matches!(r, Route::Choose(c) if f(c)));
    }

    /// The newest level `f` reads something from.
    fn on<'a, T: ?Sized>(&'a self, f: impl Fn(&'a Route) -> Option<&'a T>) -> Option<&'a T> {
        self.nav.iter().rev().find_map(f)
    }

    /// The search typed (empty: none).
    pub(super) fn query(&self) -> &str {
        self.on(|r| match r {
            Route::Search(q) => Some(q.as_str()),
            _ => None,
        })
        .unwrap_or_default()
    }

    /// Whether the list `c` is open.
    pub(super) fn chosen(&self, c: &Choice) -> bool {
        self.nav
            .iter()
            .any(|r| matches!(r, Route::Choose(x) if x == c))
    }

    /// The generated chooser whose list is open (its dotted path).
    pub(super) fn open_key(&self) -> Option<&str> {
        self.on(|r| match r {
            Route::Choose(Choice::Key(k)) => Some(k.as_str()),
            _ => None,
        })
    }

    pub(super) fn rename(&self) -> Option<&str> {
        self.on(|r| match r {
            Route::Rename(t) => Some(t.as_str()),
            _ => None,
        })
    }

    pub(super) fn full_name(&self) -> Option<&str> {
        self.on(|r| match r {
            Route::FullName(t) => Some(t.as_str()),
            _ => None,
        })
    }

    pub(super) fn entry_edit(&self) -> Option<&command::Editing> {
        self.on(|r| match r {
            Route::Entry(e) => Some(e),
            _ => None,
        })
    }

    pub(super) fn rule_edit(&self) -> Option<&crate::hypr_settings::WindowRule> {
        self.on(|r| match r {
            Route::Rule(e) => Some(e),
            _ => None,
        })
    }

    pub(super) fn rule_pick(&self) -> Option<&str> {
        self.on(|r| match r {
            Route::RuleApp(q) => Some(q.as_str()),
            _ => None,
        })
    }

    pub(super) fn bar_pick(&self) -> Option<&str> {
        self.on(|r| match r {
            Route::Module(id) => Some(id.as_str()),
            _ => None,
        })
    }

    pub(super) fn bar_adding(&self) -> Option<usize> {
        self.nav.iter().rev().find_map(|r| match r {
            Route::BarAdd(lane) => Some(*lane),
            _ => None,
        })
    }

    /// The module card being dragged, and where it would land.
    pub(super) fn bar_drag(&self) -> Option<(&str, Option<(usize, usize)>)> {
        self.nav.iter().rev().find_map(|r| match r {
            Route::Drag(id, at) => Some((id.as_str(), *at)),
            _ => None,
        })
    }
}

#[derive(Default)]
pub struct State {
    /// A page asked for whose reads are on their way: the page shown until then stays, so the
    /// new one appears whole in one frame (it showed "Reading the date and time…" over its
    /// rows, then jumped when the read landed: AUDIT-SURFACES §3 #13, "read before paint").
    /// And whether it comes from the sidebar (`seed`: its back stack from the declared parents)
    /// or from inside a page (`to`: one more on the stack).
    arriving: Option<(Page, bool)>,
    /// Its back stack (`Route`): the page, the search, what is open over the page.
    nav: crate::ui::nav::Stack<Route>,
    /// The custom accent's hue while its slider is dragged.
    accent_hue: Option<f32>,
    /// The custom accent as being typed (kept in the config once it is a colour).
    accent_typed: Option<String>,
    /// Generated text rows' words while typed, by their dotted path (`schema`).
    typed: std::collections::HashMap<String, String>,
    /// Agents: the Claude Code folders and how connected each is (None: being read).
    agent_folders: Option<Vec<crate::agent_setup::Folder>>,
    /// config.toml as last read, for the modules' options.
    doc: toml::Table,
    /// Why config.toml couldn't be read or parsed (its line and what is wrong): said on the
    /// Bar page instead of the modules' options.
    doc_why: Option<String>,
    city: String,
    /// The city typed is being looked up (Open-Meteo's geocoding).
    finding_city: bool,
    /// Installed plugins, read when the panel opens.
    plugins: Plugins,
    /// About this computer, read when its page opens, and its battery's wear.
    about: Option<crate::services::about::About>,
    health: Option<crate::services::power::Health>,
    /// Date and time, read when its page opens.
    time: Option<crate::services::timedate::State>,
    /// The time zones' list's search.
    zone_query: String,
    /// A system change that did not work, and why.
    error: Option<String>,
    /// Network: the connection online through (settings path, name) and its IP settings as
    /// saved; the same being edited; the hotspot (running: as NetworkManager keeps it).
    ip_for: Option<(String, String)>,
    ip_saved: crate::services::network::IpSettings,
    ip_edit: IpEdit,
    hotspot: Option<crate::services::network::Hotspot>,
    hotspot_edit: (String, String),
    /// Appearance: installed fonts, monospace fonts and cursor themes, with the cursor theme in
    /// use (read when the page opens), and the open list's search.
    look: Option<LookLists>,
    look_query: String,
    /// Privacy: recent files kept (and for how many days, -1 always).
    privacy: Option<(bool, i32)>,
    /// Firmware updates fwupd offers.
    /// Firmware updates, once checked this session (None: not asked; fwupd is a daemon that
    /// stays once started, so it is asked only when the user presses Check).
    firmware: Option<Vec<crate::services::updates::Firmware>>,
    firmware_checking: bool,
    /// Developer: Restart was pressed once.
    restart_armed: bool,
    /// Mouse & touchpad: the pointing devices and the speeds set for them.
    pointers: Vec<String>,
    device_speeds: Vec<crate::hypr_settings::DeviceSpeed>,
    /// Mono audio (None: WirePlumber did not say).
    mono: Option<bool>,
    /// Sound tests under way: the speakers; the microphone (1 recording, 2 playing back).
    speaker_test: bool,
    mic_test: u8,
    /// Region formats: the regions, (language, formats) now, and the list's search.
    regions: Vec<crate::services::region::Region>,
    region_now: (String, String),
    region_query: String,
    /// Default apps: the terminal in use (desktop file id), the installed terminals (id,
    /// name) and terminal editors, read when the page opens.
    terminal: Option<String>,
    terminals: Vec<(String, String)>,
    editors: Vec<&'static str>,
    /// Power: the lid and the power button, as logind has them; the low-battery policy.
    lid: Option<crate::services::power::Lid>,
    low: Option<crate::services::power::LowBattery>,
    /// Windows: the app rules made here, and the installed apps to choose from (read when the
    /// page opens).
    rules: Vec<crate::hypr_settings::WindowRule>,
    rule_apps: Vec<crate::services::apps::App>,
    /// Hyprland's input options as they are now (keyboard, mouse, touchpad pages).
    hypr: std::collections::HashMap<&'static str, crate::hypr_settings::Value>,
    /// Hyprland was asked for them and answered (empty then: it could not be asked).
    hypr_read: bool,
    /// Default apps: the app list, and the app opening each kind now (by `defaults::KINDS`).
    apps: Vec<crate::services::apps::App>,
    defaults: Vec<Option<String>>,
    /// The battery's charging modes and the one in use (where the firmware has them).
    charging: Option<(
        Vec<crate::services::power::Charging>,
        crate::services::power::Charging,
    )>,
    /// A power source's brightness while its slider moves (on battery, 0 to 1): kept when let go.
    source_light: Option<(bool, f32)>,
    /// Displays as shown (and applied), the layout last kept, and a change waiting to be kept
    /// (its number and when it reverts by itself).
    displays: Vec<crate::services::displays::Display>,
    kept: Vec<crate::services::displays::Display>,
    /// Why the screens could not be read (said on the page in their place).
    displays_why: Option<String>,
    pending: Option<(u64, std::time::Instant)>,
    /// Shortcuts: every described bind (read from Hyprland), the ones added here, and one
    /// being made (keys recorded, name, command).
    binds: Vec<(String, Vec<crate::services::hyprland::Bind>)>,
    custom: Vec<crate::hypr_settings::Shortcut>,
    new_keys: Option<String>,
    recording: bool,
    /// The bind (its keys) whose new keys are being recorded.
    rebinding: Option<String>,
    new_name: String,
    new_command: String,
    /// Text size in apps (GTK's scaling factor) as read; None until it is (shown as GTK's own
    /// default, 1).
    text_scale: Option<f32>,
    /// Startup apps, and the search of the list to add one.
    startup: Vec<crate::services::autostart::Entry>,
    startup_query: String,
    /// The user (login, full name, administrator).
    account: Option<(String, String, bool)>,
    /// What fills the home folder (total, biggest entries), measured on the Storage page; and
    /// whether that is under way.
    usage: Option<(u64, Vec<(std::path::PathBuf, u64)>)>,
    measuring: bool,
    /// When the home folder was last measured (it is measured again on a later visit).
    measured: Option<std::time::Instant>,
    /// Filesystems and plugged-in drives (Storage).
    volumes: Vec<crate::services::disks::Volume>,
    /// Why udisks could not list them (said in their place).
    volumes_why: Option<String>,
    /// Screen time's last six days (date, seconds), oldest first.
    usage_week: Vec<(chrono::NaiveDate, u32)>,
    /// Pending updates and whether the AUR was reached, or why they can't be checked (None
    /// while checking).
    updates: Option<Result<(Vec<crate::services::updates::Package>, bool), String>>,
    layout_query: String,
}

/// What Appearance offers: fonts, monospace fonts, cursor themes, and the cursor theme in use
/// now.
#[derive(Clone, Debug, Default)]
pub struct LookLists {
    fonts: Vec<String>,
    monos: Vec<String>,
    cursors: Vec<String>,
    /// Why the fonts / the monospace fonts could not be listed (`look::fonts`): said in their
    /// pickers in place of a list.
    fonts_why: [Option<String>; 2],
    cursor_now: String,
    /// The app and monospace fonts in use now (gsettings: "Geist 11"), shown until one is
    /// chosen here.
    font_now: Option<(String, u32)>,
    mono_now: Option<(String, u32)>,
}

/// "Geist 11" as ("Geist", 11).
fn font_pair(s: &str) -> Option<(String, u32)> {
    let (name, size) = s.trim().rsplit_once(' ')?;
    Some((name.to_string(), size.parse().ok()?))
}

/// IP settings as typed: manual address on, its address and router; custom DNS on, its servers.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct IpEdit {
    manual: bool,
    address: String,
    router: String,
    custom_dns: bool,
    dns: String,
}

impl IpEdit {
    fn from(ip: &crate::services::network::IpSettings) -> Self {
        Self {
            manual: ip.manual.is_some(),
            address: ip.manual.as_ref().map(|m| m.0.clone()).unwrap_or_default(),
            router: ip.manual.as_ref().map(|m| m.1.clone()).unwrap_or_default(),
            custom_dns: !ip.dns.is_empty(),
            dns: ip.dns.join(", "),
        }
    }

    fn settings(&self) -> crate::services::network::IpSettings {
        crate::services::network::IpSettings {
            manual: self.manual.then(|| {
                (
                    self.address.trim().to_string(),
                    self.router.trim().to_string(),
                )
            }),
            dns: if self.custom_dns {
                self.dns
                    .split([',', ' '])
                    .map(str::trim)
                    .filter(|d| !d.is_empty())
                    .map(str::to_string)
                    .collect()
            } else {
                Vec::new()
            },
        }
    }
}

/// Where the second display sits next to the first.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Place {
    Left,
    Right,
    Above,
    Below,
}

#[derive(Clone, Debug)]
pub enum DisplayChange {
    On(bool),
    Mode(u32, u32, f32),
    Scale(f32),
    Rotate(u8),
    Place(Place),
    /// Show another screen's picture (its connector), or its own space again.
    Mirror(Option<String>),
}

/// How long new display settings wait to be kept before going back by themselves.
pub const KEEP_SECS: u64 = 15;

/// Work whose only answer is whether it worked (a setting applied live): nothing comes back on
/// success, `Message::Failed` with `what` and why when it did not. Before, such failures were
/// thrown away (`discard`) and stayed in the log.
fn said(
    what: &'static str,
    work: impl std::future::Future<Output = Result<(), String>> + Send + 'static,
) -> Task<Message> {
    use futures::StreamExt;
    Task::stream(
        futures::stream::once(work)
            .filter_map(move |r| std::future::ready(r.err().map(|why| Message::Failed(what, why)))),
    )
}

/// The installed plugins as `lua::installed` lists them.
pub type Plugins = Vec<crate::lua::Installed>;

#[derive(Clone, Debug)]
pub enum Message {
    /// Something asked of the system did not happen: `what`, and why (said on the island).
    Failed(&'static str, String),
    /// To a page from inside a page (its › rows): one more on the back stack, once what it
    /// shows is read (`Arrived`).
    Page(Page),
    /// A page picked in the sidebar: read first, shown whole (`Arrived`), its back stack from
    /// its declared parents (as `Show`).
    Pick(Page),
    /// Page's reads are in (or `ARRIVE` has passed): it is shown, whole.
    Arrived(Page),
    Query(String),
    City(String),
    /// Enter in the city's field: the place is looked up before it is kept.
    SubmitCity,
    /// What Open-Meteo found for the city typed (its place's name; none; or why it can't be
    /// asked).
    CityFound(String, Result<Option<String>, String>),
    /// Bar layout: a module moved within its section (-1 up, 1 down) or to the next section
    /// (-1 left, 1 right); removed; added (to its home section); the default layout back (the
    /// first press asks); a module's options shown under it (or closed).
    BarMove(String, i32),
    BarSection(String, i32),
    BarRemove(String),
    BarReset,
    /// The bar editor: a module's options shown (or hidden), a card picked up by its grip, the
    /// pointer over a place it would land, let go (Esc instead takes the drag back: `Back`), a
    /// lane's "+" list, adding there.
    BarPick(Option<String>),
    BarDrag(String),
    BarOver(usize, usize),
    BarDrop,
    BarAddOpen(Option<usize>),
    BarAddTo(usize, String),
    Plugin(String, bool),
    /// A module's option (module and option index in `modules::MODULES`) to a value.
    Opt(usize, usize, bool),
    /// About this computer, and its battery's wear (None: no battery).
    About(
        crate::services::about::About,
        Option<crate::services::power::Health>,
    ),
    Time(crate::services::timedate::State),
    Ntp(bool),
    ZonesOpen(bool),
    ZoneQuery(String),
    Zone(String),
    /// A system change ended (then read again).
    Done(Result<(), String>),
    /// Hyprland's input options as read.
    Hypr(std::collections::HashMap<&'static str, crate::hypr_settings::Value>),
    /// An input option to a value: applied at once; kept when `save`.
    HyprSet(crate::hypr_settings::Opt, crate::hypr_settings::Value, bool),
    /// A slider let go: its value is kept.
    HyprKeep(crate::hypr_settings::Opt),
    LayoutsOpen(bool),
    LayoutQuery(String),
    LayoutAdd(String),
    /// An xkb choice (index in `hypr_settings::XKB`) to this option.
    Xkb(usize, String),
    LayoutRemove(String),
    Defaults(Vec<crate::services::apps::App>, Vec<Option<String>>),
    DefaultOpen(Option<usize>),
    /// A kind (index in `defaults::KINDS`) to this app (desktop file id).
    DefaultSet(usize, String),
    /// The battery's charging modes and the one in use, read (None: the firmware has none).
    Power(
        Option<(
            Vec<crate::services::power::Charging>,
            crate::services::power::Charging,
        )>,
    ),
    Charging(crate::services::power::Charging),
    Displays(Result<Vec<crate::services::displays::Display>, String>),
    /// A change to display `i`.
    Display(usize, DisplayChange),
    ModeOpen(Option<usize>),
    /// Keep the new display settings (written to hyprmon.lua) or go back.
    DisplayKeep,
    DisplayRevert,
    /// The time to keep change `n` ran out.
    DisplayTimeout(u64),
    /// The countdown moves.
    DisplayTick,
    Rename(Option<String>),
    Startup(
        Vec<crate::services::autostart::Entry>,
        Vec<crate::services::apps::App>,
    ),
    StartupOn(String, bool),
    StartupRemove(String),
    StartupAddOpen(bool),
    StartupQuery(String),
    StartupAdd(String),
    /// The packages waiting and whether the AUR was reached, or why they can't be checked.
    Updates(Result<(Vec<crate::services::updates::Package>, bool), String>),
    /// Check for updates again.
    CheckUpdates,
    Volumes(Result<Vec<crate::services::disks::Volume>, String>),
    /// Screen time's last six days (date, seconds), oldest first.
    UsageWeek(Vec<(chrono::NaiveDate, u32)>),
    Usage(u64, Vec<(std::path::PathBuf, u64)>),
    Account((String, String, bool)),
    FullName(Option<String>),
    FullNameSubmit,
    /// Choose the account's picture (kestrel's file dialog), then the picture chosen.
    PickPicture,
    Picture(Option<std::path::PathBuf>),
    /// Open a volume in the file manager (mounting it first if needed).
    VolumeOpen(String, Option<String>),
    VolumeEject(String, String),
    /// A volume mounted: open it there.
    Mounted(Result<String, String>),
    RenameSubmit,
    /// Quiet hours on (with these times) or off.
    Quiet(Option<(String, String)>),
    /// Text size in apps chosen: kept and set.
    TextScale(f32),
    /// Text size in apps as read: kept only (the read went through `TextScale`, so opening the
    /// page set the size again each time).
    TextScaleRead(f32),
    /// Hyprland's binds, and the shortcuts kept in config.toml as read by the disk writer
    /// (None: not read, the list stays as it is).
    Binds(
        Vec<(String, Vec<crate::services::hyprland::Bind>)>,
        Option<Vec<crate::hypr_settings::Shortcut>>,
    ),
    Record(bool),
    /// Keys pressed while recording ("SUPER + T").
    Recorded(String),
    /// Change one of the user's binds (its keys now): record the new keys for it.
    Rebind(String),
    NewName(String),
    NewCommand(String),
    AddShortcut,
    /// Add the suggested shortcut `n` (`hypr_settings::SUGGESTED`).
    AddSuggested(usize),
    RemoveShortcut(String),
    CursorSize(u32),
    /// Which end of the quiet hours has its list of times open (0 from, 1 to).
    QuietOpen(Option<u8>),
    /// An app's notifications: shown (0), quiet (1: no banner) or off (2).
    NotifyRule(String, u8),
    /// Network: the primary connection (path, name, IP settings) and the hotspot, read.
    NetRead(
        Option<(String, String, crate::services::network::IpSettings)>,
        Option<crate::services::network::Hotspot>,
    ),
    IpEdit(IpEdit),
    IpApply,
    HotspotEdit(String, String),
    /// Start (with the typed name and password) or stop the hotspot.
    HotspotOn(bool),
    /// The accent: one of the wallpaper's colours ("wallpaper:N"), any colour ("#rrggbb"), or
    /// the wallpaper's own (None).
    Accent(Option<String>),
    /// The custom accent's hue being dragged (shown, not yet kept), then let go (kept).
    AccentHue(f32),
    AccentHueDone,
    /// The custom accent typed as "#rrggbb" (kept once it is a colour).
    AccentHex(String),
    /// Region formats: the regions glibc can make and (language, formats) now; the list
    /// opened or closed; its search; one chosen; back to the language's own.
    Regions(Vec<crate::services::region::Region>, (String, String)),
    RegionOpen(bool),
    RegionQuery(String),
    RegionSet(crate::services::region::Region),
    RegionReset,
    /// Mouse & touchpad: the devices and their speeds, read; a device's speed while dragging
    /// (false) or let go (true).
    Pointers(Vec<String>, Vec<crate::hypr_settings::DeviceSpeed>),
    DeviceSpeed(String, f32, bool),
    /// Mono audio, read or set (WirePlumber).
    Mono(Option<bool>),
    MonoSet(bool),
    /// Sound tests: the speakers (left, right); the microphone (records 3 s, plays it back);
    /// the alert sound at its volume. Each says when it is over.
    SpeakerTest,
    SpeakerDone,
    MicTest,
    MicRecorded(Result<std::sync::Arc<crate::services::sounds::Pcm>, String>),
    MicDone,
    AlertPlay,
    /// Developer: open a file of kestrel's in the default app for it; restart the shell (the
    /// first press asks).
    OpenFile(std::path::PathBuf),
    /// That file is there now: open it.
    OpenMade(std::path::PathBuf),
    Restart,
    /// Firmware updates (fwupd), read; one to install (fwupd's own updater, in the terminal).
    Firmware(Vec<crate::services::updates::Firmware>),
    /// Ask fwupd for firmware updates (only on request: asking starts its daemon).
    CheckFirmware,
    FirmwareUpdate(String),
    /// Run a command in the default terminal (read when pressed), with this window title.
    InTerminal(&'static str, &'static str),
    /// Default apps: the terminal in use, the terminals and the editors installed, read.
    /// The terminal chosen (none: xdg-terminals.list names no installed one), those installed,
    /// the editors.
    Terminals(Option<String>, Vec<(String, String)>, Vec<&'static str>),
    /// Default apps: the terminal (desktop file id) and the editor ($EDITOR).
    TerminalSet(String),
    EditorSet(String),
    /// Privacy: read (remember recent files, days kept).
    Privacy(bool, i32),
    RememberRecent(bool),
    RecentDays(i32),
    /// Clear recent files, at once (undone by the shell's one undo).
    Clear,
    /// Recent files cleared: what the list held (None: there was none), or why not.
    Cleared(Result<Option<Vec<u8>>, String>),
    /// Appearance: the lists, read; a list opened (or closed); its search; a choice from list
    /// 0 to 2; the one size of both fonts.
    Look(LookLists),
    LookOpen(Option<u8>),
    LookQuery(String),
    LookSet(u8, String),
    LookSize(u32),
    /// Power: the low-battery policy (UPower), read; or set (warn at, end action).
    LowBattery(Option<crate::services::power::LowBattery>),
    LowSet(u32, String),
    /// Power: what the lid and the power button do (as logind has it), read; or set.
    Lid(Option<crate::services::power::Lid>),
    LidSet(crate::services::power::Lid),
    /// Windows: the rules and the installed apps, read.
    Rules(
        Vec<crate::hypr_settings::WindowRule>,
        Vec<crate::services::apps::App>,
    ),
    /// Choose an app for a new rule (Some: the search typed), or stop choosing.
    RulePick(Option<String>),
    /// Open an app's rule for editing (made if it has none), or close it.
    RuleOpen(Option<String>),
    /// An app's rule changed: applied and kept.
    RuleSet(crate::hypr_settings::WindowRule),
    RuleRemove(String),
    /// An app's banners sound (false: shown silently).
    NotifySilent(String, bool),
    Profile(crate::services::power::Profile),
    /// Power by source (`[power]`): a source's power mode (true: on battery); its brightness
    /// while dragged (false) or let go (true); brightness following the source or not; the
    /// charge at which power saver turns on (0: never).
    SourceProfile(bool, crate::services::power::Profile),
    SourceLight(bool, f32, bool),
    SourceLights(bool),
    /// Put text on the clipboard (the system report, an address).
    Copy(String),
    /// Read config.toml's module options, or the installed plugins, again (after a change).
    ReadDoc,
    ReadPlugins,
    /// config.toml's module options and the installed plugins, as read.
    Doc(Result<(toml::Table, Plugins), String>),
    /// A change to the system (a radio, the sound, a device), asked of the shell.
    Change(crate::panels::action::Change),
    /// Several, in order.
    Batch(Vec<Message>),
    /// Close Settings' panel (after starting something in a terminal).
    Close,
    /// A key of config.toml set from a generated row (`schema`): its table, its key, the value.
    Set(&'static [&'static str], &'static str, schema::Set),
    /// A generated text row's words while they are typed (by its dotted path), and kept.
    Typed(String, String),
    TypedDone(String),
    /// A generated chooser's list opened (its dotted path) or closed.
    OpenKey(Option<String>),
    /// Agents: the folders read; connect them all (`kestrel agent setup`'s work), and
    /// what it said (its lines, whether all went well).
    AgentFolders(Vec<crate::agent_setup::Folder>),
    AgentSetup,
    AgentSetupDone(Vec<String>, bool),
    /// Command: edit an entry of a list (its array; its id, or a new one), a field typed, keep
    /// it, give up, take one out, and what the file change said.
    EntryOpen(&'static str, Option<String>),
    EntryField(usize, String),
    EntrySave,
    EntryCancel,
    EntryRemove(&'static str, String),
    EntryDone(Result<(), String>),
    /// A list of names in config.toml edited in place (its table, its key, what it holds
    /// unset, the change): `config::change_list`.
    ListEdit(
        &'static [&'static str],
        &'static str,
        Vec<String>,
        crate::config::ListEdit,
    ),
    /// Shown on a page from the sidebar, the search's results or outside (`kestrel settings
    /// <page>`, a row elsewhere that leads here): its back stack its entry and the page,
    /// whichever page was open (`State::seed`).
    Show(Page),
    /// One level back (Esc, a sub-page's ‹): what was opened last goes (a list, a name being
    /// typed, a card dragged, the search), else the page to the one under it; with only the
    /// page left, the window stays (`ui::nav::Stack`).
    Back,
    /// Show the wallpaper picker.
    OpenWallpaper,
    /// Open the Desk on a page: the home of what a Settings row points at (the Wi-Fi networks,
    /// the sound devices and apps).
    Desk(crate::panels::desk::DeskPage),
}

/// A change to the system, asked of the shell.
fn chg(c: crate::panels::action::Change) -> Message {
    Message::Change(c)
}
