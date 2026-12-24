//! The shell's names for its surfaces and their places, the API's vocabulary
//! (docs/BUILD-SPLIT-2026-12-15.md): what `kestrel toggle <name>` names, the Desk's and
//! Settings' pages, Command's scopes, a recording's sound. Data and their names only; what
//! a surface does with them is the surfaces' (`panels`), which name them as their own.

use kestrel_icons::Icon;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelKind {
    /// The Desk (DESIGN-v2 §2.2): the control centre, with the notifications, what plays,
    /// the day, the agents and the AirPods as its pages (`DeskPage`); also what the
    /// island's dashboard and the calendar, weather and media popups were (DESIGN-v2 §11 B7).
    Desk,
    Power,
    Tray,
    Command,
    Wallpaper,
    /// Every workspace with its windows, as live pictures (`kestrel toggle overview`).
    Overview,
    Files,
    /// The password prompt for administrator rights (kestrel's polkit agent).
    Auth,
    /// Screenshots and recordings: region, window or screen, now or later.
    Capture,
    /// "Open with…": which app opens a file or link, when an app asks.
    OpenWith,
    /// A part of the screen to capture, chosen over the live screen (`kestrel screenshot
    /// region`), or a colour picked off its frozen picture (`kestrel pick colour`); no name:
    /// it opens only through those commands.
    Picker,
    /// What an app may share of the screen (the screen-share portal's question).
    Share,
    /// A screenshot being marked up (the island card's "Edit"); no name: it opens only with a
    /// picture in it.
    Markup,
    /// A bar item's action menu (a right click on it: `menu`); no name.
    Menu,
}

/// Where a press or a name leads (§1.2): a surface, the Desk on a page, Command in a scope or
/// Settings on a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Route {
    /// A surface as it opens (on its own first page).
    Surface(PanelKind),
    /// A bar item's action menu, by the item's id (`modules::Info::id`).
    Menu(&'static str),
    /// The Desk on a page.
    Desk(DeskPage),
    /// The Command surface narrowed to a scope.
    Command(Scope),
    /// Settings' window on a page.
    Settings(SettingsPage),
}

impl Route {
    /// The surface it opens (None: Settings, a window of its own).
    pub fn kind(self) -> Option<PanelKind> {
        match self {
            Route::Surface(k) => Some(k),
            Route::Menu(_) => Some(PanelKind::Menu),
            Route::Desk(_) => Some(PanelKind::Desk),
            Route::Command(_) => Some(PanelKind::Command),
            Route::Settings(_) => None,
        }
    }
}

/// The names `kestrel toggle <name>` takes beside the Desk's pages' own words
/// (`DeskPage::word`) and where each leads: the surfaces, Command's scopes that have a name, and
/// the words a released name keeps (a name, once given, keeps working: tests/api). Every list
/// of names (`toggle`'s, `open`'s, `--api-info`'s, the errors') is read from these two
/// (`names`), so none drifts (STRUCTURE-AUDIT 2026-12-17 #1: fourteen hand-kept lists, five
/// already apart). The file picker, "Open with", the password prompt, the markup editor and the
/// screen picker have none: they open only when an app or the system asks something, or with
/// something in them (a `toggle files` opened the picker with no question in it).
#[rustfmt::skip]
const OTHER: &[(&str, Route)] = &[
    // The Desk by its former names.
    ("control", Route::Surface(PanelKind::Desk)),
    ("control-centre", Route::Surface(PanelKind::Desk)),
    ("control-center", Route::Surface(PanelKind::Desk)),
    // A page by a second word: the mixer is the Sound page, the network Wi-Fi's; the island's
    // dashboard is Today's month (DESIGN-v2 §11 B7).
    ("mixer", Route::Desk(DeskPage::Sound)),
    ("network", Route::Desk(DeskPage::Wifi)),
    ("island", Route::Desk(DeskPage::Calendar)),
    ("dashboard", Route::Desk(DeskPage::Calendar)),
    ("pods", Route::Desk(DeskPage::AirPods)),
    ("power", Route::Surface(PanelKind::Power)),
    ("capture", Route::Surface(PanelKind::Capture)),
    ("screenshot", Route::Surface(PanelKind::Capture)),
    ("launcher", Route::Surface(PanelKind::Command)),
    // The clipboard history and the emoji are Command's scopes (the user's Super+V and Super+.), and
    // what runs (ports and containers, their sheets until 2026-12-15; the system pop-up until
    // 2026-12-17) too.
    ("clipboard", Route::Command(Scope::Clipboard)),
    ("emoji", Route::Command(Scope::Emoji)),
    ("ports", Route::Command(Scope::Running)),
    ("containers", Route::Command(Scope::Running)),
    ("docker", Route::Command(Scope::Running)),
    ("podman", Route::Command(Scope::Running)),
    ("running", Route::Command(Scope::Running)),
    ("processes", Route::Command(Scope::Running)),
    // The machine's monitor is the Desk's System page (its word, `system`, comes first).
    ("monitor", Route::Desk(DeskPage::System)),
    ("wallpaper", Route::Surface(PanelKind::Wallpaper)),
    // The keyboard shortcuts are Command's scope (the user's Super+/; their sheet until 2026-12-17).
    ("keys", Route::Command(Scope::Shortcuts)),
    ("cheatsheet", Route::Command(Scope::Shortcuts)),
    ("shortcuts", Route::Command(Scope::Shortcuts)),
    ("overview", Route::Surface(PanelKind::Overview)),
    ("tray", Route::Surface(PanelKind::Tray)),
];

/// Every name and where it leads: Command's, each Desk page's own word (the Desk's first),
/// then the others (`OTHER`).
pub fn names() -> impl Iterator<Item = (&'static str, Route)> {
    std::iter::once(("command", Route::Surface(PanelKind::Command)))
        .chain(
            DeskPage::ALL
                .into_iter()
                .filter_map(|p| p.word().map(|w| (w, p.route()))),
        )
        .chain(OTHER.iter().copied())
}

/// Where `kestrel toggle <name>` leads (not Settings: `toggle settings` is its own command).
pub fn named(name: &str) -> Option<Route> {
    names().find(|(n, _)| *n == name).map(|(_, r)| r)
}

/// Every name `toggle` takes, as `--api-info` and its errors list them (`settings` too).
pub fn panels() -> Vec<&'static str> {
    names().map(|(n, _)| n).chain(["settings"]).collect()
}

/// The names that lead to the Desk (`open desk/<name>`).
pub fn desk_names() -> Vec<&'static str> {
    names()
        .filter(|(_, r)| r.kind() == Some(PanelKind::Desk))
        .map(|(n, _)| n)
        .collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DeskPage {
    /// The Desk's column of sections.
    #[default]
    Main,
    Wifi,
    Bluetooth,
    Sound,
    NightLight,
    Battery,
    Warp,
    Tailscale,
    /// Do not disturb: for how long.
    DoNotDisturb,
    /// Caffeine: for how long.
    Caffeine,
    /// A Wi-Fi network's details (`State::network`).
    Network,
    /// Joining a network that does not announce its name.
    OtherNetwork,
    /// The open network as a QR code a phone joins with (`State::share`).
    ShareNetwork,
    /// EasyEffects: on or off, its microphone and sound presets.
    EasyEffects,
    /// Every notification, by kind (People, Agents and dev, System, Apps), searchable.
    Notifications,
    /// What plays (every player, the song's place, its lyrics), the timer, stopwatch, alarms
    /// and a focus session.
    Now,
    /// The month (the time's and the date's home: DESIGN-SYSTEM §10 #7).
    Calendar,
    /// The weather: now, the details, the next hours, the week (DESIGN-SYSTEM §10 #14).
    Weather,
    /// The coding agents' sessions in full, and their plans' limits.
    Agents,
    /// The AirPods: each bud's and the case's charge.
    AirPods,
    /// What uses the camera, the microphone and the screen, and what did lately.
    Privacy,
    /// The machine: its CPU, memory, graphics, temperatures, disks and network, and the apps
    /// using it, each with End.
    System,
}

impl DeskPage {
    /// Every page, in the enum's order.
    pub const ALL: [DeskPage; 22] = [
        DeskPage::Main,
        DeskPage::Wifi,
        DeskPage::Bluetooth,
        DeskPage::Sound,
        DeskPage::NightLight,
        DeskPage::Battery,
        DeskPage::Warp,
        DeskPage::Tailscale,
        DeskPage::DoNotDisturb,
        DeskPage::Caffeine,
        DeskPage::Network,
        DeskPage::OtherNetwork,
        DeskPage::ShareNetwork,
        DeskPage::EasyEffects,
        DeskPage::Notifications,
        DeskPage::Now,
        DeskPage::Calendar,
        DeskPage::Weather,
        DeskPage::Agents,
        DeskPage::AirPods,
        DeskPage::Privacy,
        DeskPage::System,
    ];

    /// Its word in `kestrel toggle <word>` and `open desk/<word>`, as a Settings page has its
    /// slug: every page the user would open from a key has one (ten had none, so Night light, Do not
    /// disturb or Caffeine could not be bound: STRUCTURE-AUDIT 2026-12-17 A3). None for a page
    /// about one network (its details, its QR code): it has nothing to show on its own.
    pub const fn word(self) -> Option<&'static str> {
        Some(match self {
            DeskPage::Main => "desk",
            DeskPage::Wifi => "wifi",
            DeskPage::Bluetooth => "bluetooth",
            DeskPage::Sound => "sound",
            DeskPage::NightLight => "night-light",
            // "power" is the power menu's (`PanelKind::Power`).
            DeskPage::Battery => "battery",
            DeskPage::Warp => "warp",
            DeskPage::Tailscale => "tailscale",
            DeskPage::DoNotDisturb => "dnd",
            DeskPage::Caffeine => "caffeine",
            DeskPage::OtherNetwork => "other-network",
            DeskPage::EasyEffects => "easyeffects",
            DeskPage::Notifications => "notifications",
            DeskPage::Now => "media",
            DeskPage::Calendar => "calendar",
            DeskPage::Weather => "weather",
            DeskPage::Agents => "agents",
            DeskPage::AirPods => "airpods",
            DeskPage::Privacy => "privacy",
            DeskPage::System => "system",
            DeskPage::Network | DeskPage::ShareNetwork => return None,
        })
    }

    /// Where its word leads: the Desk itself for its column, else the Desk on it.
    pub const fn route(self) -> Route {
        match self {
            DeskPage::Main => Route::Surface(PanelKind::Desk),
            p => Route::Desk(p),
        }
    }

    /// Its name, one per page everywhere (DESIGN-SYSTEM §9 rule 9): its head, and the door
    /// to it in every menu (the bar's, a tile's, a Desk row's) and in Command. Each opener had
    /// its own words: the Sound page was "Sound", "Outputs and apps", "Microphones and apps"
    /// and "Sound output" (CONSISTENCY-2026-12-16 A5). A page named by what it shows (a
    /// network's details: the network) keeps that as its head.
    pub const fn name(self) -> &'static str {
        match self {
            DeskPage::Main => "Desk",
            DeskPage::Wifi => "Wi-Fi",
            DeskPage::Bluetooth => "Bluetooth",
            DeskPage::Sound => "Sound",
            DeskPage::NightLight => "Night light",
            // The charge, the power mode and the battery's wear (macOS's Battery module); "Power"
            // is the power menu's and Settings' page of preferences (STRUCTURE-AUDIT A1: three
            // things were all "Power").
            DeskPage::Battery => "Battery",
            DeskPage::Warp => "Cloudflare WARP",
            DeskPage::Tailscale => "Tailscale",
            DeskPage::DoNotDisturb => "Do not disturb",
            DeskPage::Caffeine => "Caffeine",
            DeskPage::Network => "Network",
            DeskPage::OtherNetwork => "Other network",
            DeskPage::ShareNetwork => "Share the network",
            DeskPage::EasyEffects => "EasyEffects",
            DeskPage::Notifications => "Notifications",
            DeskPage::Now => "Now",
            DeskPage::Calendar => "Calendar",
            DeskPage::Weather => "Weather",
            DeskPage::Agents => "Agents",
            DeskPage::AirPods => "AirPods",
            DeskPage::Privacy => "Privacy",
            DeskPage::System => "System",
        }
    }

    /// Its icon, one per page everywhere (its doors), as its tile or its bar item draws it.
    pub const fn icon(self) -> Icon {
        match self {
            DeskPage::Main => Icon::LayoutGrid,
            DeskPage::Wifi | DeskPage::Network | DeskPage::OtherNetwork => Icon::Wifi,
            DeskPage::Bluetooth => Icon::Bluetooth,
            DeskPage::Sound => Icon::Speaker,
            DeskPage::NightLight => Icon::Sunset,
            DeskPage::Battery => Icon::BatteryFrame6,
            DeskPage::Warp => Icon::Cloud,
            DeskPage::Tailscale => Icon::Network,
            DeskPage::DoNotDisturb => Icon::BellOff,
            DeskPage::Caffeine => Icon::Coffee,
            DeskPage::ShareNetwork => Icon::QrCode,
            DeskPage::EasyEffects => Icon::AudioLines,
            DeskPage::Notifications => Icon::Bell,
            DeskPage::Now => Icon::Music,
            DeskPage::Calendar => Icon::CalendarClock,
            DeskPage::Weather => Icon::CloudSun,
            DeskPage::Agents => Icon::Claude,
            DeskPage::AirPods => Icon::Earbuds,
            DeskPage::Privacy => Icon::Shield,
            DeskPage::System => Icon::Gauge,
        }
    }

    /// The page one level up, declared: what a page opened from outside (a bar item, a key, a
    /// command) has under it on the Desk's back stack (`ui::nav::Stack::seeded`), so ← goes
    /// where it would had the user come by hand. The AirPods are reached from Bluetooth (its device's
    /// "Each bud and the case"): opened from the bar, their ← went to the column. None on the
    /// column itself.
    pub fn parent(self) -> Option<DeskPage> {
        match self {
            DeskPage::Main => None,
            DeskPage::Network | DeskPage::OtherNetwork => Some(DeskPage::Wifi),
            DeskPage::ShareNetwork => Some(DeskPage::Network),
            DeskPage::AirPods => Some(DeskPage::Bluetooth),
            _ => Some(DeskPage::Main),
        }
    }
}

/// What the surface is narrowed to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scope {
    #[default]
    All,
    Apps,
    Windows,
    Clipboard,
    Files,
    Agents,
    /// What runs: the ports listened on, the containers and this user's processes (each has
    /// a pid and an end), one kind of thing.
    Running,
    Settings,
    Emoji,
    /// Sums and conversions (`=`).
    Calculator,
    /// Saved texts (`;`).
    Snippets,
    /// SSH hosts, Zed's projects, herdr's workspaces, git projects (`@`).
    Dev,
    /// The web search and the quicklinks (`?`).
    Web,
    /// A command line run in a terminal (`>`).
    Run,
    /// The keyboard shortcuts Hyprland has, searchable (what the shortcuts sheet was):
    /// reached by its word (`open command/shortcuts`, `toggle keys`), not a chip.
    Shortcuts,
}

impl Scope {
    /// The chips, in the order Tab steps through them.
    pub const CHIPS: [Scope; 9] = [
        Scope::All,
        Scope::Apps,
        Scope::Windows,
        Scope::Clipboard,
        Scope::Files,
        Scope::Agents,
        Scope::Running,
        Scope::Settings,
        Scope::Emoji,
    ];

    /// Reached by their prefix (or `open command/<word>`) only.
    pub const PREFIXED: [Scope; 5] = [
        Scope::Calculator,
        Scope::Snippets,
        Scope::Dev,
        Scope::Web,
        Scope::Run,
    ];

    /// Reached by their word only (no chip, no prefix).
    pub const NAMED: [Scope; 1] = [Scope::Shortcuts];

    /// Every scope.
    pub fn every() -> impl Iterator<Item = Scope> {
        Scope::CHIPS
            .into_iter()
            .chain(Scope::PREFIXED)
            .chain(Scope::NAMED)
    }

    pub fn name(self) -> &'static str {
        match self {
            Scope::All => "All",
            Scope::Apps => "Apps",
            Scope::Windows => "Windows",
            Scope::Clipboard => "Clipboard",
            Scope::Files => "Files",
            Scope::Agents => "Agents",
            Scope::Running => "Running",
            Scope::Settings => "Settings",
            Scope::Emoji => "Emoji",
            Scope::Calculator => "Calculator",
            Scope::Snippets => "Snippets",
            Scope::Dev => "Developer",
            Scope::Web => "Web",
            Scope::Run => "Run",
            Scope::Shortcuts => "Shortcuts",
        }
    }

    /// Its word in `kestrel open command/<word>` and `toggle <word>` (`panels::registry::named`).
    pub fn word(self) -> &'static str {
        match self {
            Scope::All => "all",
            Scope::Apps => "apps",
            Scope::Windows => "windows",
            Scope::Clipboard => "clipboard",
            Scope::Files => "files",
            Scope::Agents => "agents",
            Scope::Running => "running",
            Scope::Settings => "settings",
            Scope::Emoji => "emoji",
            Scope::Calculator => "calculator",
            Scope::Snippets => "snippets",
            Scope::Dev => "developer",
            Scope::Web => "web",
            Scope::Run => "run",
            Scope::Shortcuts => "shortcuts",
        }
    }

    /// The scope a word names (`word`). The three that became Running keep their words (a
    /// released name keeps working: tests/api).
    pub fn named(word: &str) -> Option<Scope> {
        match word {
            "processes" | "ports" | "containers" => Some(Scope::Running),
            w => Scope::every().find(|s| s.word() == w),
        }
    }

    /// The character that picks it typed first in All, drawn faint in its chip (DESIGN-v2 §11
    /// rule 5: every chip that has one shows it).
    pub fn prefix(self) -> Option<char> {
        match self {
            Scope::Clipboard => Some(':'),
            Scope::Files => Some('/'),
            Scope::Emoji => Some('.'),
            Scope::Running => Some('!'),
            Scope::Calculator => Some('='),
            Scope::Snippets => Some(';'),
            Scope::Dev => Some('@'),
            Scope::Web => Some('?'),
            Scope::Run => Some('>'),
            _ => None,
        }
    }
}

/// The sidebar: six groups, each named for its subject, its entries in order of use (the QA
/// audit of 2026-12-15's cut list: 17 entries, Plugins only once one is installed; DESIGN-SYSTEM
/// §13). The pages under an entry are in `UNDER`.
pub const GROUPS: [(&str, &[SettingsPage]); 6] = [
    (
        "Shell",
        &[
            SettingsPage::Bar,
            SettingsPage::Appearance,
            SettingsPage::Desk,
            SettingsPage::Command,
            SettingsPage::Windows,
            SettingsPage::Plugins,
        ],
    ),
    ("Connections", &[SettingsPage::Network]),
    (
        "Sound and display",
        &[SettingsPage::Sound, SettingsPage::Displays],
    ),
    ("Input", &[SettingsPage::Keyboard, SettingsPage::Mouse]),
    (
        "Notifications and privacy",
        &[SettingsPage::Notifications, SettingsPage::Privacy],
    ),
    (
        "System",
        &[
            SettingsPage::Power,
            SettingsPage::Apps,
            SettingsPage::Access,
            SettingsPage::Agents,
            SettingsPage::System,
        ],
    ),
];

/// The pages under a sidebar entry, in the order its › rows list them.
pub const UNDER: [(SettingsPage, &[SettingsPage]); 3] = [
    (SettingsPage::Keyboard, &[SettingsPage::Shortcuts]),
    (SettingsPage::Privacy, &[SettingsPage::ScreenTime]),
    (
        SettingsPage::System,
        &[
            SettingsPage::About,
            SettingsPage::Updates,
            SettingsPage::Storage,
            SettingsPage::DateTime,
            SettingsPage::Account,
            SettingsPage::Developer,
        ],
    ),
];

/// Released `kestrel settings` page names whose pages were merged (the 2026-12-15 cut list) or
/// renamed: each opens the page that holds it now.
pub const FORMER: [(&str, SettingsPage); 5] = [
    ("weather", SettingsPage::DateTime),
    ("bluetooth", SettingsPage::Network),
    ("startup-apps", SettingsPage::Apps),
    ("default-apps", SettingsPage::Apps),
    // Named "Coding agents" until 2026-12-17 (one name with the Desk's Agents and Command's).
    ("coding-agents", SettingsPage::Agents),
];

/// A page of settings: one of the sidebar's entries, or a page under one (opened by its › row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SettingsPage {
    #[default]
    Bar,
    Appearance,
    Desk,
    Command,
    Windows,
    Plugins,
    Network,
    Sound,
    Displays,
    Keyboard,
    /// Under Keyboard.
    Shortcuts,
    Mouse,
    Notifications,
    Privacy,
    /// Under Privacy.
    ScreenTime,
    Power,
    /// Default apps and startup apps.
    Apps,
    Access,
    Agents,
    /// About, Updates, Storage, Date and time, Account and Developer, each a › row (macOS's
    /// General pane).
    System,
    About,
    Updates,
    Storage,
    /// With the weather's city and units.
    DateTime,
    Account,
    Developer,
}

impl SettingsPage {
    /// Every page, in the sidebar's order, each entry followed by the pages under it.
    pub fn all() -> impl Iterator<Item = SettingsPage> {
        GROUPS
            .into_iter()
            .flat_map(|(_, pages)| pages.iter().copied())
            .flat_map(|p| std::iter::once(p).chain(p.under().iter().copied()))
    }

    /// The pages under this one (its › rows).
    pub fn under(self) -> &'static [SettingsPage] {
        UNDER
            .iter()
            .find(|(p, _)| *p == self)
            .map_or(&[], |(_, under)| under)
    }

    /// The sidebar entry this page is under, if it is under one.
    pub fn parent(self) -> Option<SettingsPage> {
        UNDER
            .iter()
            .find(|(_, under)| under.contains(&self))
            .map(|(p, _)| *p)
    }

    /// Its name for `kestrel settings <page>`: lower case, words joined by "-", "and" left out
    /// ("sound", "mouse-touchpad", "date-time").
    pub fn slug(self) -> String {
        self.name()
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .filter(|w| !w.is_empty() && *w != "and")
            .collect::<Vec<_>>()
            .join("-")
    }

    /// Every name `kestrel settings` takes: today's pages, then the released names of pages
    /// merged on 2026-12-15 (`FORMER`), which keep working (the API's names are only added to).
    pub fn names() -> Vec<String> {
        SettingsPage::all()
            .map(SettingsPage::slug)
            .chain(FORMER.iter().map(|(old, _)| (*old).to_string()))
            .collect()
    }

    /// The page `kestrel settings <name>` names: its slug, its slug's first word, or the page
    /// holding it (`words`: "weather" is Date and time's and "startup" Apps', so the pages merged
    /// on 2026-12-15 are still found by their old names).
    pub fn from_slug(name: &str) -> Option<SettingsPage> {
        let name = name.to_lowercase();
        if let Some((_, p)) = FORMER.iter().find(|(old, _)| *old == name) {
            return Some(*p);
        }
        let first = name.split('-').next().unwrap_or_default().to_string();
        SettingsPage::all()
            .find(|p| p.slug() == name)
            .or_else(|| {
                SettingsPage::all().find(|p| p.slug().split('-').next() == Some(name.as_str()))
            })
            .or_else(|| {
                SettingsPage::all().find(|p| p.words().split_whitespace().any(|w| w == first))
            })
    }

    /// Everyday words for what the page holds, for the search and Command ("wifi" finds
    /// Network).
    pub fn words(self) -> &'static str {
        match self {
            SettingsPage::Bar => "panel taskbar modules layout workspaces tray status",
            SettingsPage::Appearance => {
                "theme wallpaper background accent colour color font dark cursor pointer frosted \
                 black"
            }
            SettingsPage::Desk => "control centre center quick toggles tiles",
            SettingsPage::Command => "launcher quicklinks snippets fallbacks search web run",
            SettingsPage::Windows => "gaps rounding rules tiling focus",
            SettingsPage::Plugins => "extensions lua widgets",
            SettingsPage::Network => "wifi wi-fi wireless internet ethernet ip dns hotspot",
            SettingsPage::Sound => "audio volume speakers headphones microphone mic alerts",
            SettingsPage::Displays => {
                "monitor screen resolution refresh rate scale mirror night light"
            }
            SettingsPage::Keyboard => "layout language typing input method repeat",
            SettingsPage::Shortcuts => "keybinds hotkeys keys bindings",
            SettingsPage::Mouse => "touchpad trackpad pointer scroll speed",
            SettingsPage::Notifications => {
                "do not disturb dnd alerts banners quiet sharing pop-ups disk services health"
            }
            SettingsPage::Privacy => "recent files history",
            SettingsPage::ScreenTime => "usage apps hours week breaks",
            SettingsPage::Power => {
                "battery lid sleep suspend hibernate idle lock charging power button mode saver \
                 brightness plugged"
            }
            SettingsPage::Apps => {
                "default startup autostart login browser terminal editor open with"
            }
            SettingsPage::Access => "accessibility zoom magnifier colour filters greyscale mono",
            SettingsPage::Agents => "claude code ai agents hooks status line approve mcp projects",
            SettingsPage::System => "computer",
            SettingsPage::About => "system info version hardware",
            SettingsPage::Updates => "upgrade packages firmware bios",
            SettingsPage::Storage => "disk space drive",
            SettingsPage::DateTime => {
                "clock time zone timezone date region formats weather city units"
            }
            SettingsPage::Account => "user name password avatar login",
            SettingsPage::Developer => "debug log restart",
        }
    }

    /// Its name, one per thing everywhere (DESIGN-SYSTEM §9 rule 9).
    pub fn name(self) -> &'static str {
        match self {
            SettingsPage::Bar => "Bar",
            SettingsPage::Appearance => "Appearance",
            SettingsPage::Desk => "Desk",
            SettingsPage::Command => "Command",
            SettingsPage::Windows => "Windows",
            SettingsPage::Plugins => "Plugins",
            SettingsPage::Network => "Network",
            SettingsPage::Sound => "Sound",
            SettingsPage::Displays => "Displays",
            SettingsPage::Keyboard => "Keyboard",
            SettingsPage::Shortcuts => "Shortcuts",
            SettingsPage::Mouse => "Mouse and touchpad",
            SettingsPage::Notifications => "Notifications",
            SettingsPage::Privacy => "Privacy",
            SettingsPage::ScreenTime => "Screen time",
            SettingsPage::Power => "Power",
            SettingsPage::Apps => "Apps",
            SettingsPage::Access => "Accessibility",
            SettingsPage::Agents => "Agents",
            SettingsPage::System => "System",
            SettingsPage::About => "About",
            SettingsPage::Updates => "Updates",
            SettingsPage::Storage => "Storage",
            SettingsPage::DateTime => "Date and time",
            SettingsPage::Account => "Account",
            SettingsPage::Developer => "Developer",
        }
    }

    /// Its icon, one per thing everywhere: the Desk's is Command's for the Desk.
    pub fn icon(self) -> Icon {
        match self {
            SettingsPage::Bar => Icon::List,
            SettingsPage::Appearance => Icon::Image,
            SettingsPage::Desk => Icon::LayoutGrid,
            SettingsPage::Command => Icon::Search,
            SettingsPage::Windows => Icon::AppWindow,
            SettingsPage::Plugins => Icon::Package,
            SettingsPage::Network => Icon::Wifi,
            SettingsPage::Sound => Icon::Volume2,
            SettingsPage::Displays => Icon::Monitor,
            SettingsPage::Keyboard => Icon::Keyboard,
            SettingsPage::Shortcuts => Icon::Zap,
            SettingsPage::Mouse => Icon::Mouse,
            SettingsPage::Notifications => Icon::Bell,
            SettingsPage::Privacy => Icon::Shield,
            SettingsPage::ScreenTime => Icon::Hourglass,
            SettingsPage::Power => Icon::BatteryFrame6,
            SettingsPage::Apps => Icon::Rocket,
            SettingsPage::Access => Icon::Accessibility,
            SettingsPage::Agents => Icon::Claude,
            SettingsPage::System => Icon::Laptop,
            SettingsPage::About => Icon::Info,
            SettingsPage::Updates => Icon::PackageUpdate,
            SettingsPage::Storage => Icon::HardDrive,
            SettingsPage::DateTime => Icon::CalendarClock,
            SettingsPage::Account => Icon::User,
            SettingsPage::Developer => Icon::Code,
        }
    }
}

/// Where a recording's sound comes from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Sound {
    #[default]
    None,
    /// What the computer plays (the default output's monitor).
    Computer,
    Microphone,
    /// The two together (`services::audio::mix_for_recording`): a call, a game with your voice.
    Both,
}

/// The panels `toggle_panel` names, the released ones first (`launcher` and `control`, the
/// released names of `command` and `desk`) and the naming table's after them: none that shows
/// secrets (the clipboard, prompts) or powers the machine off. A name is never taken away
/// (agents' calls name them).
pub const AGENT_PANELS: [&str; 12] = [
    "launcher",
    "control",
    "media",
    "calendar",
    "notifications",
    "monitor",
    "wallpaper",
    "keys",
    "overview",
    "weather",
    "command",
    "desk",
];
