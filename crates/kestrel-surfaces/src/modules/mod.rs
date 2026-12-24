//! Bar modules. Every item in the bar is a module: a file in this folder with one `view`, and
//! one entry in `MODULES` (its id as in config.toml, its name and icon in Settings, where it
//! goes by default, its options). `[bar] left/center/right` lists which modules show and in
//! what order; a module not listed is not drawn and the services only it needs never start.
//! The rules every module follows are in docs/BAR.md.

pub mod agents;
pub mod airpods;
pub mod app_name;
pub mod battery;
pub mod bluetooth;
pub mod clock;
pub mod command;
pub mod island;
pub mod kit;
mod lua;
pub mod media;
pub mod netspeed;
pub mod network;
pub mod notifications;
pub mod power;
pub mod privacy;
pub mod running;
pub mod system;
pub mod tray;
pub mod updates;
pub mod volume;
pub mod weather;
pub mod workspaces;

use crate::config::BarConfig;
use crate::panels::PanelKind;
use crate::panels::registry::Route;
use crate::theme::Scheme;
use crate::ui::Icon;

/// The screen a bar is on, as its modules see it: which one, its name (Hyprland's, for the
/// workspaces on it and a fullscreen window over it) and the island's room at rest on it. The
/// shell's output record (`app::Output`: its surfaces and plans) stays the shell's.
#[derive(Clone, Copy, Debug)]
pub struct Screen<'a> {
    pub id: kestrel_runtime::OutputId,
    pub name: &'a str,
    pub island_rest: f32,
}

/// What a module draws: its bar items for output `o` on kestrel's own core (none when it has
/// nothing to show now).
pub type View =
    fn(&Model<'_>, &Screen<'_>, Scheme, Option<PanelKind>) -> Vec<crate::ui::core::View>;

/// How much module `id` has to say now on output `o` (DESIGN-v2 §3): `Level::Hidden` draws
/// nothing; the others say how strong its ink is.
pub type LevelOf = fn(&Model<'_>, &Screen<'_>) -> kit::Level;

/// What the bar's modules see of the shell, as the Desk sees its `desk::Model`: the panels'
/// read-only context (`Cx`) and what only the bar reads, each read once as the bar is built
/// (`panels::cx::bar`). A module sees nothing else of the shell: never `App`, never another
/// surface's state but the few it shows as open (docs/BUILD-SPLIT-2026-12-15.md).
pub struct Model<'a> {
    pub cx: crate::panels::cx::Cx<'a>,
    pub now: chrono::DateTime<chrono::Local>,
    /// Notifications not seen yet.
    pub unseen: usize,
    /// The island's pop-up showing now (`App::live_osd`).
    pub osd: Option<&'a island::moment::Osd>,
    /// The one thing that needs you now (`App::attention`).
    pub attention: Option<island::moment::Attention<'a>>,
    pub flash: Option<&'a island::moment::Flash>,
    pub clocks: &'a crate::clocks::Clocks,
    /// A focus session is under way (`App::focusing`).
    pub focusing: bool,
    /// The window "Back to" offers (`App::way_back`).
    pub way_back: Option<&'a crate::services::hyprland::Window>,
    /// What changed while the user was away, in words (`App::return_digest`).
    pub digest: Option<String>,
    pub sleep_told: Option<std::time::SystemTime>,
    /// When the music paused (the island keeps it a moment: `island::music_shown`).
    pub paused_since: Option<std::time::Instant>,
    pub dictation: &'a crate::services::dictation::Status,
    pub dictation_level: f32,
    pub dictation_wave: &'a std::collections::VecDeque<f32>,
    pub dictation_since: Option<std::time::Instant>,
    /// The island shows dictation now (`App::dictation_shown`).
    pub dictation_shown: bool,
    pub updates: &'a crate::services::updates::State,
    pub containers_running: usize,
    pub ports: &'a [crate::services::ports::Port],
    pub net_rate: (u64, u64),
    pub privacy_on: bool,
    pub privacy_glyphs: &'a [Icon],
    /// The Lua widgets' output, by id.
    pub chips: &'a std::collections::HashMap<String, crate::lua::Chip>,
    /// The surfaces whose open page an item shows as open.
    pub desk: &'a crate::panels::desk::State,
    pub command: &'a crate::panels::command::State,
    pub tray: &'a crate::panels::tray::State,
    /// The island's room at rest on the focused screen (its pop-up over a fullscreen window is
    /// laid out in it).
    pub island_rest: f32,
}

/// A module: its id (as in config.toml), its name and icon in Settings, its own options, its
/// attention level from its state, and its view (which lane it sits in is chosen in Settings'
/// bar editor). Settings and the bar are both built from this list.
pub struct Info {
    pub id: &'static str,
    pub name: &'static str,
    /// What it shows, in a few words (Settings › Bar: its name alone said too little).
    pub about: &'static str,
    pub icon: Icon,
    pub options: &'static [Opt],
    pub level: LevelOf,
    pub view: View,
    /// Where a click on it leads (`kit::opens`, its one press); a key opening that route hangs
    /// it under this item when it is in the bar (`anchors`). None: it opens nothing of its own.
    pub opens: Option<Route>,
    /// Its parts that open a page of their own (the island's time, music, bell and weather).
    pub parts: &'static [Part],
}

/// A part of a bar item that opens its own route: the key it is drawn under (so a key opening
/// that route finds it in the bar) and where it leads.
pub struct Part {
    pub key: &'static str,
    pub opens: Route,
}

/// One option of a module, as it is kept in config.toml: a switch (a choice among words was
/// the clock's and the weather's, whose one home is Settings › Date and time since 2026-12-15).
pub struct Opt {
    /// Its table (`["bar"]`, `[]` for the top level) and key.
    pub table: &'static [&'static str],
    pub key: &'static str,
    pub label: &'static str,
    /// Its value when unset.
    pub default: bool,
}

impl Opt {
    /// Its value in the parsed config file, else its default (a value it does not take reads
    /// as its default: `invalid` says so).
    pub fn value(&self, doc: &toml::Table) -> bool {
        let mut t = doc;
        for name in self.table {
            match t.get(*name).and_then(toml::Value::as_table) {
                Some(next) => t = next,
                None => return self.default,
            }
        }
        t.get(self.key)
            .and_then(toml::Value::as_bool)
            .unwrap_or(self.default)
    }

    /// Why its value in the parsed config file is not one it takes (a switch set to text), if
    /// it is not: shown on its row, where it read as the default, unsaid (QA 2026-12-05). Unset
    /// is its default, and fine.
    pub fn invalid(&self, doc: &toml::Table) -> Option<String> {
        let mut t = doc;
        for name in self.table {
            t = t.get(*name)?.as_table()?;
        }
        let v = t.get(self.key)?;
        (!v.is_bool()).then(|| format!("{} = {v} in config.toml is not a valid value", self.key))
    }
}

const BATTERY_PERCENT: Opt = Opt {
    table: &["bar"],
    key: "battery_percent",
    label: "Show the percentage",
    default: true,
};
const VISUALISER: Opt = Opt {
    table: &["bar"],
    key: "visualiser",
    label: "Music visualiser",
    default: true,
};

/// Every built-in module, in the order Settings lists them.
#[rustfmt::skip]
pub const MODULES: &[Info] = &[
    Info { id: "command", name: "Command", about: "Opens Command: apps, files, the clipboard and more", icon: Icon::Search, options: &[], level: kit::ambient, view: command::view, opens: Some(command::OPENS), parts: &[] },
    Info { id: "workspaces", name: "Workspaces", about: "Your workspaces", icon: Icon::LayoutGrid, options: &[], level: kit::ambient, view: workspaces::view, opens: None, parts: &[] },
    Info { id: "app", name: "Focused app", about: "The name of the app you are using", icon: Icon::AppWindow, options: &[], level: app_name::level, view: app_name::view, opens: None, parts: &[] },
    Info { id: "island", name: "Time and date", about: "The time and date; music, alerts and levels show here too", icon: Icon::CalendarClock, options: &[VISUALISER], level: island::level, view: island::view, opens: Some(island::OPENS), parts: island::PARTS },
    Info { id: "clock", name: "Clock", about: "The time and date", icon: Icon::CalendarClock, options: &[], level: clock::level, view: clock::view, opens: Some(clock::OPENS), parts: &[] },
    Info { id: "media", name: "Music", about: "The song playing, with its cover", icon: Icon::Music, options: &[], level: media::level, view: media::view, opens: Some(media::OPENS), parts: &[] },
    Info { id: "weather", name: "Weather", about: "The temperature now", icon: Icon::CloudSun, options: &[], level: weather::level, view: weather::view, opens: Some(weather::OPENS), parts: &[] },
    Info { id: "airpods", name: "AirPods", about: "AirPods battery while they are connected", icon: Icon::Earbuds, options: &[], level: airpods::level, view: airpods::view, opens: Some(airpods::OPENS), parts: &[] },
    Info { id: "tray", name: "Tray icons", about: "Icons of apps running in the background", icon: Icon::Package, options: &[], level: tray::level, view: tray::view, opens: Some(tray::OPENS), parts: &[] },
    Info { id: "system", name: "System monitor", about: "CPU and memory, with their last half-minute; opens the System page", icon: Icon::Gauge, options: &[], level: system::level, view: system::view, opens: Some(system::OPENS), parts: &[] },
    Info { id: "updates", name: "Updates", about: "How many updates are waiting", icon: Icon::PackageUpdate, options: &[], level: updates::level, view: updates::view, opens: Some(updates::OPENS), parts: &[] },
    Info { id: "running", name: "Running", about: "Your dev servers and containers, while any runs", icon: Icon::Server, options: &[], level: running::level, view: running::view, opens: Some(running::OPENS), parts: &[] },
    Info { id: "agents", name: "Agents", about: "Your coding agents, when one works or waits", icon: Icon::Claude, options: &[], level: agents::level, view: agents::view, opens: Some(agents::OPENS), parts: &[] },
    Info { id: "netspeed", name: "Network speed", about: "How fast the network is downloading and uploading", icon: Icon::Download, options: &[], level: kit::ambient, view: netspeed::view, opens: None, parts: &[] },
    Info { id: "privacy", name: "Privacy indicator", about: "Shows when the microphone, camera or screen is in use", icon: Icon::Shield, options: &[], level: privacy::level, view: privacy::view, opens: Some(privacy::OPENS), parts: &[] },
    Info { id: "network", name: "Network", about: "Wi-Fi or wired connection", icon: Icon::Wifi, options: &[], level: network::level, view: network::view, opens: Some(network::OPENS), parts: &[] },
    Info { id: "bluetooth", name: "Bluetooth", about: "Bluetooth and connected devices", icon: Icon::Bluetooth, options: &[], level: bluetooth::level, view: bluetooth::view, opens: Some(bluetooth::OPENS), parts: &[] },
    Info { id: "volume", name: "Sound", about: "Sound volume and outputs", icon: Icon::Volume2, options: &[], level: volume::level, view: volume::view, opens: Some(volume::OPENS), parts: &[] },
    Info { id: "battery", name: "Battery", about: "Battery level and charging", icon: Icon::BatteryFrame6, options: &[BATTERY_PERCENT], level: battery::level, view: battery::view, opens: Some(battery::OPENS), parts: &[] },
    Info { id: "notifications", name: "Notifications", about: "Unread notifications (inside the island when it is in the bar)", icon: Icon::Bell, options: &[], level: notifications::level, view: notifications::view, opens: Some(notifications::OPENS), parts: &[] },
    Info { id: "power", name: "Power", about: "Lock, sleep, restart and shut down", icon: Icon::Power, options: &[], level: kit::ambient, view: power::view, opens: Some(power::OPENS), parts: &[] },
];

/// The module `id`, if built in.
pub fn info(id: &str) -> Option<&'static Info> {
    MODULES.iter().find(|m| m.id == id)
}

/// Whether `id` is a built-in module.
pub fn known(id: &str) -> bool {
    info(id).is_some()
}

/// Which optional services the configured layout needs: those only the bar's modules read. A
/// service anything else reads too (the Desk, `kestrel q`, MCP, subscribers, hooks) is decided
/// by `app::listen::running`, whatever the bar shows (DESIGN-v2 §11 rule 7: a module draws; it
/// never switches a service on).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Needs {
    pub updates: bool,
    /// The dev servers' ports and the containers (`running`).
    pub running: bool,
    pub netspeed: bool,
}

pub fn needs(bar: &BarConfig) -> Needs {
    let on = |id: &str| bar.contains(id);
    Needs {
        // Settings › Updates reads its own while open; Command reads what runs itself.
        updates: on("updates"),
        running: on("running"),
        netspeed: on("netspeed"),
    }
}

/// The bar items for module `id` (empty when it has nothing to show right now), each keyed by
/// the module so its layers stay across commits.
pub fn items(
    id: &str,
    bar: &Model<'_>,
    o: &Screen<'_>,
    s: Scheme,
    open: Option<PanelKind>,
) -> Vec<crate::ui::core::View> {
    // A module that panics is switched off; the rest of the bar keeps drawing.
    crate::guard::run(
        &format!("module {id}"),
        || {
            let items = match info(id) {
                // Nothing to say now: nothing drawn (DESIGN-v2 §3, level 0).
                Some(m) if (m.level)(bar, o) == kit::Level::Hidden => Vec::new(),
                Some(m) => (m.view)(bar, o, s, open),
                // Anything else is a Lua widget (shown once it has produced something).
                None => bar
                    .chips
                    .get_key_value(id)
                    .map(|(name, c)| vec![lua::chip(name, c, s)])
                    .unwrap_or_default(),
            };
            items
                .into_iter()
                .enumerate()
                .map(|(i, e)| {
                    if e.key_name().is_some() {
                        e
                    } else {
                        e.key(item_key(id, i))
                    }
                })
                .collect()
        },
        Vec::new,
    )
}

/// The keys in the bar of what opens `route` (`Info::opens`, `Info::parts`), in the bar's
/// own order of modules, each part before its item: what a key opening `route` hangs it under,
/// as a click there would (`render::Bars::button` finds them).
pub fn anchors(route: Route) -> impl Iterator<Item = String> {
    MODULES.iter().flat_map(move |m| {
        m.parts
            .iter()
            .filter(move |p| p.opens == route)
            .map(|p| p.key.to_string())
            .chain((m.opens == Some(route)).then(|| item_key(m.id, 0)))
    })
}

/// Whether the control centre is open on `page` (its button shows as open).
pub fn control_on(
    bar: &Model<'_>,
    open: Option<PanelKind>,
    page: crate::panels::desk::DeskPage,
) -> bool {
    open == Some(PanelKind::Desk) && bar.desk.page() == page
}

/// The key of module `id`'s `i`th item in the bar, when the item names none itself
/// (`render::Bars::button` finds a module's button by it).
pub fn item_key(id: &str, i: usize) -> String {
    format!("{id}.{i}")
}

/// Bar item `id`'s actions, for its menu (a right click on it: `panels::menu`): what it does
/// straight away (a switch, in words saying what it will do) and its home. One list per item,
/// never acted on by a right click itself. Items with none open no menu.
pub fn actions_of(
    id: &str,
    cx: &crate::panels::cx::Cx<'_>,
) -> Vec<crate::panels::desk::column::Act> {
    use crate::panels::Message as P;
    use crate::panels::action::Change;
    use crate::panels::desk::DeskPage;
    use crate::panels::desk::column::Act;
    use crate::panels::registry::Route;
    let switch = crate::panels::desk::column::quick::switch_words;
    // A Desk page's door: its one name and icon (`Page::name`).
    let door = |page: DeskPage| {
        Act::new(
            page.icon(),
            page.name(),
            P::Run(crate::api::Command::Open(Route::Desk(page))),
        )
    };
    match id {
        "volume" => {
            let muted = cx.audio.sink().is_some_and(|d| d.muted);
            vec![
                if muted {
                    Act::new(Icon::Volume2, "Unmute", P::Change(Change::SinkMute))
                } else {
                    Act::new(Icon::VolumeX, "Mute", P::Change(Change::SinkMute))
                },
                door(DeskPage::Sound),
            ]
        }
        "notifications" => vec![
            if cx.dnd {
                Act::new(
                    Icon::Bell,
                    switch("Do not disturb", true),
                    P::Change(Change::Dnd),
                )
            } else {
                Act::new(
                    Icon::BellOff,
                    switch("Do not disturb", false),
                    P::Change(Change::Dnd),
                )
            },
            door(DeskPage::Notifications),
        ],
        "network" => {
            let on = cx.net.wifi_enabled;
            vec![
                if on {
                    Act::new(
                        Icon::WifiOff,
                        switch("Wi-Fi", true),
                        P::Change(Change::Wifi(false)),
                    )
                } else {
                    Act::new(
                        Icon::Wifi,
                        switch("Wi-Fi", false),
                        P::Change(Change::Wifi(true)),
                    )
                },
                door(DeskPage::Wifi),
            ]
        }
        "bluetooth" => {
            let on = cx.bt.powered;
            vec![
                if on {
                    Act::new(
                        Icon::BluetoothOff,
                        switch("Bluetooth", true),
                        P::Change(Change::Bluetooth(false)),
                    )
                } else {
                    Act::new(
                        Icon::Bluetooth,
                        switch("Bluetooth", false),
                        P::Change(Change::Bluetooth(true)),
                    )
                },
                door(DeskPage::Bluetooth),
            ]
        }
        "battery" => {
            use crate::services::power::Profile;
            let now = cx.power.profile;
            [Profile::PowerSaver, Profile::Balanced, Profile::Performance]
                .map(|p| (p, crate::panels::desk::profile_icon(p), p.label()))
                .into_iter()
                .filter(|(p, ..)| now != Some(*p))
                .map(|(p, icon, words)| Act::new(icon, words, P::Change(Change::Profile(p))))
                .chain(std::iter::once(door(DeskPage::Battery)))
                .collect()
        }
        _ => Vec::new(),
    }
}
