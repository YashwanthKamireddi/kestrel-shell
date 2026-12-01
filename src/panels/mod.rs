//! Panels: what hangs from the bar. Each panel is a view built only from the component kit.

pub mod action;
pub mod auth;
pub mod calendar;
pub mod capture;
pub mod clipboard;
pub mod containers;
pub mod control;
pub mod cx;
pub mod emoji;
pub mod files;
pub mod island;
pub mod keys;
pub mod launcher;
pub mod media;
pub mod monitor;
pub mod notifications;
pub mod open_with;
pub mod overview;
pub mod picker;
pub mod pods;
pub mod ports;
pub mod power;
pub mod privacy;
pub mod quicklook;
pub mod settings;
pub mod share;
pub mod tray;
pub mod wallpaper;
pub mod weather;
pub mod window_menu;

use crate::app::{App, Message as AppMessage};
use crate::services::tray as tray_service;
use kestrel_runtime::{Subscription, Task};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PanelKind {
    Control,
    Media,
    Calendar,
    Power,
    Tray,
    Launcher,
    Wallpaper,
    Keys,
    Island,
    /// Every workspace with its windows, as live pictures (`kestrel toggle overview`).
    Overview,
    Clipboard,
    Emoji,
    Weather,
    Pods,
    Files,
    /// The password prompt for administrator rights (kestrel's polkit agent).
    Auth,
    /// Screenshots and recordings: region, window or screen, now or later.
    Capture,
    /// System monitor: cores, memory, busiest processes.
    Monitor,
    /// What is using the camera, microphone and screen (under the privacy indicator).
    Privacy,
    /// The notifications, at the island (the bell opens it).
    Notifications,
    /// "Open with…": which app opens a file or link, when an app asks.
    OpenWith,
    /// A part of the screen to capture, chosen over the live screen (`kestrel screenshot
    /// region`), or a colour picked off its frozen picture (`kestrel pick colour`); no name:
    /// it opens only through those commands.
    Picker,
    /// What an app may share of the screen (the screen-share portal's question).
    Share,
    /// The ports your programs listen on.
    Ports,
    /// Containers (podman's or Docker's).
    Containers,
}

impl PanelKind {
    /// The panel `kestrel toggle <name>` opens. The file picker, "Open with" and the password
    /// prompt have no name: they show only while an app or the system asks something (a
    /// `toggle files` opened the picker with no question in it, an empty panel that took the
    /// keyboard until Esc).
    pub fn from_name(name: &str) -> Option<Self> {
        Some(match name {
            "control" | "control-centre" | "control-center" | "sound" | "mixer" | "bluetooth"
            | "wifi" | "network" => Self::Control,
            "media" => Self::Media,
            "calendar" => Self::Calendar,
            "notifications" => Self::Notifications,
            "power" => Self::Power,
            "capture" | "screenshot" => Self::Capture,
            "system" | "monitor" => Self::Monitor,
            "launcher" => Self::Launcher,
            "wallpaper" => Self::Wallpaper,
            "keys" | "cheatsheet" => Self::Keys,
            "island" | "dashboard" => Self::Island,
            "overview" => Self::Overview,
            "clipboard" => Self::Clipboard,
            "emoji" => Self::Emoji,
            "weather" => Self::Weather,
            "airpods" | "pods" => Self::Pods,
            "tray" => Self::Tray,
            "privacy" => Self::Privacy,
            "ports" => Self::Ports,
            "containers" | "docker" | "podman" => Self::Containers,
            _ => return None,
        })
    }

    /// The bar module whose button opens this panel, which a `kestrel toggle` hangs it from as
    /// a click does (`render::Bars::button`). None: no module of its own (it drops from its home
    /// position).
    pub fn module(self) -> Option<&'static str> {
        Some(match self {
            Self::Monitor => "system",
            Self::Pods => "airpods",
            Self::Calendar => "clock",
            Self::Weather => "weather",
            Self::Ports => "ports",
            Self::Containers => "containers",
            Self::Privacy => "privacy",
            Self::Power => "power",
            Self::Notifications => "notifications",
            Self::Tray => "tray",
            Self::Control => "volume",
            _ => return None,
        })
    }

    /// The panel's width for what it shows now (the overview's, its cards).
    pub fn width_for(self, app: &App) -> f32 {
        match self {
            Self::Overview => overview::width(&app.hypr),
            Self::Share => share::width_for(&app.panels.share),
            // Nothing playing: only as wide as its one line saying so.
            Self::Media if media::current(&app.panels.media, &app.media).is_none() => {
                media::EMPTY_WIDTH
            }
            _ => self.width(),
        }
    }

    /// The panel's height, its view's: measured once per update (`App::core_height`).
    pub fn height_for(self, app: &App) -> Option<f32> {
        match self {
            // A core panel measures its own view: laid out at its final size from the first
            // frame (docs/design/FUNCTIONS.md, "declared sizes").
            // (Measured once per update, `App::core_height`; opening, before that, measures.)
            k if on_core(k) => Some(match app.core_height {
                Some((kind, h)) if kind == k => h,
                _ => kestrel_ui::measure(&core_view(app, k), k.width()),
            }),
            _ => None,
        }
    }

    pub fn width(self) -> f32 {
        match self {
            Self::Control => crate::theme::tok::PANEL_M,
            Self::Media => media::WIDTH,
            Self::Calendar => crate::theme::tok::PANEL_M,
            Self::Power => crate::theme::tok::PANEL_S,
            Self::Capture => capture::WIDTH,
            Self::Monitor => monitor::WIDTH,
            Self::Tray => crate::theme::tok::PANEL_S,
            Self::Privacy => privacy::WIDTH,
            Self::Notifications => crate::theme::tok::PANEL_M,
            Self::Launcher => crate::theme::tok::PANEL_L,
            Self::Wallpaper => wallpaper::WIDTH,
            Self::Keys => crate::theme::tok::PANEL_XL,
            Self::Island => crate::theme::tok::PANEL_M,
            Self::Overview => overview::WIDTH,
            Self::Clipboard => clipboard::WIDTH,
            Self::Emoji => emoji::WIDTH,
            Self::Weather => weather::WIDTH,
            Self::Pods => pods::WIDTH,
            Self::Files => files::WIDTH,
            Self::OpenWith => open_with::WIDTH,
            Self::Auth => auth::WIDTH,
            Self::Picker => crate::theme::tok::PANEL_M,
            Self::Share => share::width(),
            Self::Ports => crate::theme::tok::PANEL_M,
            Self::Containers => crate::theme::tok::PANEL_L,
        }
    }
}

/// Whether panels of this kind are drawn by kestrel's own core: every one. Their height is
/// their view's (`height_for`).
pub fn on_core(_kind: PanelKind) -> bool {
    true
}

/// Whether a core panel handles its keys itself (`key`): the wallpaper grid moves its own mark
/// with the arrows and sets it with Enter; only Escape stays with the core.
pub fn core_owns_keys(kind: PanelKind) -> bool {
    matches!(kind, PanelKind::Wallpaper | PanelKind::Overview)
}

/// Whether a core panel starts with the keyboard in its first text field (typing searches at
/// once), else on its first button (a list a choice is made from: Enter takes the suggested
/// one).
pub fn core_starts_focused(kind: PanelKind) -> bool {
    matches!(
        kind,
        PanelKind::OpenWith
            | PanelKind::Emoji
            | PanelKind::Launcher
            | PanelKind::Clipboard
            | PanelKind::Files
            | PanelKind::Auth
            | PanelKind::Share
    )
}

/// A panel drawn on the core (`on_core`).
pub fn core_view(app: &App, kind: PanelKind) -> crate::ui::core::View {
    match kind {
        PanelKind::Power => power::core_view(&app.panels.power, app.scheme),
        // The clock's panel is the island's dashboard.
        PanelKind::Island | PanelKind::Calendar => island::core_view(app),
        PanelKind::Weather => weather::core_view(app),
        PanelKind::Privacy => privacy::core_view(app),
        PanelKind::Pods => pods::core_view(app),
        PanelKind::Tray => tray::core_view(app),
        PanelKind::Media => media::core_view(app),
        PanelKind::Keys => keys::core_view(app),
        PanelKind::OpenWith => open_with::core_view(app),
        PanelKind::Monitor => monitor::core_view(app),
        PanelKind::Capture => capture::core_view(app),
        PanelKind::Wallpaper => wallpaper::core_view(app),
        PanelKind::Notifications => notifications::core_view(app),
        PanelKind::Emoji => emoji::core_view(app),
        PanelKind::Launcher => launcher::core_view(app),
        PanelKind::Clipboard => clipboard::core_view(app),
        PanelKind::Files => files::core_view(app),
        PanelKind::Control => control::core_view(app),
        PanelKind::Auth => auth::core_view(&app.panels.auth, app.scheme),
        PanelKind::Overview => overview::core_view(app),
        PanelKind::Picker => picker::core_view(app),
        PanelKind::Share => share::core_view(app),
        PanelKind::Ports => ports::core_view(app),
        PanelKind::Containers => containers::core_view(app),
    }
}

/// Per-panel UI state that outlives a single open.
#[derive(Default)]
pub struct State {
    pub calendar: calendar::State,
    pub power: power::State,
    pub capture: capture::State,
    pub monitor: monitor::State,
    pub control: control::State,
    pub media: media::State,
    pub tray: tray::State,
    pub launcher: launcher::State,
    pub wallpaper: wallpaper::State,
    pub keys: keys::State,
    pub overview: overview::State,
    pub clipboard: clipboard::State,
    pub emoji: emoji::State,
    pub settings: settings::State,
    pub files: files::State,
    pub open_with: open_with::State,
    pub auth: auth::State,
    pub notifications: notifications::State,
    pub picker: picker::State,
    pub share: share::State,
    pub ports: ports::State,
    pub containers: containers::State,
}

impl State {
    /// The Wi-Fi networks or nearby devices changed: every list of them keeps its rows in
    /// place (the control centre's and Settings').
    pub fn lists_changed(
        &mut self,
        net: &crate::services::network::State,
        bt: &crate::services::bluetooth::State,
    ) {
        self.control.lists_changed(net, bt);
        self.settings.lists_changed(net, bt);
    }
}

/// Settings opened: it reads its pages.
pub fn open_settings(app: &mut App) -> Task<AppMessage> {
    let (p, cx) = cx::split(app);
    let a = settings::open(&mut p.settings, &cx);
    // The icons of the apps that have sent notifications (Settings › Notifications lists them)
    // prepared off the UI thread now: decoded while the page was drawn, opening it took 42 ms.
    let notifiers: Vec<String> = crate::state::get(|s| s.notifiers.iter().cloned().collect());
    let warm = Task::future(async move {
        let _ = tokio::task::spawn_blocking(move || {
            for app in &notifiers {
                crate::ui::core::warm_app_icon(app, settings::NOTIFIER_ICON);
            }
        })
        .await;
    })
    .discard();
    Task::batch([
        action::perform(app, a, |m| AppMessage::Panel(Message::Settings(m))),
        warm,
    ])
}

#[derive(Clone, Debug)]
pub enum Message {
    Calendar(calendar::Message),
    Power(power::Message),
    Capture(capture::Message),
    Monitor(monitor::Message),
    Control(control::Message),
    Media(media::Message),
    Notifications(notifications::Message),
    Tray(tray::Message),
    Launcher(launcher::Message),
    Wallpaper(wallpaper::Message),
    Keys(keys::Message),
    Pods(pods::Message),
    Overview(overview::Message),
    Share(share::Message),
    Ports(ports::Message),
    Containers(containers::Message),
    Clipboard(clipboard::Message),
    Emoji(emoji::Message),
    Settings(settings::Message),
    Files(files::Message),
    OpenWith(open_with::Message),
    Auth(auth::Message),
    /// A navigation key while a panel is open, and the window it was typed in.
    Key(kestrel_runtime::SurfaceId, Key),
    /// Escape: it backs out of what the open panel shows over its own content (the launcher's
    /// actions for a window, the overview's menu), else closes the panel.
    Escape,
    /// A key combination pressed while Settings records a shortcut, and the window it was
    /// typed in (only Settings' own is recorded).
    Combo(kestrel_runtime::SurfaceId, String),
    /// Left click on a tray icon.
    TrayActivate(tray_service::Item),
}

/// Navigation keys every panel may use.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Up,
    Down,
    Left,
    Right,
    Tab,
    BackTab,
    PageUp,
    PageDown,
    Home,
    End,
    Delete,
    Backspace,
    Enter,
    /// Enter with Shift held.
    ShiftEnter,
    Space,
    /// F2: rename what is selected.
    Rename,
    /// Ctrl and a letter a text field has no use for (the file picker's Ctrl+L where to go,
    /// Ctrl+H hidden files, Ctrl+D pin the folder), and Ctrl+A in an empty field (choose
    /// everything), as GTK's chooser takes them.
    Ctrl(char),
    /// What can be done to the chosen thing (a window's actions): Ctrl+K (Raycast's key), the
    /// Menu key or Shift+F10 (a right click from the keyboard).
    Actions,
}

/// A panel was asked to open. One that opens only once what it shows is in (the monitor's
/// first reading) starts reading it here and opens itself when it arrives (`Action::Open`):
/// `Some` is that work. `None`: open it now.
pub fn prepare(
    app: &mut App,
    kind: PanelKind,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
) -> Option<Task<AppMessage>> {
    // Others open at once; the monitor too when it is open already (moved to another screen):
    // it has its reading.
    if kind != PanelKind::Monitor
        || app
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Monitor)
    {
        return None;
    }
    let a = monitor::prepare(&mut app.panels.monitor, output, at);
    Some(action::perform(app, a, |m| {
        AppMessage::Panel(Message::Monitor(m))
    }))
}

/// A panel asked for but still waiting for its content does not open after all (closed, or
/// another panel opened meanwhile).
pub fn cancel(app: &mut App) {
    monitor::cancel(&mut app.panels.monitor);
}

/// A panel was just opened: reset its transient state and load what it needs.
pub fn opened(app: &mut App, kind: PanelKind) -> Task<AppMessage> {
    // Another panel opened (by any route): a monitor still waiting for its reading does not
    // open over it.
    if kind != PanelKind::Monitor {
        cancel(app);
    }
    match kind {
        PanelKind::Calendar => app.panels.calendar = calendar::State::default(),
        PanelKind::Island => app.panels.calendar = calendar::State::default(),
        PanelKind::Power => app.panels.power = power::State::default(),
        PanelKind::Notifications => app.panels.notifications.opened(),
        PanelKind::Ports => ports::opened(&mut app.panels.ports),
        PanelKind::Containers => {
            let a = containers::open(&mut app.panels.containers);
            return action::perform(app, a, |m| AppMessage::Panel(Message::Containers(m)));
        }
        PanelKind::Control => {
            app.panels.control = control::State::default();
            app.brightness = crate::services::power::brightness();
        }
        PanelKind::Media => {
            app.panels.media.position = None;
            return Task::done(AppMessage::Panel(Message::Media(media::Message::Poll)));
        }
        PanelKind::Launcher => {
            let classes = app.hypr.windows.iter().map(|w| w.class.clone()).collect();
            let a = launcher::open(&mut app.panels.launcher, classes);
            return action::perform(app, a, |m| AppMessage::Panel(Message::Launcher(m)));
        }
        PanelKind::Wallpaper => {
            let (p, cx) = cx::split(app);
            let a = wallpaper::open(&mut p.wallpaper, &cx);
            return action::perform(app, a, |m| AppMessage::Panel(Message::Wallpaper(m)));
        }
        PanelKind::Keys => {
            return action::perform(app, keys::open(), |m| AppMessage::Panel(Message::Keys(m)));
        }
        PanelKind::Overview => {
            let a = overview::open(&mut app.panels.overview);
            return action::perform(app, a, |m| AppMessage::Panel(Message::Overview(m)));
        }
        PanelKind::Clipboard => {
            let a = clipboard::open(&mut app.panels.clipboard);
            return action::perform(app, a, |m| AppMessage::Panel(Message::Clipboard(m)));
        }
        PanelKind::Emoji => {
            let a = emoji::open(&mut app.panels.emoji);
            return action::perform(app, a, |m| AppMessage::Panel(Message::Emoji(m)));
        }
        PanelKind::Tray
        | PanelKind::Privacy
        | PanelKind::Weather
        | PanelKind::Pods
        | PanelKind::Files
        | PanelKind::OpenWith
        | PanelKind::Auth
        | PanelKind::Capture
        | PanelKind::Monitor
        | PanelKind::Picker
        | PanelKind::Share => {}
    }
    Task::none()
}

pub fn update(app: &mut App, msg: Message) -> Task<AppMessage> {
    match msg {
        Message::Calendar(m) => {
            app.panels.calendar.update(m);
            Task::none()
        }
        Message::Power(m) => {
            let a = power::update(&mut app.panels.power, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Power(m)))
        }
        Message::Pods(m) => action::perform(app, pods::update(m), |m| {
            AppMessage::Panel(Message::Pods(m))
        }),
        Message::Capture(m) => {
            let a = capture::update(&mut app.panels.capture, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Capture(m)))
        }
        Message::Monitor(m) => {
            let a = monitor::update(&mut app.panels.monitor, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Monitor(m)))
        }
        Message::Control(m) => {
            let (p, cx) = cx::split(app);
            let a = control::update(&mut p.control, m, &cx);
            action::perform(app, a, |m| AppMessage::Panel(Message::Control(m)))
        }
        Message::Media(m) => {
            let (p, cx) = cx::split(app);
            let a = media::update(&mut p.media, m, &cx);
            action::perform(app, a, |m| AppMessage::Panel(Message::Media(m)))
        }
        Message::Notifications(m) => {
            let a = notifications::update(&mut app.panels.notifications, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Notifications(m)))
        }
        Message::Tray(m) => {
            let a = tray::update(&mut app.panels.tray, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Tray(m)))
        }
        Message::Launcher(m) => {
            // The commands as the shell is now (devices, outputs, networks).
            let live = launcher::Live::of(&cx::of(app).1);
            let a = launcher::update(&mut app.panels.launcher, m, &live);
            action::perform(app, a, |m| AppMessage::Panel(Message::Launcher(m)))
        }
        Message::Wallpaper(m) => {
            let (p, cx) = cx::split(app);
            let a = wallpaper::update(&mut p.wallpaper, m, &cx);
            action::perform(app, a, |m| AppMessage::Panel(Message::Wallpaper(m)))
        }
        Message::Keys(m) => {
            let a = keys::update(&mut app.panels.keys, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Keys(m)))
        }
        Message::Containers(m) => {
            let a = containers::update(&mut app.panels.containers, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Containers(m)))
        }
        Message::Ports(m) => {
            let a = ports::update(&mut app.panels.ports, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Ports(m)))
        }
        // A thing to share chosen: the portal hears it and the dialog goes; part of the screen
        // is drawn next, over the live screen.
        Message::Share(share::Message::Choose(choice)) => {
            let Some(a) = app.panels.share.asking.take() else {
                return app.close();
            };
            match share::answer(&a, &choice) {
                Some(text) => {
                    crate::ipc::answer(a.id, text);
                    app.close()
                }
                None => {
                    let close = app.close();
                    Task::batch([close, app.share_region(a.id, a.token, a.monitor)])
                }
            }
        }
        Message::Overview(m) => {
            let (p, cx) = cx::split(app);
            let a = overview::update(&mut p.overview, m, &cx);
            action::perform(app, a, |m| AppMessage::Panel(Message::Overview(m)))
        }
        Message::Clipboard(m) => {
            let a = clipboard::update(&mut app.panels.clipboard, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Clipboard(m)))
        }
        Message::Emoji(m) => {
            let a = emoji::update(&mut app.panels.emoji, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Emoji(m)))
        }
        Message::Settings(m) => {
            let (p, cx) = cx::split(app);
            let a = settings::own_window(settings::update(&mut p.settings, m, &cx));
            action::perform(app, a, |m| AppMessage::Panel(Message::Settings(m)))
        }
        Message::Files(m) => {
            let a = files::update(&mut app.panels.files, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::Files(m)))
        }
        Message::OpenWith(m) => {
            let a = open_with::update(&mut app.panels.open_with, m);
            action::perform(app, a, |m| AppMessage::Panel(Message::OpenWith(m)))
        }
        Message::Auth(m) => match app.panels.auth.update(m) {
            auth::Outcome::Close => Task::done(AppMessage::Close),
            auth::Outcome::Stay => Task::none(),
        },
        // Typed in Settings' window: its own (a panel opened with the mouse leaves the keyboard
        // with the app in front; Space in Settings' search played or paused the music panel,
        // the arrows changed its track).
        Message::Key(w, _) if in_settings(app, w) => Task::none(),
        Message::Escape => match app.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            Some(PanelKind::Launcher) if launcher::back(&mut app.panels.launcher) => Task::none(),
            Some(PanelKind::Overview) if overview::back(&mut app.panels.overview) => Task::none(),
            // The picker backs out of what it shows over its list (a menu, a new folder's
            // name, Quick Look, a search) before Esc cancels the app's request.
            Some(PanelKind::Files) if files::back(&mut app.panels.files) => Task::none(),
            _ => app.close(),
        },
        Message::Key(_, k) => match app.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            Some(PanelKind::Launcher) => {
                let live = launcher::Live::of(&cx::of(app).1);
                let a = launcher::key(&mut app.panels.launcher, k, &live);
                action::perform(app, a, |m| AppMessage::Panel(Message::Launcher(m)))
            }
            Some(PanelKind::Clipboard) => {
                let a = clipboard::key(&mut app.panels.clipboard, k);
                action::perform(app, a, |m| AppMessage::Panel(Message::Clipboard(m)))
            }
            Some(PanelKind::Emoji) => {
                let a = emoji::key(&mut app.panels.emoji, k);
                action::perform(app, a, |m| AppMessage::Panel(Message::Emoji(m)))
            }
            Some(PanelKind::Overview) => {
                let (p, cx) = cx::split(app);
                let a = overview::key(&mut p.overview, k, &cx);
                action::perform(app, a, |m| AppMessage::Panel(Message::Overview(m)))
            }
            Some(PanelKind::Control) => {
                let (p, cx) = cx::split(app);
                match control::key(&mut p.control, k, &cx) {
                    Some(a) => action::perform(app, a, |m| AppMessage::Panel(Message::Control(m))),
                    // The view moves its own keyboard place (`render::ui_input`).
                    None => Task::none(),
                }
            }
            Some(PanelKind::Capture) => {
                let a = capture::key(&mut app.panels.capture, k);
                action::perform(app, a, |m| AppMessage::Panel(Message::Capture(m)))
            }
            Some(PanelKind::Files) => {
                let a = files::key(&mut app.panels.files, k);
                action::perform(app, a, |m| AppMessage::Panel(Message::Files(m)))
            }
            Some(PanelKind::Wallpaper) => {
                let (p, cx) = cx::split(app);
                let a = wallpaper::key(&mut p.wallpaper, k, &cx);
                action::perform(app, a, |m| AppMessage::Panel(Message::Wallpaper(m)))
            }
            Some(PanelKind::Media) => {
                let (p, cx) = cx::split(app);
                let a = media::key(&mut p.media, k, &cx);
                action::perform(app, a, |m| AppMessage::Panel(Message::Media(m)))
            }
            // The calendar: months back and forth, Home for today.
            Some(PanelKind::Calendar | PanelKind::Island) => {
                let m = match k {
                    Key::Left | Key::PageUp | Key::Up => Some(calendar::Message::Shift(-1)),
                    Key::Right | Key::PageDown | Key::Down => Some(calendar::Message::Shift(1)),
                    Key::Home => Some(calendar::Message::Today),
                    _ => None,
                };
                if let Some(m) = m {
                    app.panels.calendar.update(m);
                }
                Task::none()
            }
            // Every other panel moves its own keyboard place in its view (`render::ui_input`).
            _ => Task::none(),
        },
        Message::TrayActivate(item) => {
            Task::future(tray_service::activate(item.bus, item.path, false)).discard()
        }
        // Recorded only when typed in Settings: Shift+A typed into the launcher while a
        // shortcut waited for its keys rebound the user's shortcut to it.
        Message::Combo(w, k) if in_settings(app, w) => {
            update(app, Message::Settings(settings::Message::Recorded(k)))
        }
        Message::Combo(..) => Task::none(),
    }
}

/// Whether window `w` is Settings' (its keys are its own, never the open panel's).
pub fn in_settings(app: &App, w: kestrel_runtime::SurfaceId) -> bool {
    app.settings_window.is_some_and(|id| id == w)
}

pub fn subscription(app: &App) -> Subscription<Message> {
    let open = app.panel.as_ref().filter(|p| p.open).map(|p| p.kind);
    let mut subs = Vec::new();
    // The system monitor's readings while it is open.
    if open == Some(PanelKind::Monitor) {
        subs.push(
            kestrel_runtime::Subscription::run(|| {
                crate::services::stream::forever("monitor", crate::services::system::detail)
            })
            .map(|d| Message::Monitor(monitor::Message::Detail(d))),
        );
    }
    // The display settings' "keep?" countdown moves while it runs.
    if settings::display_countdown(&app.panels.settings).is_some() {
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_secs(1))
                .map(|_| Message::Settings(settings::Message::DisplayTick)),
        );
    }
    // Searching for Bluetooth devices while the Bluetooth page is open (stopped when it
    // closes, however it closes).
    let settings_bt =
        app.settings_window.is_some() && app.panels.settings.page == settings::Page::Bluetooth;
    if app.bt.powered
        && (settings_bt
            || open == Some(PanelKind::Control)
                && app.panels.control.page == control::Page::Bluetooth)
    {
        subs.push(
            crate::subs::bt_search()
                .map(|()| Message::Control(control::Message::Page(control::Page::Bluetooth))),
        );
    }
    // Settings' Bluetooth page open: this computer can be found by other devices.
    if app.bt.powered && settings_bt {
        subs.push(
            crate::subs::bt_visible()
                .map(|()| Message::Control(control::Message::Page(control::Page::Bluetooth))),
        );
    }
    // The overview's pictures move with their windows while it is open (a playing video
    // plays): the compositor hands over a new picture each time a window changes.
    if open == Some(PanelKind::Overview) {
        subs.push(
            Subscription::run_with(overview::live_jobs(&app.hypr), |j| {
                let j = j.clone();
                crate::services::stream::forever("previews", move || {
                    crate::services::previews::live(j.clone())
                })
            })
            .map(|f| Message::Overview(overview::Message::Live(f))),
        );
    }
    // The file picker's folder kept current while it shows (GTK's chooser follows its folder
    // with a GFileMonitor; Finder's panels too): a download finishing, a file made by
    // another app.
    if open == Some(PanelKind::Files)
        && let Some(dir) = files::watching(&app.panels.files)
    {
        subs.push(crate::subs::folder(dir).map(|()| Message::Files(files::Message::Changed)));
        // Drives plugged in or pulled out: the sidebar's drives read again.
        subs.push(crate::subs::drives().map(|()| Message::Files(files::Message::Drives)));
    }
    // Media position is not signalled: read it while the panel shows it.
    if open == Some(PanelKind::Media)
        && media::current(&app.panels.media, &app.media).is_some_and(|p| p.playing)
    {
        // Smooth progress: redrawn ten times a second from the last read, re-read every 2 s.
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_secs(2))
                .map(|_| Message::Media(media::Message::Poll)),
        );
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_millis(100))
                .map(|_| Message::Media(media::Message::Tick)),
        );
    }
    Subscription::batch(subs)
}

/// A panel closed (or another took its place) without its question answered: the app or
/// service waiting on it hears "cancelled". The one place this happens, for every panel that
/// holds a question (the file picker, "Open with", the password prompt).
pub fn closed(app: &mut App, kind: PanelKind) {
    match kind {
        PanelKind::Files => files::closed(&mut app.panels.files),
        PanelKind::OpenWith => open_with::closed(&mut app.panels.open_with),
        PanelKind::Auth => app.panels.auth.closed(),
        // Its numbers go with it: opened again, it reads afresh, never shows old ones.
        PanelKind::Monitor => app.panels.monitor = monitor::State::default(),
        // The choice goes with it (and a colour picker's frozen screen); a share asked for
        // and not chosen is answered "cancelled" (the app waiting hears it at once).
        // A script's question closed unanswered: it hears "cancelled" at once.
        PanelKind::Launcher => {
            if let Some((id, _, _)) = app.panels.launcher.dmenu.take() {
                crate::ipc::answer(id, String::new());
            }
        }
        // Asked and not answered (Esc, another panel): the app hears "cancelled" at once.
        PanelKind::Share => {
            if let Some(a) = app.panels.share.asking.take() {
                crate::ipc::answer(a.id, String::new());
            }
        }
        PanelKind::Picker => {
            if let Some(p) = app.panels.picker.area()
                && let picker::Purpose::Share { id, .. } = p.purpose
            {
                crate::ipc::answer(id, String::new());
            }
            app.panels.picker = picker::State::default();
        }
        _ => {}
    }
}

impl PanelKind {
    /// Whether a click outside leaves it open: an app's file dialog, as GTK's and macOS's are
    /// modal (a stray click cancelled a half-typed Save, and the app had to ask again). Esc and
    /// Cancel still close it.
    pub fn modal(self) -> bool {
        matches!(self, PanelKind::Files)
    }

    /// Whether it takes the keyboard when it opens: a field to type in, or a question to
    /// answer with the keys (Esc and the arrows expected there).
    pub fn takes_keyboard(self) -> bool {
        matches!(
            self,
            PanelKind::Launcher
                | PanelKind::Clipboard
                | PanelKind::Emoji
                | PanelKind::Overview
                | PanelKind::Files
                | PanelKind::Auth
                | PanelKind::OpenWith
                | PanelKind::Picker
                | PanelKind::Share
        )
    }
}
