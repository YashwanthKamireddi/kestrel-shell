//! Panels: what hangs from the bar. Each panel is a view built only from the component kit.

pub mod action;
pub mod approve;
pub mod auth;
pub mod capture;
pub mod clipboard;
pub mod command;
pub mod cx;
pub mod desk;
pub mod files;
pub mod markup;
pub mod media;
pub mod menu;
pub mod notifications;
pub mod open_with;
pub mod overview;
pub mod picker;
pub mod power;
pub mod quicklook;
pub mod registry;
pub mod settings;
pub mod share;
pub mod tray;
pub mod wallpaper;
pub mod window_menu;

pub use crate::api::names::PanelKind;
use crate::services::tray as tray_service;

/// A surface's entry in the registry (`registry::of`), for its kind (`PanelKind` is the API's
/// name of it, `api::names`).
pub trait PanelSpec {
    fn spec(self) -> &'static registry::Spec;
}

impl PanelSpec for PanelKind {
    fn spec(self) -> &'static registry::Spec {
        registry::of(self)
    }
}

/// Per-panel UI state that outlives a single open.
#[derive(Default)]
pub struct State {
    /// The month the Desk's Today shows.
    pub calendar: desk::column::today::Month,
    pub power: power::State,
    pub menu: menu::State,
    pub capture: capture::State,
    pub desk: desk::State,
    pub media: media::State,
    pub tray: tray::State,
    pub command: command::State,
    pub wallpaper: wallpaper::State,
    pub overview: overview::State,
    pub settings: settings::State,
    pub files: files::State,
    pub open_with: open_with::State,
    pub auth: auth::State,
    pub notifications: notifications::State,
    pub picker: picker::State,
    pub share: share::State,
    pub markup: markup::State,
}

impl State {
    /// The Wi-Fi networks or nearby devices changed: every list of them keeps its rows in
    /// place (the control centre's and Settings').
    pub fn lists_changed(
        &mut self,
        net: &crate::services::network::State,
        bt: &crate::services::bluetooth::State,
    ) {
        self.desk.lists_changed(net, bt);
        self.settings.lists_changed(net, bt);
    }
}

/// `f` on the blocking pool, its panic an error the panel shows (`what` names the job, in
/// words). Each job's `.await.unwrap_or_default()` read a panic as an empty result: a panic in
/// the clipboard's read showed an empty history, as if nothing had been copied (QA 2026-12-05).
pub async fn blocking<T: Send + 'static>(
    what: &'static str,
    f: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tokio::task::spawn_blocking(f).await.map_err(|e| {
        log::error!("{what}: the background job failed: {e}");
        format!("{what} failed inside kestrel ({e})")
    })
}

#[derive(Clone, Debug)]
pub enum Message {
    Calendar(desk::column::today::MonthMessage),
    Power(power::Message),
    Capture(capture::Message),
    Desk(desk::Message),
    Media(media::Message),
    Notifications(notifications::Message),
    Tray(tray::Message),
    Command(command::Message),
    Wallpaper(wallpaper::Message),
    Overview(overview::Message),
    Share(share::Message),
    Markup(markup::Message),
    Settings(settings::Message),
    Files(files::Message),
    OpenWith(open_with::Message),
    Auth(auth::Message),
    /// The agent approval card's buttons (shown only by the prompt process).
    Approve(approve::Message),
    /// A navigation key while a panel is open, and the window it was typed in.
    Key(kestrel_runtime::SurfaceId, Key),
    /// Type to find on a panel that moves its own choice (`registry::Keyboard::owns_keys`): the letters just
    /// typed, and the window they were typed in (`render::input::find`).
    Find(kestrel_runtime::SurfaceId, String),
    /// Escape: it backs out of what the open panel shows over its own content (the launcher's
    /// actions for a window, the overview's menu), else closes the panel.
    Escape,
    /// A key combination pressed while Settings records a shortcut, and the window it was
    /// typed in (only Settings' own is recorded).
    Combo(kestrel_runtime::SurfaceId, String),
    /// Left click on a tray icon.
    TrayActivate(tray_service::Item),
    // What a surface asks of the shell beyond itself: the shell's message of the same name
    // (`app::Message`), which `app::dispatch::panels` turns these into, so a view sends only
    // the surfaces' own message (`ui::core::View`).
    /// Open a route under the item at the given box (a bar item's press, `modules::kit::opens`).
    Open(
        registry::Route,
        kestrel_runtime::OutputId,
        kestrel_runtime::Rectangle,
    ),
    /// Close the open panel.
    Close,
    /// One of the shell's own commands.
    Run(crate::api::Command),
    /// Ask the compositor.
    Dispatch(crate::services::compositor::Action),
    /// Change the system.
    Change(crate::panels::action::Change),
    /// Several, in order.
    Batch(Vec<Message>),
    /// Open the tray panel on an item's menu, or (None) on the list of every item.
    TrayMenu(
        Option<tray_service::Item>,
        kestrel_runtime::OutputId,
        Option<kestrel_runtime::Rectangle>,
    ),
    /// Scroll on the status cluster.
    VolumeStep(f32),
    /// The wheel or touchpad over the workspaces (lines).
    WorkspaceScroll(f32),
    /// The pointer arrived over the island (true) or left it.
    IslandHover(bool),
    /// The pointer arrived over the island's expanded card (true) or left it.
    CardHover(bool),
    /// Go to the window an agent session runs in.
    FocusAgent(crate::services::agents::SessionId),
    /// The break reminder answered: Snooze (`true`) or Done.
    Break(bool),
    /// End the screen recording shown.
    StopRecording,
    /// Dictation under way cancelled (a press on its pop-up): nothing it heard is typed.
    CancelDictation,
    /// The island's word on the last sleep's drain pressed.
    SleepTold,
    /// The island's return digest pressed.
    DigestRead,
    /// A Lua widget pressed.
    LuaClick(String),
    /// Something asked of the timer, stopwatch or alarms (`crate::clocks`).
    Clock(crate::clocks::Ask),
    /// Told once when something comes (a process ends, a port frees: `app::watch`).
    TellWhen(crate::panels::action::Ask),
    /// Copy a colour as this text (one of its formats), announced as that colour.
    CopyColour(picker::colour::Rgb, String),
    /// Join the Wi-Fi network a QR code read off the screen gives.
    JoinCode(crate::services::qr::Wifi),
    /// A command line as typed (a module's `kestrel:` action), read as the socket reads one.
    Ipc(String),
    /// A click on the island's pop-up: opens it into its card, or closes the card.
    ExpandOsd,
    /// The last thing done put back (an Undo button).
    Undo,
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
    /// Enter with Ctrl held (a field's `held_enter_to_panel`).
    CtrlEnter,
    Space,
    /// F2: rename what is selected.
    Rename,
    /// Ctrl and a letter a text field has no use for (the file picker's Ctrl+L where to go,
    /// Ctrl+H hidden files, Ctrl+N a new folder, Ctrl+T its file types, Ctrl+D the selection to
    /// the Trash and Ctrl+Z back), and Ctrl+A in
    /// an empty field (choose everything), as GTK's chooser takes them.
    Ctrl(char),
    /// What can be done to the chosen thing (a window's actions): Ctrl+K (Raycast's key), the
    /// Menu key or Shift+F10 (a right click from the keyboard).
    Actions,
    /// Alt and a digit: the row of that number in the list shown (Alt+1 the first), as
    /// PowerToys' Command Palette runs one.
    Nth(usize),
    /// Shift with ↑ (-1) or ↓ (1): the rows passed over marked, where a list marks rows
    /// (Command's act on many, `command::many`); everywhere else the arrow alone.
    Mark(i32),
    /// Shift with ← (-1) or → (1): what the keys chose moved that way, where a surface moves
    /// things (the switcher's window to the workspace before or after its own); everywhere
    /// else the arrow alone.
    Move(i32),
}
