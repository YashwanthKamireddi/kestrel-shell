//! The Desk (kestrel 2, docs/DESIGN-v2-2026-12-14.md §2.2, Super+A): one full-height sheet at
//! the screen's right edge, its sections in one keyboard-navigable column (`desk`), and the
//! pages opened in place of the column with a back row: the notifications, what plays, the
//! day, the coding agents and the AirPods (the panels it took in, `desk`'s own pages), and
//! Wi-Fi, Bluetooth, sound, night light, power mode, Do not disturb, Caffeine, EasyEffects,
//! Cloudflare WARP and Tailscale. (Its kind and name stay `control`: `kestrel toggle control`
//! opens it; `toggle notifications`, `media`, `calendar`, `weather`, `agents` and `airpods`
//! open it on their page.)

use super::action::Action as Act;
use super::cx::{Cx, Light};
/// The Desk's pages are the API's names (`api::names::DeskPage`).
pub use crate::api::names::DeskPage;
use crate::panels::action::Change;
use crate::services::{audio, network, power, toggles};
use crate::theme::Scheme;
use crate::theme::tok;
use crate::ui::{self, Icon};
use kestrel_runtime::Task;

type Action = Act<Message>;

// One file per page (its view and what only it uses), the Desk's column in `desk`; this file
// keeps the state, messages, update and what every page shares. Public pieces are re-exported,
// so `column::device_icon` and the like keep their paths.
pub mod bt_page;
pub mod column;
mod night;
mod power_page;
mod quiet;
pub mod sound;
pub mod system;
mod vpn;
mod wifi;
pub use bt_page::*;
pub use column::quick::{TILES, chosen};
pub use quiet::*;
pub use sound::*;
#[cfg(any(test, feature = "testing"))]
pub use wifi::code_picture;

/// A level of the Desk: a page, or a row's action menu over it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Route {
    Page(DeskPage),
    /// The menu under a row (its key: Ctrl+K or a right click), and the keyboard's place in it
    /// while a search field has the keyboard (the Notifications page's: its arrows and Enter
    /// go to the menu).
    Menu(String, usize),
}

impl Default for Route {
    fn default() -> Self {
        Route::Page(DeskPage::Main)
    }
}

#[derive(Default)]
pub struct State {
    /// The Desk's back stack: the column, the pages the user went through, the page shown (`page`),
    /// and a row's action menu over it when one is open (`menu`). The head's ←, the ← key, Esc
    /// and Backspace on an empty search pop it (`Message::Back`).
    pub nav: crate::ui::nav::Stack<Route>,
    /// The Wi-Fi list's order while its page is open (ssids): sorted fresh on opening, then
    /// kept, so a rescan never moves the row under the pointer; new networks join at the end.
    pub wifi_order: Vec<String>,
    /// Every network the open Wi-Fi page has shown, as last reported: one a scan misses for a
    /// moment keeps its row until the page opens again (its rows below jumped up, and a
    /// click landed on the network that slid under the pointer, 2026-11-21), as macOS's Wi-Fi
    /// menu keeps its rows.
    pub wifi_seen: Vec<network::Network>,
    /// The same for Bluetooth's nearby devices (paths): found ones join at the end.
    pub nearby_order: Vec<String>,
    /// The same for the paired devices (paths): sorted on opening (connected first), then
    /// kept. The service sorts connected ones first, so disconnecting the AirPods moved their
    /// row below the other pair, under the pointer (2026-12-03).
    pub device_order: Vec<String>,
    /// The Wi-Fi's last scan when the open Wi-Fi page asked for one (`network::State::
    /// last_scan`): it looks for networks until that changes, then an empty list is empty.
    /// Before, "Looking for networks…" stayed for good when a scan found none.
    scan_from: Option<i64>,
    /// Network waiting for a password: (ssid, access point, typed text).
    pub password: Option<(String, String, String)>,
    /// The tailnet as last read: live while its page shows (tailscaled's bus, `vpn::tailnet`).
    tailnet: Option<crate::services::vpn::Tailnet>,
    /// Why the tailnet could not be read, while it could not.
    ts_unread: Option<String>,
    /// What WARP says about itself, as last read.
    warp: Option<crate::services::vpn::Warp>,
    /// A Tailscale action that failed, and why.
    ts_error: Option<String>,
    /// Peers pinged: address → round trip ("23 ms", or "no reply").
    pings: std::collections::HashMap<String, String>,
    /// Night light warmth while the slider moves (kelvin).
    pub kelvin: Option<u32>,
    /// The Sound page's app whose device list is open.
    sound_open: Option<String>,
    /// The Wi-Fi network whose details page is open.
    network: Option<String>,
    /// Its Forget was pressed once.
    forget_net: bool,
    /// A hidden network being typed in: name and password.
    pub hidden: (String, String),
    /// Its Join was pressed: the page stays, saying "Connecting…" or why it failed, until the
    /// network is joined, then the list shows (macOS's join dialog does the same).
    joining_hidden: bool,
    /// The open network's QR code (its name, the code drawn), while its Share page shows. It
    /// holds the password: gone when the page or the panel goes (`closed`).
    pub share: Option<(String, crate::ui::Picture)>,
    /// Why the open network could not be shared (said on its page).
    share_error: Option<String>,
    /// What keeps the screen on besides Caffeine, while Caffeine's page shows (`read_holders`),
    /// or why it could not be read.
    pub holders: Option<Result<Vec<Holder>, String>>,
    /// The read loop in effect (a page opened again starts a new one; an older one's answers
    /// end it, so one loop runs, never one more per visit: QA 2026-12-05). None: no loop.
    holders_loop: Option<u64>,
    /// EasyEffects' presets (microphone, sound), read when its page opens.
    pub presets: (Vec<String>, Vec<String>),
    /// The action in the open menu that asked once (its menu's key, its words): the next
    /// press of it acts (`column::press_of`). Gone with the menu.
    pub asked: crate::ui::core::Asked<(String, String)>,
    /// Whether every Claude Code folder is connected to kestrel (`agent_setup`), read when the
    /// Agents page opens: with no session, the page says why nothing is reported (K19).
    pub agents_connected: Option<bool>,
    /// The machine as last read, while the System page shows (`services::system::detail`);
    /// read before the page opens from outside (`system::ask`).
    machine: Option<crate::services::system::Detail>,
    /// The System page asked for from outside, its first reading on the way (`system::ask`).
    machine_asked: bool,
}

/// An app keeping the screen on: its name, its icon file (prepared off the UI thread) and why.
#[derive(Clone, Debug, PartialEq)]
pub struct Holder {
    pub name: String,
    pub icon: Option<std::path::PathBuf>,
    pub why: String,
}

/// How often Caffeine's page reads its list again while it shows (inhibitors come and go
/// with a video; logind signals none of them).
const HOLDERS_EVERY: std::time::Duration = std::time::Duration::from_secs(2);

/// What keeps the screen on now, after `wait`: kestrel idle's holders (ScreenSaver apps, logind
/// inhibitors) and the windows Hyprland says inhibit idle (a video in a Wayland browser), one
/// row per app, each icon prepared here so the page never decodes one.
/// An EasyEffects action, its failure said where it was asked.
fn effects_did(
    what: &'static str,
    f: impl std::future::Future<Output = Result<(), String>> + Send + 'static,
) -> Action {
    Act::Run(Task::perform(f, move |r| {
        Message::EffectsDone(r.err().map(|why| (what, why)))
    }))
}

fn read_holders(round: u64, wait: std::time::Duration) -> Action {
    Act::Run(Task::perform(
        async move {
            tokio::time::sleep(wait).await;
            let held = crate::services::idle::holders().await?;
            let windows = crate::services::hyprland::snapshot()
                .await
                .ok_or("Hyprland did not answer")?
                .windows;
            tokio::task::spawn_blocking(move || holders_from(held, &windows))
                .await
                .map_err(|e| e.to_string())
        },
        move |r| Message::Holders(round, r),
    ))
}

/// One row per app: a program's path is its file's name ("/opt/brave/brave" is Brave), named
/// as its desktop entry names it; the same app's reasons joined.
fn holders_from(
    held: Vec<(String, String)>,
    windows: &[crate::services::hyprland::Window],
) -> Vec<Holder> {
    use crate::services::apps;
    let from_windows = windows.iter().filter(|w| w.inhibiting_idle).map(|w| {
        let why = if w.fullscreen >= 2 {
            "Full screen"
        } else {
            "Keeps the screen on"
        };
        (w.class.clone(), why.to_string())
    });
    let mut out: Vec<Holder> = Vec::new();
    for (app, why) in held.into_iter().chain(from_windows) {
        let class = app.rsplit('/').next().unwrap_or(&app).to_string();
        let name = apps::name_for_class(&class);
        if name.is_empty() {
            continue;
        }
        match out.iter_mut().find(|h| h.name.eq_ignore_ascii_case(&name)) {
            Some(h) => {
                if !why.is_empty() && !h.why.contains(&why) {
                    h.why = if h.why.is_empty() {
                        why
                    } else {
                        format!("{}, {why}", h.why)
                    };
                }
            }
            None => {
                let icon =
                    apps::icon_for_class(&class).and_then(|i| crate::services::icons::lookup(&i));
                if let Some(p) = &icon {
                    let _ = crate::ui::sharp_file(p, AUDIO_APP_ICON);
                }
                out.push(Holder { name, icon, why });
            }
        }
    }
    out
}

/// The panel closed: the network's code (its password, in a picture) goes with it.
/// The Desk's state for a new opening: everything afresh but the machine read for it just
/// before (`system::ask`), so the System page opens with its readings on its first frame.
pub fn opening(old: &mut State) -> State {
    State {
        machine: old.machine.take(),
        ..State::default()
    }
}

pub fn closed(st: &mut State) {
    st.share = None;
    st.share_error = None;
    st.holders_loop = None;
    // A Forget asked once holds only on its page: left armed, the next visit's first press
    // forgot the device (or network) at once.
    st.asked.clear();
    st.forget_net = false;
}

impl State {
    /// The page shown (the newest page on the back stack: a menu stands over it).
    pub fn page(&self) -> DeskPage {
        self.nav
            .iter()
            .rev()
            .find_map(|r| match r {
                Route::Page(p) => Some(*p),
                Route::Menu(..) => None,
            })
            .unwrap_or_default()
    }

    /// Shown on `page` as if reached by hand: its back stack its declared parents
    /// (`Page::parent`). The pages' screen pictures set their page so.
    pub fn seed(&mut self, page: DeskPage) {
        self.nav = crate::ui::nav::Stack::seeded(Route::Page(page), |r| match r {
            Route::Page(p) => p.parent().map(Route::Page),
            Route::Menu(..) => None,
        });
    }

    /// To `page` from inside the Desk: the menu open over this page goes with it.
    fn to(&mut self, page: DeskPage) {
        self.nav.remove(|r| matches!(r, Route::Menu(..)));
        self.nav.go(Route::Page(page));
    }

    /// The row whose action menu is open (its key), if one is.
    pub fn menu(&self) -> Option<&str> {
        match self.nav.top() {
            Route::Menu(key, _) => Some(key),
            Route::Page(_) => None,
        }
    }

    /// The keyboard's place in the open menu.
    pub fn menu_at(&self) -> usize {
        match self.nav.top() {
            Route::Menu(_, at) => *at,
            Route::Page(_) => 0,
        }
    }

    /// The keyboard to row `at` of the open menu.
    pub fn menu_to(&mut self, at: usize) {
        if let Route::Menu(_, n) = self.nav.top_mut() {
            *n = at;
        }
    }

    /// The menu under row `key` opened, in place of any open one (None: closed).
    pub fn set_menu(&mut self, key: Option<String>) {
        self.nav.remove(|r| matches!(r, Route::Menu(..)));
        self.asked.clear();
        if let Some(key) = key {
            self.nav.go(Route::Menu(key, 0));
        }
    }

    /// The Wi-Fi networks or nearby devices changed: the lists keep their rows where they
    /// are; found ones join at the end (called by the shell after each report).
    pub fn lists_changed(&mut self, net: &network::State, bt: &crate::services::bluetooth::State) {
        // Rows stay: found ones join at the end, missed ones keep their place (`wifi_seen`),
        // while the page is open (opening it starts afresh).
        let open = matches!(
            self.page(),
            DeskPage::Wifi | DeskPage::Network | DeskPage::OtherNetwork
        );
        for n in net.networks.iter().filter(|_| open) {
            match self.wifi_seen.iter_mut().find(|s| s.ssid == n.ssid) {
                Some(s) => *s = n.clone(),
                None => self.wifi_seen.push(n.clone()),
            }
            if !self.wifi_order.contains(&n.ssid) {
                self.wifi_order.push(n.ssid.clone());
            }
        }
        // One a scan missed keeps its row, but whether it is saved follows the saved list:
        // forgotten while out of the scan, it still said Saved and opened an empty page.
        for s in self.wifi_seen.iter_mut().filter(|_| open) {
            if !net.networks.iter().any(|n| n.ssid == s.ssid) {
                s.known = net.saved.iter().any(|k| k.ssid == s.ssid);
            }
        }
        // The hidden network joined: its page gives way to the list, which shows it joined.
        if self.joining_hidden
            && net.ssid.as_deref() == Some(self.hidden.0.trim())
            && self.page() == DeskPage::OtherNetwork
        {
            self.hidden = Default::default();
            self.joining_hidden = false;
            self.to(DeskPage::Wifi);
        }
        keep_order(
            &mut self.nearby_order,
            bt.nearby.iter().map(|d| d.path.as_str()),
        );
        keep_order(
            &mut self.device_order,
            bt.devices.iter().map(|d| d.path.as_str()),
        );
        // A paired device's menu goes with its row (forgotten, or gone with Bluetooth off):
        // left open unseen, the next Back closed it instead of going back.
        let gone = self
            .menu()
            .and_then(|k| k.strip_prefix("dev-"))
            .is_some_and(|path| !bt.powered || !bt.devices.iter().any(|d| d.path == path));
        if gone {
            self.set_menu(None);
        }
    }
}

/// Whether the control centre is waiting for typing (a Wi-Fi password).
pub fn typing(st: &State) -> bool {
    st.password.is_some() || st.page() == DeskPage::OtherNetwork
}

/// Whether the control centre asks for or shows a network's password (its field, or the
/// network's code on its Share page): kept out of screen shares then (`App::panel_private`).
pub fn secret(st: &State) -> bool {
    typing(st) || st.share.is_some()
}

#[derive(Clone, Debug)]
pub enum Message {
    /// To a page from inside the Desk (a row, a tile's details): back down to it when the user came
    /// from it, else one more on the back stack (`ui::nav::Stack::go`).
    Page(DeskPage),
    /// Shown on a page from outside (a bar item, a key, `kestrel open desk/<page>`): the back
    /// stack seeded from the declared parents, the same whichever page was open (`State::seed`).
    Show(DeskPage),
    /// One level back (the head's ←, the ← key, Esc, Backspace on an empty search): an open
    /// menu, else the page; the one back handler, nothing at the column (Esc closes the Desk
    /// there).
    Back,
    Wifi(bool),
    Bluetooth(bool),
    /// Every radio off (Wi-Fi and Bluetooth), or back to how they were.
    Airplane,
    Dnd,
    /// Do not disturb for this many minutes (0: until turned off; u64::MAX: until morning).
    DndFor(u64),
    /// Caffeine for this many minutes (0: until turned off).
    CaffeineFor(u64),
    NightLight,
    Caffeine,
    GameMode,
    Warp(bool),
    Tailscale(bool),
    SinkVolume(f32),
    SinkMute,
    SourceVolume(f32),
    SourceMute,
    /// The microphone used by default.
    Source(String),
    /// One app's volume (all its streams).
    AppVolume(Vec<u32>, f32),
    AppMute(Vec<u32>),
    /// Open (or close) an app's list of devices (its key: name, "rec:" for recording).
    AppPick(Option<String>),
    /// An app to this output / a recording app to this microphone.
    AppTo(Vec<u32>, String),
    RecTo(Vec<u32>, String),
    /// A recording app's level and mute.
    RecVolume(Vec<u32>, f32),
    RecMute(Vec<u32>),
    /// The output's balance, -1 (left) to 1 (right).
    Balance(f32),
    /// A sound card's mode (card, profile).
    CardMode(u32, String),
    Brightness(f32),
    /// Dimming of a screen without a settable backlight, 0 to 1.
    Dim(f32),
    /// The external monitor's own brightness (DDC/CI), 0 to 1.
    DdcBrightness(f32),
    Join(network::Network),
    Password(String),
    SubmitPassword,
    Disconnect,
    Device(String, bool),
    /// Pair with a device found nearby.
    Pair(String),
    /// Forget a paired device (asked first in its menu: `column::press_of`).
    Forget(String),
    Sink(String),
    /// An output or microphone another of its card's profiles brings (`Change::Port`).
    Port(crate::services::audio::Port),
    /// Night light warmth, 0 (warmest) to 1 (coolest), while dragging; then done.
    Warmth(f32),
    WarmthDone,
    SetProfile(power::Profile),
    /// Present, or back (`Change::Present`).
    Present,
    /// Charge to 100% once over the limit, or back to it (`Change::TopUp`).
    TopUp(bool),
    /// The tailnet read again, or why it could not be.
    Tailnet(Result<crate::services::vpn::Tailnet, String>),
    /// What WARP says (None: its service is off), or why it could not be read: live while
    /// its page shows (`vpn::warp_live`), and after a mode is chosen.
    WarpInfo(Result<Option<crate::services::vpn::Warp>, String>),
    WarpMode(String),
    /// A change to the tailnet (a setting, the exit node, logging out): what changed comes
    /// back on tailscaled's bus.
    Tailscale2(crate::services::vpn::TsCommand),
    TailscaleDone(Result<(), String>),
    Ping(String),
    Pinged(String, Option<String>),
    Login,
    /// Copy a tailnet address.
    CopyIp(String),
    /// Open a Wi-Fi network's details.
    NetworkInfo(String),
    /// Share the open network as a QR code: its password asked of NetworkManager.
    Share,
    /// Its code made (the network's name, the code), or why not.
    Shared(Result<(String, crate::services::qr::Code), String>),
    /// Forget the open network: the first press asks, the second removes it.
    ForgetNetwork,
    /// The open network joins by itself when in range (or not).
    AutoJoin(bool),
    HiddenName(String),
    HiddenPassword(String),
    JoinHidden,
    /// The Wi-Fi page's scan asked for: refused, nothing is waited for.
    Scanned(Result<(), String>),
    /// A header button: Settings, or a panel opened.
    Open(crate::api::Command),
    Lock,
    /// What keeps the screen on, read by loop `round` (`read_holders`).
    Holders(u64, Result<Vec<Holder>, String>),
    /// EasyEffects started (with its last presets) or quit.
    Effects,
    /// Its effects on (true) or bypassed.
    EffectsOn(bool),
    /// A preset loaded.
    EffectsPreset(crate::services::easyeffects::Side, String),
    /// Its own window.
    EffectsWindow,
    /// Its presets, read.
    Presets(Vec<String>, Vec<String>),
    /// An EasyEffects action done, or what failed and why.
    EffectsDone(Option<(&'static str, String)>),
    /// A row's action menu opened (its key), or closed (the same again, or None).
    Menu(Option<String>),
    /// An action in that menu asked its question (its menu's key, its words): the next press
    /// acts (`column::press_of`).
    Ask(Option<(String, String)>),
    /// How an agent's state is told (`[agents] waiting`, `failed` or `done`).
    Tell(&'static str, crate::config::Tell),
    /// Whether every Claude Code folder is connected to kestrel, as read.
    AgentsConnected(bool),
    /// The machine read again (the System page, every 1.5 s while it shows).
    Machine(crate::services::system::Detail),
    /// End an app (its top process, its name): the first press asks in its row, the second
    /// ends it.
    End(u32, String),
}

/// An app playing or recording sound, in the Sound page's list.
pub const AUDIO_APP_ICON: f32 = 24.0;

/// Night light's range, warmest to coolest (kelvin).
pub const WARMEST: f32 = 2500.0;
pub const COOLEST: f32 = 6000.0;

/// The page on top of the back stack is shown: what was half done on the one left goes (its
/// menu, a password being typed, a network's code), and the page reads what it shows.
fn shown(st: &mut State, cx: &Cx<'_>) -> Action {
    let p = st.page();
    st.password = None;
    // What was half done on another page goes: an app's device list opened on Sound, the
    // warmth last dragged (shown until its page is left: the setting's own value comes back
    // only once it is written and read again), a hidden network typed in (its password too).
    st.sound_open = None;
    st.kelvin = None;
    if p != DeskPage::OtherNetwork {
        st.hidden = Default::default();
        st.joining_hidden = false;
    }
    closed(st);
    if p != DeskPage::System {
        system::left(st);
    }
    match p {
        DeskPage::Bluetooth => {
            st.nearby_order.clear();
            st.device_order.clear();
            keep_order(
                &mut st.device_order,
                cx.bt.devices.iter().map(|d| d.path.as_str()),
            );
        }
        DeskPage::Wifi => {
            st.wifi_order.clear();
            st.wifi_seen = cx.net.networks.clone();
            keep_order(
                &mut st.wifi_order,
                cx.net.networks.iter().map(|n| n.ssid.as_str()),
            );
            st.scan_from = Some(cx.net.last_scan);
            return Act::Run(Task::perform(
                network::try_command(network::Command::Scan),
                Message::Scanned,
            ));
        }
        // Read off the UI thread (each folder's settings.json): the page says why
        // nothing is reported when Claude Code is not connected.
        DeskPage::Agents => {
            return Act::Run(Task::perform(
                super::blocking("Reading Claude Code's settings", || {
                    let all = crate::agent_setup::all();
                    !all.is_empty() && all.iter().all(crate::agent_setup::Folder::connected)
                }),
                // Unread, nothing is said (the row is the why, not a guess).
                |r| Message::AgentsConnected(r.unwrap_or(true)),
            ));
        }
        DeskPage::Caffeine => {
            // Numbered across the process: the panel's state starts afresh at each
            // opening, and a loop from an earlier opening must never match.
            static ROUNDS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
            let round = ROUNDS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            st.holders_loop = Some(round);
            return read_holders(round, std::time::Duration::ZERO);
        }
        // Read at once (the service's last reading starts the span: `detail_now`), then every
        // 1.5 s while it shows (`app::route::subscription`).
        DeskPage::System => {
            // Opened from outside, it was read just before (`system::ask`): read again in
            // 1.5 s by the page's subscription.
            if st.machine.is_some() {
                return Act::None;
            }
            return Act::Run(Task::perform(
                crate::services::system::detail_now(None),
                Message::Machine,
            ));
        }
        DeskPage::EasyEffects => {
            use crate::services::easyeffects::{Side, presets};
            return Act::Run(Task::perform(
                super::blocking("Reading EasyEffects' presets", || {
                    (presets(Side::Input), presets(Side::Output))
                }),
                // The read failing is said, never shown as no presets.
                |r| match r {
                    Ok((i, o)) => Message::Presets(i, o),
                    Err(why) => Message::EffectsDone(Some(("Presets", why))),
                },
            ));
        }
        _ => {}
    }
    Act::None
}

pub fn update(st: &mut State, m: Message, cx: &Cx<'_>) -> Action {
    let change = Act::Change;
    match m {
        Message::Page(p) => {
            st.to(p);
            shown(st, cx)
        }
        Message::Show(p) => {
            st.seed(p);
            shown(st, cx)
        }
        // A menu closed leaves its page as it was; a page left, the one under it is shown.
        Message::Back => match st.nav.pop() {
            Some(Route::Page(_)) => shown(st, cx),
            Some(Route::Menu(..)) => {
                st.asked.clear();
                Act::None
            }
            None => Act::None,
        },
        Message::Effects => {
            use crate::services::easyeffects as ee;
            if cx.effects.is_some() {
                effects_did("EasyEffects not quit", ee::quit())
            } else if !ee::starting() {
                // Its socket appearing says it is up (`easyeffects::stream`).
                ee::mark_starting();
                effects_did("EasyEffects not started", ee::start())
            } else {
                Act::None
            }
        }
        Message::EffectsOn(on) => effects_did(
            "EasyEffects not changed",
            crate::services::easyeffects::set_bypass(!on),
        ),
        Message::EffectsPreset(side, name) => effects_did(
            "Preset not loaded",
            crate::services::easyeffects::load(side, name),
        ),
        Message::EffectsWindow => Act::Close.and(effects_did(
            "EasyEffects not opened",
            crate::services::easyeffects::show(),
        )),
        Message::EffectsDone(None) => Act::None,
        Message::EffectsDone(Some((what, why))) => Act::Notice(Icon::Ban, format!("{what}: {why}")),
        Message::Scanned(r) => {
            if let Err(why) = r {
                log::info!("wifi: scan not started ({why})");
                st.scan_from = None;
            }
            Act::None
        }
        Message::Presets(i, o) => {
            st.presets = (i, o);
            Act::None
        }
        Message::Machine(d) => {
            // A reading that found no cores is none (/proc unreadable): the last one stays.
            if !d.cores.is_empty() {
                st.machine = Some(d);
            }
            Act::None
        }
        Message::End(pid, name) => {
            if !st.asked.press(system::end_key(pid)) {
                return Act::None;
            }
            // Refused (gone already, part of the desktop, not ours: read from the process
            // itself, so a pid reused since the reading is checked again): said, not lost.
            match crate::services::system::end(pid) {
                Ok(()) => {
                    if let Some(d) = &mut st.machine {
                        d.apps.retain(|a| a.pid != pid);
                    }
                    Act::None
                }
                Err(why) => Act::Notice(Icon::Ban, format!("{name} not ended: {why}")),
            }
        }
        Message::Holders(round, h) => {
            // Read again while the page shows; a page left, a panel closed or a newer loop
            // ends this one.
            if st.holders_loop != Some(round) || st.page() != DeskPage::Caffeine {
                return Act::None;
            }
            st.holders = Some(h);
            read_holders(round, HOLDERS_EVERY)
        }
        // Warmth follows the slider at once (night light's own tool); kept when let go.
        Message::Warmth(v) => {
            let k = (WARMEST + v.clamp(0.0, 1.0) * (COOLEST - WARMEST)).round() as u32;
            let k = k / 100 * 100;
            st.kelvin = Some(k);
            Act::Try(
                "Warmth not changed",
                Task::future(toggles::set_temperature(k)),
            )
        }
        Message::WarmthDone => match st.kelvin {
            Some(k) => change(Change::NightTemperature(k)),
            None => Act::None,
        },
        Message::SetProfile(p) => change(Change::Profile(p)),
        Message::Present => change(Change::Present),
        Message::TopUp(on) => change(Change::TopUp(on)),
        Message::Tailnet(t) => {
            (st.tailnet, st.ts_unread) = match t {
                Ok(t) => (Some(t), None),
                Err(why) => (None, Some(why)),
            };
            Act::None
        }
        Message::WarpInfo(Ok(w)) => {
            st.warp = w;
            Act::None
        }
        Message::WarpInfo(Err(why)) => Act::Notice(Icon::Ban, format!("WARP: {why}")),
        Message::WarpMode(m) => {
            if let Some(w) = &mut st.warp {
                w.mode = m.clone();
            }
            Act::Run(Task::perform(
                async move {
                    crate::services::vpn::warp_mode(m).await?;
                    crate::services::vpn::warp().await
                },
                Message::WarpInfo,
            ))
        }
        Message::Tailscale2(args) => {
            st.ts_error = None;
            Act::Run(Task::perform(
                crate::services::vpn::tailscale(args),
                Message::TailscaleDone,
            ))
        }
        Message::TailscaleDone(r) => {
            st.ts_error = r.err();
            Act::None
        }
        Message::Ping(ip) => {
            st.pings.insert(ip.clone(), "…".into());
            Act::Run(Task::perform(
                async move {
                    let r = crate::services::vpn::tailscale_ping(ip.clone()).await;
                    (ip, r)
                },
                |(ip, r)| Message::Pinged(ip, r),
            ))
        }
        Message::Pinged(ip, r) => {
            st.pings.insert(ip, r.unwrap_or_else(|| "no reply".into()));
            Act::None
        }
        Message::Login => {
            st.ts_error = None;
            Act::Run(Task::perform(
                crate::services::vpn::tailscale_login(),
                Message::TailscaleDone,
            ))
        }
        Message::CopyIp(ip) => {
            Act::Run(Task::future(crate::panels::clipboard::copy_text_logged(ip)).discard())
        }
        Message::Wifi(on) => change(Change::Wifi(on)),
        Message::Airplane => change(Change::Airplane),
        Message::Bluetooth(on) => change(Change::Bluetooth(on)),
        Message::Dnd => change(Change::Dnd),
        Message::DndFor(minutes) => {
            st.to(DeskPage::Main);
            change(Change::DndFor(minutes))
        }
        Message::NightLight => change(Change::NightLight),
        Message::Caffeine => change(Change::Caffeine),
        Message::CaffeineFor(minutes) => {
            st.to(DeskPage::Main);
            change(Change::CaffeineFor(minutes))
        }
        Message::GameMode => change(Change::GameMode),
        // The page follows what WARP or Tailscale says while it shows (`vpn::warp_live`,
        // `vpn::tailnet`): nothing to wait for here.
        Message::Warp(on) => {
            st.warp = None;
            change(Change::Warp(on))
        }
        Message::Tailscale(on) => {
            st.tailnet = None;
            st.ts_unread = None;
            change(Change::Tailscale(on))
        }
        Message::SinkVolume(v) => change(Change::SinkVolume(v)),
        Message::SinkMute => change(Change::SinkMute),
        Message::SourceVolume(v) => change(Change::SourceVolume(v)),
        Message::SourceMute => change(Change::SourceMute),
        Message::Brightness(v) => change(Change::Brightness(v)),
        Message::DdcBrightness(v) => change(Change::DdcBrightness(v)),
        Message::Dim(v) => change(Change::Dim(v)),
        Message::Join(n) => {
            if n.active {
                return Act::None;
            }
            if let Some(c) = Change::join(&n) {
                return change(c);
            }
            // A new secured network: its password first (typed here). Pressed again while it
            // is typed, what was typed stays.
            if st.password.as_ref().is_none_or(|p| p.0 != n.ssid) {
                st.password = Some((n.ssid, n.ap, String::new()));
            }
            Act::None
        }
        Message::Password(p) => {
            if let Some(pw) = &mut st.password {
                pw.2 = p;
            }
            Act::None
        }
        // Enter on an empty field does nothing (it closed the field).
        Message::SubmitPassword => match st.password.take() {
            Some((ssid, ap, pw)) if !pw.is_empty() => change(Change::Join(
                ssid.clone(),
                network::Command::ConnectNew {
                    ssid,
                    ap,
                    password: Some(pw),
                },
            )),
            kept => {
                st.password = kept;
                Act::None
            }
        },
        Message::NetworkInfo(ssid) => {
            st.network = Some(ssid);
            st.forget_net = false;
            st.password = None;
            st.to(DeskPage::Network);
            closed(st);
            Act::None
        }
        Message::Share => {
            st.share_error = None;
            let Some(path) = cx
                .net
                .details
                .as_ref()
                .map(|d| d.connection.clone())
                .filter(|p| !p.is_empty())
            else {
                return Act::None;
            };
            Act::Run(Task::perform(network::share_code(path), Message::Shared))
        }
        // Shown only if its network's page is still the one open (polkit may have asked).
        Message::Shared(r) => {
            if st.page() != DeskPage::Network {
                return Act::None;
            }
            match r {
                Ok((ssid, code)) if st.network.as_deref() == Some(ssid.as_str()) => {
                    st.share = wifi::code_picture(&code, cx.scheme).map(|p| (ssid, p));
                    if st.share.is_some() {
                        st.to(DeskPage::ShareNetwork);
                    }
                }
                Ok(_) => {}
                Err(e) => st.share_error = Some(e),
            }
            Act::None
        }
        Message::ForgetNetwork => {
            if !st.forget_net {
                st.forget_net = true;
                return Act::None;
            }
            st.forget_net = false;
            match st.network.take() {
                Some(ssid) => {
                    st.to(DeskPage::Wifi);
                    change(Change::ForgetNetwork(ssid))
                }
                None => Act::None,
            }
        }
        Message::AutoJoin(on) => match st.network.clone() {
            Some(ssid) => change(Change::AutoJoin(ssid, on)),
            None => Act::None,
        },
        Message::HiddenName(t) => {
            st.hidden.0 = t;
            Act::None
        }
        Message::HiddenPassword(t) => {
            st.hidden.1 = t;
            Act::None
        }
        // Joined from its page, which stays until it is (`lists_changed`): the list never
        // shows a hidden network, so its "Connecting…" and its failure showed nowhere. Without
        // a name nothing is taken (the password typed was lost).
        Message::JoinHidden => {
            let (ssid, pw) = st.hidden.clone();
            let ssid = ssid.trim().to_string();
            if ssid.is_empty() {
                return Act::None;
            }
            st.joining_hidden = true;
            change(Change::Join(
                ssid.clone(),
                network::Command::ConnectHidden {
                    ssid,
                    password: (!pw.is_empty()).then_some(pw),
                },
            ))
        }
        Message::Disconnect => change(Change::Disconnect),
        Message::Device(path, connected) => change(Change::Device {
            path,
            connect: !connected,
        }),
        Message::Pair(path) => change(Change::Pair(path)),
        // Asked first in its menu (`column::press_of`).
        Message::Forget(path) => change(Change::ForgetDevice(path)),
        Message::Source(name) => change(Change::Source(name)),
        Message::AppVolume(ids, v) => change(Change::AppVolume(ids, v)),
        Message::AppMute(ids) => change(Change::AppMute(ids)),
        Message::AppPick(key) => {
            st.sound_open = key;
            Act::None
        }
        Message::AppTo(ids, sink) => {
            st.sound_open = None;
            change(Change::AppTo(ids, sink))
        }
        Message::RecTo(ids, source) => {
            st.sound_open = None;
            change(Change::RecTo(ids, source))
        }
        Message::RecVolume(ids, v) => change(Change::RecVolume(ids, v)),
        Message::RecMute(ids) => change(Change::RecMute(ids)),
        Message::Balance(b) => change(Change::Balance(b)),
        Message::CardMode(card, profile) => change(Change::CardMode(card, profile)),
        Message::Sink(name) => change(Change::Sink(name)),
        Message::Port(p) => change(Change::Port(p)),
        // The gear opens Settings, or brings it forward: a toggle closed it when it was the
        // window in front (a click on a panel leaves the keyboard, and so the front window,
        // with the app), so pressing the gear made Settings vanish.
        Message::Open(c) => Act::Do(c),
        Message::Tell(kind, how) => change(Change::Settings(vec![crate::config::Edit::new(
            &["agents"],
            kind,
            toml_edit::value(how.word()),
        )])),
        Message::AgentsConnected(on) => {
            st.agents_connected = Some(on);
            Act::None
        }
        // The same row's again closes it.
        Message::Menu(m) => {
            let again = m.is_some() && st.menu() == m.as_deref();
            st.set_menu(m.filter(|_| !again));
            Act::None
        }
        Message::Ask(a) => {
            match a {
                Some(k) => st.asked.ask(k),
                None => st.asked.clear(),
            }
            Act::None
        }
        Message::Lock => Act::Close.and(super::power::run(super::power::Action::Lock)),
    }
}

pub fn wifi_icon(n: &network::State) -> Icon {
    match n.link {
        network::Link::Wired => Icon::Cable,
        network::Link::Wifi => strength_icon(n.strength),
        network::Link::None if !n.wifi_enabled => Icon::WifiOff,
        network::Link::None => Icon::WifiZero,
    }
}

/// The signal as bars: what the radio actually hears, not a generic wave.
pub fn strength_icon(s: u8) -> Icon {
    match s {
        0..=15 => Icon::WifiZero,
        16..=35 => Icon::Wifi1,
        36..=55 => Icon::Wifi2,
        56..=75 => Icon::Wifi3,
        _ => Icon::Wifi,
    }
}

/// The speaker showing the volume, whatever the output (the AirPods have their own circle,
/// so headphones are not drawn again here).
pub fn level_icon(d: Option<&audio::Device>) -> Icon {
    match d {
        None => Icon::VolumeX,
        Some(d) if d.muted || d.volume <= 0.001 => Icon::VolumeX,
        Some(d) if d.volume < 0.34 => Icon::Volume,
        Some(d) if d.volume < 0.67 => Icon::Volume1,
        Some(_) => Icon::Volume2,
    }
}

/// The battery as it is: Material's horizontal battery filled to its charge, the bolt while
/// charging, the alert when critical by UPower (`modules::battery::critical`, the one rule).
pub fn battery_icon(p: &power::State) -> Icon {
    if (p.charging || p.held) && p.percent < 99.5 {
        return Icon::BatteryFrameBolt;
    }
    if crate::modules::battery::critical(p) {
        return Icon::BatteryFrameAlert;
    }
    match p.percent {
        x if x < 22.0 => Icon::BatteryFrame1,
        x if x < 36.0 => Icon::BatteryFrame2,
        x if x < 50.0 => Icon::BatteryFrame3,
        x if x < 64.0 => Icon::BatteryFrame4,
        x if x < 78.0 => Icon::BatteryFrame5,
        x if x < 92.0 => Icon::BatteryFrame6,
        _ => Icon::BatteryFrameFull,
    }
}

/// A power mode's glyph, the one for every place that shows it (the Desk's Power page, the
/// bar's battery menu, Command): Performance was a rocket, a bolt and a gauge in three places
/// (CONSISTENCY-2026-12-16 A4).
pub fn profile_icon(p: power::Profile) -> Icon {
    match p {
        power::Profile::PowerSaver => Icon::Leaf,
        power::Profile::Balanced => Icon::Gauge,
        power::Profile::Performance => Icon::Rocket,
    }
}

/// A clock's glyph, the one for every place that shows it (the island, Desk › Now, Command,
/// the cards when one rings): a focus session was a leaf in some (Power saver's glyph too) and
/// a dot in others, and the island drew the timer and a focus session as the same bare ring
/// (CONSISTENCY-2026-12-16 A3).
pub fn clock_icon(w: crate::clocks::Which) -> Icon {
    use crate::clocks::Which;
    match w {
        Which::Timer => Icon::Hourglass,
        Which::Stopwatch => Icon::Timer,
        Which::Alarm => Icon::Alarm,
        Which::Focus => Icon::CircleDot,
    }
}

/// A Desk message as its views send it (the surfaces' message).
pub fn wrap(m: Message) -> crate::panels::Message {
    crate::panels::Message::Desk(m)
}

#[cfg(test)]
mod mode_tests {
    #[test]
    fn modes_name_their_codec() {
        assert_eq!(
            super::mode_name("High Fidelity Playback (A2DP Sink, codec AAC)"),
            "High quality · AAC"
        );
        assert_eq!(
            super::mode_name("Headset Head Unit (HSP/HFP, codec LC3-24kHz)"),
            "Calls · LC3"
        );
        assert_eq!(
            super::mode_name("High Fidelity Playback (A2DP Sink)"),
            "High quality"
        );
    }
}

/// Keeps `order` (a list's rows as shown, by key) for the ones still there and adds new ones
/// at the end, in the service's order: a list that is open never moves a row under the pointer.
pub fn keep_order<'a>(order: &mut Vec<String>, now: impl Iterator<Item = &'a str> + Clone) {
    order.retain(|k| now.clone().any(|n| n == k));
    for n in now {
        if !order.iter().any(|k| k == n) {
            order.push(n.to_string());
        }
    }
}

/// `items` in `order`'s order (ones not in it last, as they came).
pub fn in_order<'a, T>(items: &'a [T], order: &[String], key: impl Fn(&T) -> &str) -> Vec<&'a T> {
    let mut v: Vec<&T> = items.iter().collect();
    v.sort_by_key(|i| order.iter().position(|k| k == key(i)).unwrap_or(usize::MAX));
    v
}

/// What the Desk shows: the shell's context (`cx`) and the rest it reads, read-only (built by
/// the shell, `panels::cx::desk`). Its views see nothing else of the shell.
#[derive(Clone, Copy)]
pub struct Model<'a> {
    pub cx: Cx<'a>,
    /// The Desk's own state.
    pub desk: &'a State,
    /// The Notifications page's filter and open cards.
    pub notes: &'a crate::panels::notifications::State,
    /// The players' panel state (which player is shown).
    pub player: &'a crate::panels::media::State,
    /// The calendar page's month.
    pub calendar: &'a column::today::Month,
    pub now: chrono::DateTime<chrono::Local>,
    /// The timer, stopwatch, alarms and focus session.
    pub clocks: &'a crate::clocks::Clocks,
    /// The window the last jump left, while it is there (`App::way_back`).
    pub way_back: Option<&'a crate::services::hyprland::Window>,
    /// The notifications the last dismissal took away (its Restore).
    pub dismissal: Option<&'a [crate::services::notifications::Notification]>,
    /// The coding agents' sessions' details (their limits).
    pub agent_details: &'a std::collections::HashMap<
        crate::services::agents::SessionId,
        crate::services::agents::Detail,
    >,
    /// The repositories' checks.
    pub ci: &'a crate::services::ci::Snapshot,
}

/// The Desk on kestrel's own core: its column, or the page open in its place, the Desk's width
/// and its content's height (its sheet, corners and material are `shell::hang`'s).
pub fn core_view(model: &Model<'_>) -> crate::ui::core::View {
    let cx = &model.cx;
    let room = column::room(cx);
    let body = match drawn(model) {
        DeskPage::Main => column::column(model, room),
        p => page(model, room, p),
    };
    use crate::ui::Kit;
    kestrel_ui::col()
        .wide(crate::theme::Width::Panel)
        .child(body)
}

/// What the Desk draws for its page: the column (`Page::Main`), or that page. A page with
/// little of its own opens as the column (`column::bare`). The view and `shows_clocks` both read
/// it, so what ticks is what is drawn.
fn drawn(model: &Model<'_>) -> DeskPage {
    match model.desk.page() {
        p if p == DeskPage::Main || column::bare(model, p) => DeskPage::Main,
        p => p,
    }
}

/// Whether the Desk, open, shows the running clocks' rows now: what it draws holds them (the
/// column's Now and the Now page draw `column::sections::clocks`). The shell's per-second tick
/// runs while any shown surface shows a running clock (`app::listen`).
pub fn shows_clocks(model: &Model<'_>) -> bool {
    matches!(drawn(model), DeskPage::Main | DeskPage::Now)
}

/// A page's content: its name, what stands beside its name, what it holds. Every page of the
/// Desk is here, one match (the column's own pages and the tiles' pages were two dispatchers
/// with two signatures in two folders: STRUCTURE-AUDIT 2026-12-17 A2). None: nothing to show
/// (a network's QR code before it is made).
type Content = (String, Option<crate::ui::core::View>, crate::ui::core::View);

fn content(model: &Model<'_>, p: DeskPage) -> Option<Content> {
    let (st, cx) = (model.desk, &model.cx);
    Some(match p {
        // The column is drawn whole by `column::column`.
        DeskPage::Main => return None,
        DeskPage::Wifi => wifi::wifi_page(st, cx),
        DeskPage::Network => wifi::network_page(st, cx),
        DeskPage::OtherNetwork => wifi::hidden_page(st, cx),
        DeskPage::ShareNetwork => return wifi::share_page(st, cx),
        DeskPage::Bluetooth => bt_page::bt_page(st, cx),
        DeskPage::AirPods => column::pods::page(cx),
        DeskPage::Sound => sound::sound_page(st, cx),
        DeskPage::EasyEffects => sound::effects_page(st, cx),
        DeskPage::NightLight => night::night_page(st, cx),
        DeskPage::DoNotDisturb => quiet::quiet_page(cx),
        DeskPage::Caffeine => quiet::awake_page(st, cx),
        DeskPage::Battery => power_page::power_page(cx),
        DeskPage::Warp => vpn::warp_page(st, cx),
        DeskPage::Tailscale => vpn::tailscale_page(st, cx),
        DeskPage::Privacy => column::privacy::page(cx),
        DeskPage::Notifications => column::notes::page(model),
        DeskPage::Now => column::now::page(model),
        DeskPage::Calendar => column::today::calendar_page(model),
        DeskPage::Weather => column::today::weather_page(model),
        DeskPage::Agents => column::agents::page(model),
        DeskPage::System => system::system_page(st, cx),
    })
}

/// Page `p` in the Desk's place, `room` tall at most (taller pages scroll; None: their own
/// height, as the screen pictures draw them), in the Desk's one page frame (its head, its arrow
/// one page back: `column::framed`).
fn page(model: &Model<'_>, room: Option<f32>, p: DeskPage) -> crate::ui::core::View {
    let (name, aside, body) =
        content(model, p).unwrap_or_else(|| (String::new(), None, ui::stack(ui::Space::None)));
    column::framed(
        model.cx.scheme,
        room,
        &name,
        aside,
        body.key(format!("page-{p:?}")),
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn one_row_per_app_keeping_it_awake_named_by_its_file() {
        use crate::services::hyprland::Window;
        let held = vec![
            (
                "/opt/zzviewer/zzviewer".to_string(),
                "Video Wake Lock".to_string(),
            ),
            ("zzcall".to_string(), String::new()),
        ];
        let windows = vec![
            Window {
                class: "zzviewer".into(),
                fullscreen: 2,
                inhibiting_idle: true,
                ..Default::default()
            },
            Window {
                class: "zzother".into(),
                ..Default::default()
            },
        ];
        let rows = super::holders_from(held, &windows);
        let got: Vec<(&str, &str)> = rows
            .iter()
            .map(|h| (h.name.as_str(), h.why.as_str()))
            .collect();
        // The app's path is its file's name; its window's reason joins the same row; a window
        // not inhibiting is not listed.
        assert_eq!(
            got,
            [("Zzviewer", "Video Wake Lock, Full screen"), ("Zzcall", "")]
        );
    }

    #[test]
    fn a_network_a_scan_misses_keeps_its_row() {
        use crate::services::network::{Network, State as Net};
        let net = |names: &[&str]| Net {
            networks: names
                .iter()
                .map(|n| Network {
                    ssid: (*n).to_string(),
                    ..Network::default()
                })
                .collect(),
            ..Net::default()
        };
        let bt = crate::services::bluetooth::State::default();
        let mut st = super::State::default();
        st.seed(super::DeskPage::Wifi);
        st.lists_changed(&net(&["home", "cafe", "phone"]), &bt);
        // The next scan misses "cafe" and finds "office": nothing moves, "office" joins last.
        st.lists_changed(&net(&["home", "phone", "office"]), &bt);
        let rows: Vec<&str> = super::in_order(&st.wifi_seen, &st.wifi_order, |w| &w.ssid)
            .iter()
            .map(|w| w.ssid.as_str())
            .collect();
        assert_eq!(rows, ["home", "cafe", "phone", "office"]);
    }

    /// Disconnecting the AirPods: the service lists connected devices first, so they sorted
    /// below the other pair; the open page keeps both rows where they were.
    #[test]
    fn a_disconnected_device_keeps_its_row() {
        use crate::services::bluetooth::{Device, State as Bt};
        let bt = |first: (&str, bool), second: (&str, bool)| Bt {
            devices: [first, second]
                .into_iter()
                .map(|(path, connected)| Device {
                    path: path.into(),
                    connected,
                    ..Device::default()
                })
                .collect(),
            ..Bt::default()
        };
        let net = crate::services::network::State::default();
        let mut st = super::State::default();
        st.lists_changed(&net, &bt(("mine", true), ("other", false)));
        // Disconnected: the service now lists "other" first.
        st.lists_changed(&net, &bt(("other", false), ("mine", false)));
        let now = bt(("other", false), ("mine", false));
        let rows: Vec<&str> = super::in_order(&now.devices, &st.device_order, |d| &d.path)
            .iter()
            .map(|d| d.path.as_str())
            .collect();
        assert_eq!(rows, ["mine", "other"]);
    }

    use super::short_names;

    #[test]
    fn strips_the_shared_controller_name() {
        let n = short_names(
            [
                "Alder Lake PCH-P High Definition Audio Controller Speaker",
                "Alder Lake PCH-P High Definition Audio Controller HDMI / DisplayPort 1 Output",
                "AirPods",
            ]
            .into_iter(),
        );
        assert_eq!(n, vec!["Speaker", "HDMI / DisplayPort 1 Output", "AirPods"]);
    }
}
