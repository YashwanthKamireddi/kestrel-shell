//! What a panel asks the shell to do: the answer of a panel's `update`, as iced's guide has a
//! screen return an `Action` to its parent (docs.rs/iced, "Pocket Guide"). A panel changes only
//! its own state; everything beyond it is one of these, carried out by the shell in `perform`,
//! the one place it happens. The list is the whole contract: a panel cannot do anything else.
#![deny(clippy::disallowed_methods)]

use crate::services::compositor;
use kestrel_runtime::Task;

pub enum Action<M> {
    None,
    /// Work for the panel itself (its answers come back as its own messages).
    Run(Task<M>),
    /// Work whose failure is said on the island: `what` failed, and why (nothing on success).
    /// For an action whose only answer is whether it worked (start a program, lock, a setting
    /// applied live): before, such failures stayed in the log.
    Try(&'static str, Task<Result<(), String>>),
    /// Say on the island that `what` failed, and why.
    Failed(String, String),
    /// Close the open panel.
    Close,
    /// Answer a script's question on the socket (`kestrel dmenu`): its number, the answer.
    Answer(u64, String),
    /// Ask the compositor (focus a window, start a program, open a file).
    Dispatch(compositor::Action),
    /// Close the panel, then this once the compositor shows its surface is gone
    /// (`App::after_close`). Sent earlier, a focus change was undone: Hyprland gives the
    /// keyboard back to the window it had when the panel's layer goes, and the focus request
    /// (IPC socket) and the layer's destruction (Wayland) have no order between them.
    CloseThen(compositor::Action),
    /// The same with one of the shell's own commands: a screenshot, which must not catch the
    /// panel that asked for it.
    CloseThenDo(crate::api::Command),
    /// Change the system (radios, sound, brightness, a network, a device…).
    Change(Change),
    /// The same, and `M` back to the panel once it is done (to read the result again).
    ChangeThen(Change, M),
    /// One of the shell's own commands (`api::Command`, what `kestrel <command>`, keybinds and
    /// Lua send as a line).
    Do(crate::api::Command),
    /// kestrel's own file question (`AskFile`) was answered: the file goes to whoever asked.
    Chosen(std::path::PathBuf),
    /// Show the file picker for a question whose answer comes back on its own channel
    /// (`filechooser::local`).
    Ask(crate::services::filechooser::Request),
    /// Show a panel on an output, hanging from `at` (a panel that waited for what it shows).
    Open {
        kind: super::PanelKind,
        output: kestrel_runtime::OutputId,
        at: kestrel_runtime::Rectangle,
    },
    /// Open Settings on a page.
    Settings(super::settings::Page),
    /// Open Settings › Windows on the rule for an app (its window class).
    WindowRule(String),
    /// Read Hyprland's state again now (windows moved since the last event).
    ReadHyprland,
    /// Put text on the clipboard and paste it into the window that had focus (an emoji, a
    /// snippet).
    Type(String),
    /// Put a clipboard history entry (by its key) back on the clipboard; with `paste`, also
    /// paste it into the window that had focus once the compositor has it.
    PasteClip {
        key: String,
        paste: bool,
    },
    /// Make this picture the wallpaper (saved in config.toml, shown at once).
    SetWallpaper(std::path::PathBuf),
    /// The folder the wallpaper picker shows (saved in config.toml), and show it again.
    WallpaperFolder(std::path::PathBuf),
    /// Ask the file picker (kestrel's own question); the choice comes back to the panel as
    /// `reply(path)`.
    AskFile {
        request: crate::services::filechooser::Request,
        reply: fn(std::path::PathBuf) -> M,
    },
    /// Say something in the island's OSD (a countdown's number).
    Notice(crate::ui::Icon, String),
    /// Take the OSD's message away.
    HideNotice,
    /// Change the notification list (the shell's: the bar's banners and history show it).
    Note(Note),
    /// Told when something happens (a port frees, a process ends: `app::watch`).
    TellWhen(crate::panels::action::Ask),
    /// Just done, and can be put back: kept on the one undo stack (`app::undo`), the island
    /// saying what was done with Undo on it where the surface does not show its own.
    Undoable(crate::panels::action::Undo),
    /// The last thing done put back (Ctrl+Z, an Undo button).
    Undo,
    /// Several, in order.
    Many(Vec<Action<M>>),
}

/// A change to the system the shell holds (radios, Do not disturb, night light, sound levels,
/// brightness, networks, devices): one list, carried out in one place (`App::change`), whoever
/// asks.
#[derive(Clone, Debug)]
pub enum Change {
    Wifi(bool),
    Bluetooth(bool),
    /// Wi-Fi or Bluetooth the other way from how they are now (the launcher's switches).
    FlipWifi,
    FlipBluetooth,
    /// Every radio off (Wi-Fi and Bluetooth), or back to how they were.
    Airplane,
    /// Do not disturb on or off.
    Dnd,
    /// Do not disturb for this many minutes (0: until turned off; u64::MAX: until morning).
    DndFor(u64),
    NightLight,
    /// Night light from sunset to sunrise by itself (or not).
    NightSchedule(bool),
    /// Night light's warmth (kelvin), kept in config.toml.
    NightTemperature(u32),
    Caffeine,
    /// Caffeine for this many minutes (0: until turned off).
    CaffeineFor(u64),
    /// A power mode (its page, the door on the Desk's Power line).
    Profile(crate::services::power::Profile),
    GameMode,
    /// Present (P17): the screens show one picture, Do not disturb on and night light off; or
    /// back. Which way by the screens as they are (a copy shown is presenting), never by
    /// kestrel's memory, which only says how to come back (`App::present_over`).
    Present,
    /// Present has started (its screens show one picture): what was before it remembered, Do
    /// not disturb on, night light off.
    Presenting(crate::services::displays::Layout),
    /// Charge to 100% once over the charge limit, until the charger is next unplugged (on),
    /// or back to the limit now (L5).
    TopUp(bool),
    Warp(bool),
    Tailscale(bool),
    SinkVolume(f32),
    SinkMute,
    SourceVolume(f32),
    SourceMute,
    /// The muted microphones apps record from, on again (a muted microphone's notice's Unmute).
    MicOn,
    /// The output and microphone used by default.
    Sink(String),
    Source(String),
    /// A port only another of its card's profiles has (a laptop's speakers while its
    /// headphones' profile is on): the card switched, and what it brings made the default.
    Port(crate::services::audio::Port),
    /// One app's volume and mute (all its streams), and the output it plays to.
    AppVolume(Vec<u32>, f32),
    AppMute(Vec<u32>),
    AppTo(Vec<u32>, String),
    /// A recording app's level, mute and microphone.
    RecVolume(Vec<u32>, f32),
    RecMute(Vec<u32>),
    RecTo(Vec<u32>, String),
    /// The output's balance, -1 (left) to 1 (right).
    Balance(f32),
    /// A sound card's mode (card, profile).
    CardMode(u32, String),
    Brightness(f32),
    /// The external monitor's own brightness (DDC/CI), 0 to 1.
    DdcBrightness(f32),
    /// Dimming of a screen without a settable backlight, 0 to 1.
    Dim(f32),
    /// Change settings in config.toml: written, then applied at once (the file watcher's
    /// reload afterwards finds nothing new), the same way a hand edit is applied.
    Settings(Vec<crate::config::Edit>),
    /// Join a network (its name, and how), shown in progress until it is so or fails.
    Join(String, crate::services::network::Command),
    Disconnect,
    ForgetNetwork(String),
    /// A saved network joins by itself when in range (or not).
    AutoJoin(String, bool),
    /// Connect (true) or disconnect a Bluetooth device, shown in progress until it is so.
    Device {
        path: String,
        connect: bool,
    },
    /// Pair with a device found nearby (one at a time).
    Pair(String),
    ForgetDevice(String),
}

/// What may be done to the notification list and its banners.
#[derive(Clone, Debug)]
pub enum Note {
    /// Take one away (the app is told it was dismissed).
    Dismiss(u32),
    /// Take away these (a group's card: exactly the ones it counts).
    DismissMany(Vec<u32>),
    ClearAll,
    /// Press one of its buttons (or the card itself: its default action).
    Invoke(u32, String),
    /// The card pressed with no action of its own: its app's window brought forward, or the
    /// app started, and the notification taken away (GNOME Shell's activation).
    Activate(u32),
    /// Take its banner off the screen; it stays in the list.
    HideBanner(u32),
    /// The pointer is on its banner (true): its time stops until it leaves.
    HoldBanner(u32, bool),
    /// An app's notifications from now on: 0 shown, 1 quiet (kept in the list, no banner),
    /// 2 off (dropped); the same rule Settings › Notifications sets. Or off for a while: 3 for
    /// an hour, 4 until tomorrow morning (kept in the state, lapsing by itself).
    AppRule(String, u8),
    /// An app's notifications come through Do not disturb and a focus session (true), or are
    /// held as the rest (`[notifications] through`).
    Through(String, bool),
    /// What was dismissed last brought back to the list (the Desk's Restore, Ctrl+Z).
    Restore,
    /// Its answer's field opened (`notifications::State::replying`): from a banner, which takes
    /// no keyboard, the Desk opens on it.
    Replying(u32),
    /// Its answer typed and sent, to its app alone; it goes from the list.
    Reply(u32, String),
}

impl<M> Action<M> {
    pub fn and(self, next: Action<M>) -> Action<M> {
        match self {
            Action::None => next,
            Action::Many(mut v) => {
                v.push(next);
                Action::Many(v)
            }
            a => Action::Many(vec![a, next]),
        }
    }
}

/// What to be told of, as asked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// Process `pid` (its name as shown) ends.
    Ends(u32, String),
    /// Nothing listens on the port any more (Command's port rows, Ctrl+K).
    Frees(u16),
    /// herdr pane `pane` (`label`: its name as shown) prints `text` (Ctrl+K on a terminal
    /// window showing it, in Command).
    Prints {
        pane: String,
        label: String,
        text: String,
    },
}

/// One thing done that can be put back, and what it takes to.
#[derive(Clone, Debug)]
pub enum Undo {
    /// Notifications dismissed (one, an app's group, Clear all), as they were: back in the list.
    Notifications(Vec<crate::services::notifications::Notification>),
    /// Clipboard history entries deleted (one, or all but the pinned): set aside in the
    /// history under `batch` (`services::clips::set_aside`), `count` of them.
    Clips { batch: u64, count: usize },
    /// Files moved to the Trash: each put back where it was.
    Trash(Vec<crate::services::trash::Trashed>),
    /// Settings written to config.toml (`said`: what was done, "Bar layout reset"), with the
    /// edits that write them back as they were.
    Config {
        said: &'static str,
        back: Vec<crate::config::Edit>,
    },
    /// The recent files' list cleared: its file as it was.
    RecentFiles(Vec<u8>),
}

/// A new number for a delete whose undo is kept (`Undo::Clips`): the history sets its entries
/// aside under it, in order with the undo on the disk writer.
pub fn batch() -> u64 {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
    NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
}

impl Change {
    /// Joining `n`: at once when it is saved or open; None when it needs a password first.
    pub fn join(n: &crate::services::network::Network) -> Option<Change> {
        if n.active || !(n.known || !n.secure) {
            return None;
        }
        let cmd = if n.known {
            crate::services::network::Command::Connect(n.ssid.clone())
        } else {
            crate::services::network::Command::ConnectNew {
                ssid: n.ssid.clone(),
                ap: n.ap.clone(),
                password: None,
            }
        };
        Some(Change::Join(n.ssid.clone(), cmd))
    }
}

impl Undo {
    /// What was done, in words, for the island's reply; None where the surface that did it
    /// shows its own Undo in place (the Desk's Restore row, the file picker's foot): one home
    /// for each.
    pub fn said(&self) -> Option<String> {
        match self {
            Undo::Notifications(_) | Undo::Trash(_) => None,
            Undo::Clips { count: 1, .. } => Some("Clip deleted".into()),
            Undo::Clips { count, .. } => Some(format!(
                "{} clips deleted",
                crate::ui::fmt::count(*count).as_str()
            )),
            Undo::Config { said, .. } => Some((*said).to_string()),
            Undo::RecentFiles(_) => Some("Recent files cleared".into()),
        }
    }
}
