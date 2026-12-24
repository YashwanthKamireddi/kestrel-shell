//! Windows, on the sheet hung from the bar (`shell::hang`), in the kit's spacing (DESIGN-SYSTEM
//! §2, §13): one surface, one model, one look (docs/research/SWITCHER-2026-12-15.md §4).
//!
//! Every window on every workspace (the scratchpad's are not) in the order it was last used
//! (Hyprland's focus history), each a card (Windows 11's Alt+Tab, AltTab's, niri's recent
//! windows; the user's pick of three, 2026-12-24): its app's icon and its title and, when it is on
//! another workspace, that workspace's number, over its whole live picture; every picture one
//! height from one rule (`row_fit`), each as wide as its window's shape, the cards in rows shared
//! out evenly and centred. The list is taken when it
//! opens and never reorders while it is read. Opening waits for the windows' pictures (about a
//! frame), so it shows whole on its first frame and nothing changes in front of you after it
//! shows.
//!
//! Two ways in, one surface:
//! - **Held** (`kestrel switch`, Alt+Tab): it starts on the window used before this one (GNOME's
//!   initial selection), Tab steps on, Shift+Tab back, letting go of Alt goes there (the release
//!   reaches kestrel from Hyprland's release bind: `switch done`). Let go within `HOLD` (a quick
//!   Alt+Tab) and it goes there with nothing drawn, as GNOME, KDE and AltTab hold their pop-ups
//!   back so a quick switch never flashes one.
//! - **The overview** (`kestrel toggle overview`, Super+Tab): open until Enter, a click or Esc,
//!   it shows the workspaces as they are: each one a small copy of the screen, its windows
//!   where they stand (floating over tiled), in one row (the bar's group of workspaces and every
//!   other one with windows), the one you are on numbered on the accent as the bar numbers it,
//!   the window the keys are on ringed and named under the row (end-4's overview, GNOME's and
//!   Mission Control's: a workspace is a screen). The user's call 2026-12-18: "it should show how it is,
//!   the workspace, not separate apps"; on 12-15 it had become the switcher's cards, sticky.
//!
//! The keys: the arrows move in the grid, Home and End to the first and last, Tab and Shift+Tab
//! step, Enter or a click goes, Alt+1…9 (or 1…9 with nothing typed) goes to the Nth card,
//! Shift+← and Shift+→ move the window chosen to the workspace before or after its own (it keeps
//! its card, its number changes), Ctrl+D asks to close it, Ctrl+K, the Menu key or a right click
//! opens its menu (`window_menu`, in the action menu Command uses, `command::act_row`, with the user's
//! own shortcut beside each; Close and Force quit ask first), letters typed find the windows
//! whose app or title has them (the others are left out; Backspace takes one back), Esc backs
//! out of the menu, then the letters, then closes. The mark is the keyboard's alone, so a
//! pointer resting where it opens never steals it (LESSONS: a row under a still pointer).
#![deny(clippy::disallowed_methods)]

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use super::PanelKind;
use super::cx::Cx;
use super::window_menu::{Do, Places};
use crate::api::WindowSwitch;
use crate::services::previews::{Frame, Job, Target};
use crate::services::{apps, hyprland};
use crate::theme::{Height, Ink, Role, Scheme, Space, Surface, Width, tok};
use crate::ui::control::Kind;
use crate::ui::core::{View, kind, rgba, send};
use crate::ui::{self, Icon, Kit, Picture, Shape};
use kestrel_runtime::Task;
use kestrel_scene::tiny_skia::Pixmap;
use kestrel_ui::el;

/// The column it stands in: the Desk's (a sheet, regular rows), so the cards' words start where
/// the Desk's do.
const COLUMN: ui::Column = ui::Column::DESK;
/// The room round a card's picture and line inside the card.
const CARD_IN: Space = Space::Tight;
/// Between two switcher cards, across and down: items of one group.
const CARD_GAP: Space = Space::Related;
/// A switcher card's line over its picture: its app's icon and its title (and the workspace
/// when it is another).
const LINE: Height = Height::Small;
/// A switcher card's picture height (an overview tile's too) at its largest and its smallest,
/// as a share of the screen's: a sixth, down to a twelfth when many windows must fit at once.
const LARGEST: f32 = 1.0 / 6.0;
const SMALLEST: f32 = 1.0 / 12.0;
/// The width offered before its own is known (`width`).
pub const WIDTH: f32 = tok::PANEL_XL;
/// The screen it is sized for before it first opens: the user's screens' (1920 × 1080 at scale 1,
/// DESIGN-SYSTEM §0.1). Each opening reads its own (`Room::on`).
const FIRST_SCREEN: (f32, f32) = (1920.0, 1080.0);

/// How long Alt+Tab must be held before the switcher shows: let go sooner and it switches
/// with nothing drawn. AltTab's default (`windowDisplayDelay` 100), between KDE's 90 ms
/// (`DelayTime`) and GNOME's 150 ms (`POPUP_DELAY_TIMEOUT`); the pictures are in well before.
const HOLD: std::time::Duration = std::time::Duration::from_millis(100);
/// The longest an opening waits for the compositor's pictures before it shows what it has.
const WAIT: std::time::Duration = std::time::Duration::from_millis(90);

/// A card's corners: a row's on the sheet's inset, concentric with the sheet.
fn card_radius() -> f32 {
    Shape::On(Surface::Sheet).radius()
}

/// A window's picture's corners: concentric with its card, `CARD_IN` inside it.
fn picture_radius() -> f32 {
    (card_radius() - CARD_IN.px()).max(0.0)
}

/// Where the cards' boxes start from the sheet's sides and its top: a picture and the line's
/// words then start at the column's edge.
fn margin() -> f32 {
    COLUMN.edge() - CARD_IN.px()
}

/// The room inside the column round the cards: from the sheet's inset to their boxes.
fn inner() -> f32 {
    margin() - COLUMN.side()
}

/// Where it may stand on the screen it opens on, and that screen's shape: what its cards are
/// sized from (`fit`). Read as it opens (`prepare`, `switch`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Room {
    /// The screen's size: every card's picture box has its shape.
    screen: (f32, f32),
    /// The widest and the tallest a hung sheet may be there.
    wide: f32,
    tall: f32,
}

impl Default for Room {
    fn default() -> Room {
        Room {
            screen: FIRST_SCREEN,
            wide: FIRST_SCREEN.0,
            tall: FIRST_SCREEN.1 - tok::BAR,
        }
    }
}

impl Room {
    /// The room on a screen `screen` big, with the bar floating or not and the frame in effect
    /// (`App::frame`): where a hung sheet may stand (`shell::hang::breadth`, `shell::hang::room`).
    pub fn on(floating: bool, frame: crate::config::Frame, screen: kestrel_runtime::Size) -> Room {
        Room {
            screen: (screen.width.max(1.0), screen.height.max(1.0)),
            wide: crate::shell::hang::breadth(floating, frame, screen.width),
            tall: crate::shell::hang::room(floating, frame, screen.height),
        }
    }
}

#[derive(Default)]
pub struct State {
    /// The windows (addresses), most recently used first, as they were when it opened: a list
    /// being read never reorders.
    recent: Vec<String>,
    /// Held from Alt+Tab: letting go of Alt goes to the selection. Off when it opens sticky
    /// (Super+Tab) and once a window's menu opens (it then stays until Enter or Esc, as Windows'
    /// sticky Ctrl+Alt+Tab does).
    held: bool,
    /// Where it opens: what its cards are sized from.
    room: Room,
    /// Address of the selected window.
    selected: Option<String>,
    /// Its back stack: the windows, the letters typed over them (a find), a window's menu over
    /// that. Esc pops it (`back`).
    nav: crate::ui::nav::Stack<Route>,
    /// Waiting to open (until its pictures are in, and when held until `HOLD`).
    pending: Option<Pending>,
    token: u64,
    /// Live pictures of the windows, by address, one per size drawn, kept between opens so it
    /// shows them at once; refreshed on each open, off the UI thread.
    previews: HashMap<String, Vec<Ready>>,
    /// Live pictures in GPU memory instead, by address (`previews::Frame::gpu`): the window
    /// copied by the compositor, drawn scaled to every size by the renderer. Only while open:
    /// two full-size buffers a window (`closed`); the small pictures above stay for the next
    /// opening.
    gpu: HashMap<String, Arc<kestrel_scene::LiveFrame>>,
    /// Opened as the overview (Super+Tab): the workspaces as they are, the bar's group of this
    /// many (`[bar] workspaces`) and every other with windows; None for the switcher (Alt+Tab).
    spaces: Option<u32>,
    /// An empty workspace the keys are on in the overview (no window there to choose).
    space: Option<i32>,
    /// Windows whose picture a round asked for and did not get: these show their app's icon
    /// until a picture comes. A window not asked yet shows its quiet box, so no icon shows
    /// for a moment before its picture (B17).
    missed: HashSet<String>,
    /// Each window's app icon (by class, then the size's bits), prepared with the windows,
    /// off the UI thread (`icon_jobs`).
    icons: HashMap<String, HashMap<u32, Option<Picture>>>,
    /// The user's Hyprland binds (`keymap`), read at each opening: each menu row's real shortcut.
    binds: Arc<Vec<crate::keymap::Bind>>,
    /// Windows the focus left, pictured once it rests (`refresh_left`), and that rest's number.
    left: Vec<String>,
    rest: u64,
}

/// An opening on its way: its number, screen and place, and what it still waits for.
struct Pending {
    token: u64,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
    /// The pictures are in (or `WAIT` passed).
    pictures: bool,
    /// The key has been held long enough (always so when sticky).
    due: bool,
}

/// A level of the switcher: its windows; the letters typed, finding the windows whose app or
/// title has them; a window's menu.
#[derive(Clone, Debug, Default, PartialEq)]
enum Route {
    #[default]
    Windows,
    Find(String),
    Menu(Menu),
}

impl State {
    /// The letters typed (none: every window).
    fn query(&self) -> &str {
        self.nav
            .iter()
            .find_map(|r| match r {
                Route::Find(q) => Some(q.as_str()),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The window menu shown.
    fn menu(&self) -> Option<&Menu> {
        match self.nav.top() {
            Route::Menu(m) => Some(m),
            _ => None,
        }
    }

    fn menu_mut(&mut self) -> Option<&mut Menu> {
        match self.nav.top_mut() {
            Route::Menu(m) => Some(m),
            _ => None,
        }
    }

    /// A window's menu shown, in place of any shown (None: put away).
    fn set_menu(&mut self, m: Option<Menu>) {
        self.nav.remove(|r| matches!(r, Route::Menu(_)));
        if let Some(m) = m {
            self.nav.go(Route::Menu(m));
        }
    }

    /// The keys or the pointer on the menu's row `i`.
    fn menu_select(&mut self, i: usize) {
        if let Some(m) = self.menu_mut() {
            m.select(i);
        }
    }

    /// The letters typed changed by `edit`: a find begun with the first, gone with the last.
    fn find_edit(&mut self, edit: impl FnOnce(&mut String)) {
        if !matches!(self.nav.top(), Route::Find(_)) {
            self.nav.go(Route::Find(String::new()));
        }
        if let Route::Find(q) = self.nav.top_mut() {
            edit(q);
            if q.is_empty() {
                self.nav.pop();
            }
        }
    }
}

/// A window's menu: the window (by address), the row the keys are on, and an action asked
/// once ("Force quit Firefox?"), cleared when the row changes or the menu goes.
#[derive(Clone, Debug, PartialEq)]
struct Menu {
    address: String,
    selected: usize,
    armed: Option<Do>,
}

impl Menu {
    /// The keys or the pointer on row `i`: an action asked on another row is no longer asked.
    fn select(&mut self, i: usize) {
        if i != self.selected {
            self.armed = None;
        }
        self.selected = i;
    }
}

/// App icons prepared off the UI thread: the class, the size's bits, the picture; and why
/// they could not be prepared (each then without a picture, said once on the island).
#[derive(Clone, Debug, Default)]
pub struct Icons {
    pub made: Vec<(String, u32, Option<Picture>)>,
    pub why: Option<String>,
}

/// A window's picture, rounded at one size.
struct Ready {
    size: (u32, u32),
    picture: Arc<Pixmap>,
}

#[derive(Clone, Debug)]
pub enum Message {
    /// Go to a window, closing the panel.
    Focus(String),
    /// The overview: go to a workspace, closing the panel.
    Go(i32),
    /// A window's menu (Ctrl+K, the Menu key or a right click on it).
    Menu(String),
    /// The pointer came onto a row of the menu.
    MenuHover(usize),
    /// A row of the menu pressed.
    MenuDo(usize),
    /// New pictures of windows that changed, from the live stream while open.
    Live(Vec<Frame>),
    /// A round taken in the background: the windows it asked for and the pictures it got.
    Taken(Vec<String>, Vec<Frame>),
    /// The pictures taken before opening, with the windows asked for, and the icons: kept,
    /// then it opens (once due).
    Fresh(u64, Vec<String>, Vec<Frame>, Icons),
    /// The switcher's key has been held for `HOLD`: it shows (once its pictures are in).
    Due(u64),
    /// Icons of windows, prepared while it was closed or showed them.
    Icons(Icons),
    /// The user's binds, read at the opening.
    Binds(Arc<Vec<crate::keymap::Bind>>),
    /// The focus has rested since that change (`refresh_left`).
    Rested(u64),
}

type Act = super::action::Action<Message>;

/// One of its messages, as the shell carries it.
fn msg(m: Message) -> crate::panels::Message {
    super::Message::Overview(m)
}

/// Shown (`Action::Open` came through): no menu; the window its keys chose stays chosen.
pub fn open(st: &mut State) -> Act {
    st.set_menu(None);
    // Sizes change without an event (resizing): read them fresh.
    Act::ReadHyprland
}

/// `kestrel toggle overview` (Super+Tab) on a screen with `room`: it opens sticky (until Enter,
/// a click or Esc) on the window used before this one; with no windows too, its faint glyph
/// saying so.
pub fn prepare(
    st: &mut State,
    hypr: &hyprland::State,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
    room: Room,
    workspaces: u32,
) -> Act {
    st.room = room;
    st.spaces = Some(workspaces.max(1));
    start(st, hypr, output, at, true, false)
}

/// `kestrel switch next|previous|done`. `shown`: the panel is open now; `room`: the room on
/// the screen it opens on.
pub fn switch(
    st: &mut State,
    hypr: &hyprland::State,
    shown: bool,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
    room: Room,
    step: WindowSwitch,
) -> Act {
    match step {
        WindowSwitch::Done => {
            if !st.held {
                return Act::None;
            }
            st.held = false;
            if shown {
                return update_submit(st, hypr);
            }
            // Let go before it showed (a quick Alt+Tab): straight there, nothing drawn.
            if st.pending.take().is_some() {
                st.token += 1;
                if let Some(a) = chosen(st, hypr) {
                    return Act::Dispatch(crate::services::compositor::Action::FocusWindow(a));
                }
            }
            Act::None
        }
        WindowSwitch::Next | WindowSwitch::Previous => {
            let forward = step == WindowSwitch::Next;
            // Open (held or sticky), or held and on its way: one further.
            if shown || (st.held && st.pending.is_some()) {
                step_by(st, hypr, forward);
                return Act::None;
            }
            st.room = room;
            st.spaces = None;
            start(st, hypr, output, at, forward, true)
        }
    }
}

/// It starts: the windows by when they were used, the mark on the one before this (or,
/// backwards, the one used longest ago), as GNOME's `_initialSelection` does; `held` from
/// Alt+Tab (with no windows it does nothing), else sticky.
fn start(
    st: &mut State,
    hypr: &hyprland::State,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
    forward: bool,
    held: bool,
) -> Act {
    st.recent = recent(hypr);
    let n = st.recent.len();
    if n == 0 && held {
        return Act::None;
    }
    st.held = held;
    st.space = None;
    st.selected = (n > 0).then(|| {
        let first = usize::from(st.recent[0] == hypr.window_address && n > 1);
        st.recent[if forward { first } else { n - 1 }].clone()
    });
    // The overview starts where you are: the window you are in, else the workspace.
    if st.spaces.is_some() {
        st.selected = focused_here(hypr);
        if st.selected.is_none() {
            st.space = here(hypr);
        }
    }
    begin(st, hypr, output, at, !held)
}

/// Every window on a workspace (the scratchpad's are not), most recently used first.
fn recent(hypr: &hyprland::State) -> Vec<String> {
    by_use(hypr)
        .into_iter()
        .map(|w| w.address.clone())
        .collect()
}

/// `recent`'s windows.
fn by_use(hypr: &hyprland::State) -> Vec<&hyprland::Window> {
    let mut v: Vec<&hyprland::Window> = hypr.windows.iter().filter(|w| w.workspace > 0).collect();
    // kestrel's dwell-counted order first (`App::note_focus`), then Hyprland's own focus order
    // for windows it hasn't counted yet.
    let rank = |w: &hyprland::Window| {
        hypr.recent
            .iter()
            .position(|a| *a == w.address)
            .unwrap_or(usize::MAX)
    };
    v.sort_by_key(|w| (rank(w), w.focus));
    v
}

/// An opening: its pictures (only what is not kept already: the window you are in, which
/// changed while you used it, and any never pictured; the others were taken as you left them,
/// `refresh_left`, and one kept at another size shows scaled until the live pictures' first
/// round, a frame or two after it opens, brings its own: waiting for every re-tiled window's
/// copy held a first opening to 63 ms, rig 2026-12-15), its icons and the user's binds; held, it also
/// waits `HOLD` (`due`: it need not). It opens with nothing typed.
fn begin(
    st: &mut State,
    hypr: &hyprland::State,
    output: kestrel_runtime::OutputId,
    at: kestrel_runtime::Rectangle,
    due: bool,
) -> Act {
    st.nav = crate::ui::nav::Stack::default();
    let focused = hypr.window_address.as_str();
    let jobs: Vec<Job> = jobs(targets(st, hypr))
        .into_iter()
        .filter(|j| j.address == focused || !st.previews.contains_key(&j.address))
        .collect();
    let asked: Vec<String> = jobs.iter().map(|j| j.address.clone()).collect();
    st.token += 1;
    let token = st.token;
    st.pending = Some(Pending {
        token,
        output,
        at,
        pictures: false,
        due,
    });
    // Opening pictures what it needs; the windows left before wait for no rest (and the live
    // pictures follow every window while it is open).
    st.left.clear();
    st.rest += 1;
    let icons = prepare_icons(icon_jobs(st, hypr));
    let binds = Task::perform(
        super::blocking("Reading the key bindings", crate::keymap::read),
        |r| match r.and_then(|r| r) {
            Ok(b) => Message::Binds(Arc::new(b)),
            // A config that can't be read shows no shortcuts (said in the journal).
            Err(why) => {
                log::warn!("overview: no shortcuts shown: {why}");
                Message::Binds(Arc::new(Vec::new()))
            }
        },
    );
    let mut tasks = vec![
        Task::perform(
            async move { futures::join!(crate::services::previews::snapshot(jobs, WAIT), icons) },
            move |(frames, icons)| Message::Fresh(token, asked.clone(), frames, icons),
        ),
        binds,
    ];
    if !due {
        // The timer made when the task first runs (on the runtime), not here: `sleep` needs a
        // runtime the moment it is made.
        tasks.push(Task::perform(
            async move { tokio::time::sleep(HOLD).await },
            move |()| Message::Due(token),
        ));
    }
    Act::Run(Task::batch(tasks))
}

/// The opening shows once its pictures are in and, when held, the key was held long
/// enough.
fn ready(st: &mut State) -> Act {
    match &st.pending {
        Some(p) if p.pictures && p.due => {
            let Some(p) = st.pending.take() else {
                return Act::None;
            };
            Act::Open {
                kind: PanelKind::Overview,
                output: p.output,
                at: p.at,
            }
        }
        _ => Act::None,
    }
}

/// How long the focus must rest before the windows it left are pictured (`refresh_left`).
const FOCUS_REST: std::time::Duration = std::time::Duration::from_secs(1);

/// The window just left (`address`: focus moved to another): its pictures taken in the
/// background, so the switcher opens with it current (Windows keeps its task view's
/// thumbnails the same way, from the window as it was left). Taken once the focus has
/// rested (`FOCUS_REST`), every window left meanwhile in one picture round: each focus change
/// took a full-size copy of the window (a GPU-to-CPU copy in the compositor) and woke the
/// screen sharing detector, so cycling through windows took one per window passed.
pub fn refresh_left(st: &mut State, address: &str) -> Act {
    if !st.left.iter().any(|a| a == address) {
        st.left.push(address.to_string());
    }
    st.rest += 1;
    let rest = st.rest;
    Act::Run(Task::perform(tokio::time::sleep(FOCUS_REST), move |()| {
        Message::Rested(rest)
    }))
}

/// A picture round taken in the background (250 ms for the compositor to answer): what it
/// asked for travels with what it got, so a window it could not picture is known (`missed`).
fn take(jobs: Vec<Job>) -> Task<Message> {
    let asked: Vec<String> = jobs.iter().map(|j| j.address.clone()).collect();
    Task::perform(
        crate::services::previews::snapshot(jobs, std::time::Duration::from_millis(250)),
        move |frames| Message::Taken(asked.clone(), frames),
    )
}

/// The focus rested (`refresh_left`): the windows left since are pictured at both sizes (one
/// copy each), unless it moved again (a later rest does it) or a panel opened (it takes its
/// own).
fn rested(st: &mut State, hypr: &hyprland::State, rest: u64) -> Act {
    if rest != st.rest {
        return Act::None;
    }
    let left = std::mem::take(&mut st.left);
    let jobs: Vec<Job> = jobs(all_targets(st, hypr))
        .into_iter()
        .filter(|j| left.contains(&j.address))
        .collect();
    if jobs.is_empty() {
        return Act::None;
    }
    Act::Run(take(jobs))
}

/// Pictures for windows that have none at a size drawn yet (a window opened, was resized or
/// moved to another workspace), taken in the background, and the icons it draws.
pub fn refresh_missing(st: &State, hypr: &hyprland::State) -> Act {
    let jobs: Vec<Job> = jobs(all_targets(st, hypr))
        .into_iter()
        .filter(|j| j.targets.iter().any(|t| !has(st, &j.address, t)))
        .collect();
    let icons = icon_jobs(st, hypr);
    let mut tasks = Vec::new();
    if !jobs.is_empty() {
        tasks.push(take(jobs));
    }
    if !icons.is_empty() {
        tasks.push(Task::perform(prepare_icons(icons), Message::Icons));
    }
    if tasks.is_empty() {
        return Act::None;
    }
    Act::Run(Task::batch(tasks))
}

/// Windows opened or closed (each Hyprland state that changes the list): a chosen window that
/// closed hands the mark to the card that took its place, the next in the order (else the one
/// before), as GNOME's switcher does (switcherPopup.js `_itemRemovedHandler`); the overview's
/// goes back to where you are. A menu of a window gone goes with it. Before, the mark went
/// from every card and the next Tab started again from the first.
pub fn windows_changed(st: &mut State, hypr: &hyprland::State) {
    let alive = |a: &str| hypr.windows.iter().any(|w| w.address == a);
    st.nav
        .remove(|r| matches!(r, Route::Menu(m) if !alive(&m.address)));
    let Some(gone) = st.selected.clone().filter(|a| !alive(a)) else {
        return;
    };
    if st.spaces.is_some() {
        st.selected = focused_here(hypr);
        st.space = st.selected.is_none().then(|| here(hypr)).flatten();
        return;
    }
    let query = st.query().to_string();
    let found = |a: &String| {
        hypr.windows
            .iter()
            .find(|w| w.address == *a)
            .is_some_and(|w| query.is_empty() || shows(w, &query))
    };
    let next = st.recent.iter().position(|a| *a == gone).and_then(|i| {
        st.recent[i + 1..]
            .iter()
            .find(|a| found(a))
            .or_else(|| st.recent[..i].iter().rev().find(|a| found(a)))
    });
    st.selected = next.cloned();
}

/// A picture's size as the compositor's copy is scaled to: whole pixels.
fn target((bw, bh): (f32, f32)) -> Target {
    Target {
        width: (bw as u32).max(1),
        height: (bh as u32).max(1),
        radius: picture_radius().round() as u32,
    }
}

/// Whether window `address` has a picture at `t`'s size.
fn has(st: &State, address: &str, t: &Target) -> bool {
    st.previews
        .get(address)
        .is_some_and(|v| v.iter().any(|r| r.size == (t.width, t.height)))
}

/// Window `address`'s picture at `size`, else at another size (scaled until one at this size
/// arrives).
fn picture<'a>(st: &'a State, address: &str, size: (u32, u32)) -> Option<&'a Ready> {
    let v = st.previews.get(address)?;
    v.iter().find(|r| r.size == size).or_else(|| v.first())
}

/// Every window it shows (found or not: what typing leaves out keeps its picture) and the size
/// its picture is drawn at: the whole window in its card's box.
fn pictured<'a>(st: &State, hypr: &'a hyprland::State) -> Vec<(&'a hyprland::Window, (f32, f32))> {
    if st.spaces.is_some() {
        let g = space_grid(st.room, spaces_of(st, hypr).len());
        return in_spaces(st, hypr)
            .into_iter()
            .map(|w| (w, mini(w, g, st.room.screen).2))
            .collect();
    }
    switch_layout(st.room, &switch_list(st, hypr), "")
        .spots
        .into_iter()
        .map(|p| (p.w, p.size))
        .collect()
}

/// Every picture it draws, by window.
fn targets(st: &State, hypr: &hyprland::State) -> Vec<(String, Target)> {
    pictured(st, hypr)
        .into_iter()
        .map(|(w, size)| (w.address.clone(), target(size)))
        .collect()
}

/// Every picture it would draw now (what the background rounds keep fresh): every window's, as
/// it would show them if it started now.
fn all_targets(st: &State, hypr: &hyprland::State) -> Vec<(String, Target)> {
    let mut v: Vec<(String, Target)> = switch_layout(st.room, &by_use(hypr), "")
        .spots
        .into_iter()
        .map(|p| (p.w.address.clone(), target(p.size)))
        .collect();
    // And as the overview draws them, so both open with current pictures (one copy serves
    // every size).
    if st.spaces.is_some() {
        let sg = space_grid(st.room, spaces_of(st, hypr).len());
        v.extend(
            in_spaces(st, hypr)
                .into_iter()
                .map(|w| (w.address.clone(), target(mini(w, sg, st.room.screen).2))),
        );
    }
    v
}

/// Pictures by window: one job per window, every size it is wanted at (one copy serves all).
fn jobs(targets: Vec<(String, Target)>) -> Vec<Job> {
    let mut out: Vec<Job> = Vec::new();
    for (address, t) in targets {
        match out.iter_mut().find(|j| j.address == address) {
            Some(j) if !j.targets.contains(&t) => j.targets.push(t),
            Some(_) => {}
            None => out.push(Job {
                address,
                targets: vec![t],
            }),
        }
    }
    out
}

/// The windows to keep live while the panel is open, each at the size it is drawn.
pub fn live_jobs(st: &State, hypr: &hyprland::State) -> Vec<Job> {
    jobs(targets(st, hypr))
}

/// The size a window's app icon is drawn at on a picture box of `bw` × `bh` without a picture:
/// the app's own icon scaled to the box.
fn icon_px(bw: f32, bh: f32) -> f32 {
    (bw.min(bh) * 0.4).clamp(Role::Caption.icon(), Role::TitleL.icon())
}

/// The app icons it draws and are not prepared: each window's beside its title (its card's
/// line), and, for a window without a picture, at its picture's size (once each).
fn icon_jobs(st: &State, hypr: &hyprland::State) -> Vec<(String, f32)> {
    let mut want: Vec<(&str, f32)> = Vec::new();
    for (w, (bw, bh)) in pictured(st, hypr) {
        want.push((&w.class, Role::Body.icon()));
        if st.spaces.is_some() {
            want.push((&w.class, SPACE_ICON));
        }
        if !st.previews.contains_key(&w.address) {
            want.push((&w.class, icon_px(bw, bh)));
        }
    }
    let mut out: Vec<(String, f32)> = Vec::new();
    for (class, px) in want {
        let ready = st
            .icons
            .get(class)
            .is_some_and(|m| m.contains_key(&px.to_bits()));
        if !ready && !out.iter().any(|(c, p)| c == class && *p == px) {
            out.push((class.to_string(), px));
        }
    }
    out
}

/// `jobs`' icons looked up and decoded on a blocking thread (the whole of it: a task runs on
/// the UI thread until it first waits).
async fn prepare_icons(jobs: Vec<(String, f32)>) -> Icons {
    if jobs.is_empty() {
        return Icons::default();
    }
    // A panic in it is said on the island (`update`) and in the journal (`panels::blocking`);
    // its cards show the kit's no-icon glyph, kept as tried so it is not said again at each
    // refresh.
    let keys: Vec<(String, u32)> = jobs
        .iter()
        .map(|(c, px)| (c.clone(), px.to_bits()))
        .collect();
    match super::blocking("Preparing the windows' icons", move || {
        jobs.into_iter()
            .map(|(class, px)| {
                let pic = crate::ui::core::app_icon_picture(&class, px);
                (class, px.to_bits(), pic)
            })
            .collect()
    })
    .await
    {
        Ok(made) => Icons { made, why: None },
        Err(why) => Icons {
            made: keys.into_iter().map(|(c, px)| (c, px, None)).collect(),
            why: Some(why),
        },
    }
}

/// An icon prepared for `class` at `px` (never looked up while drawing).
fn icon_of(st: &State, class: &str, px: f32) -> Option<Picture> {
    st.icons
        .get(class)
        .and_then(|m| m.get(&px.to_bits()))
        .cloned()
        .flatten()
}

/// Whether window `w`'s app or title has `q` in it, whatever the case (type to find).
fn shows(w: &hyprland::Window, q: &str) -> bool {
    ui::find_folded(&w.title, q, 0).is_some()
        || ui::find_folded(&apps::name_for_class(&w.class), q, 0).is_some()
}

// --- The overview's tiles: one rule for every tile -----------------------------------------

/// The overview's tiles' measures: a picture box in the screen's shape, how many tiles stand
/// across, and the sheet's width; the switcher keeps its picture height in `ph`.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Grid {
    pw: f32,
    ph: f32,
    across: usize,
    width: f32,
}

impl Grid {
    /// A card: its picture box and its room round it.
    fn card_w(self) -> f32 {
        self.pw + 2.0 * CARD_IN.px()
    }

    /// A card: its room, its picture box, the room under it, its line, its room.
    fn card_h(self) -> f32 {
        self.ph + 3.0 * CARD_IN.px() + LINE.px()
    }

    /// The height of `n` cards' rows.
    fn block_h(self, n: usize) -> f32 {
        let rows = n.div_ceil(self.across.max(1)) as f32;
        (rows * self.card_h() + (rows - 1.0) * CARD_GAP.px()).max(0.0)
    }

    /// The `i`th card's box from the first's: along its row, rows under one another.
    fn at(self, i: usize) -> (f32, f32) {
        let across = self.across.max(1);
        (
            (i % across) as f32 * (self.card_w() + CARD_GAP.px()),
            (i / across) as f32 * (self.card_h() + CARD_GAP.px()),
        )
    }
}

/// One rule for every card (DESIGN-SYSTEM §14, sizes from content and room, never picked): the
/// largest picture box in the screen's shape, from a sixth of the screen down in 4 px steps to
/// a twelfth, at which `most` cards fit the room: as many across as the width allows, their
/// rows under one another (`height`, the sheet's height with those cards). Below a twelfth
/// it stays a twelfth.
fn fit(room: Room, most: usize, height: impl Fn(Grid) -> f32) -> Grid {
    let (sw, sh) = room.screen;
    let step = Space::Tight.px();
    let low = ((sh * SMALLEST / step).floor() * step).max(step);
    let mut ph = ((sh * LARGEST / step).floor() * step).max(low);
    loop {
        let g = grid(room, sw / sh, ph, most);
        if ph <= low || (g.width <= room.wide && height(g) <= room.tall) {
            return g;
        }
        ph -= step;
    }
}

/// The grid with picture boxes `ph` tall in the shape `aspect`: `most` cards in as few rows as
/// the room's width holds, shared out evenly (six where five fit stand three and three, not
/// five and one), the sheet as wide as they are, never narrower than a panel.
fn grid(room: Room, aspect: f32, ph: f32, most: usize) -> Grid {
    let pw = (ph * aspect).round();
    let gap = CARD_GAP.px();
    let card_w = pw + 2.0 * CARD_IN.px();
    let fits = ((room.wide - 2.0 * margin() + gap) / (card_w + gap)).floor();
    let most = most.max(1);
    let across = most.div_ceil(most.div_ceil(fits.max(1.0) as usize));
    let n = across as f32;
    let width = (2.0 * margin() + n * card_w + (n - 1.0) * gap).max(Width::Panel.px());
    Grid {
        pw,
        ph,
        across,
        width,
    }
}

/// The height of what shows when no window is found (`nothing`).
fn nothing_h() -> f32 {
    2.0 * Space::Section.px() + Role::TitleL.icon()
}

// --- Where everything stands ---------------------------------------------------------------

/// A window where it stands in the panel: its card's top-left corner and size, and its
/// picture's size. In the overview the card is the window itself, scaled.
struct Spot<'a> {
    w: &'a hyprland::Window,
    x: f32,
    y: f32,
    card: (f32, f32),
    /// Its picture's size: the whole window, in its own shape (the overview's: scaled).
    size: (f32, f32),
}

/// What it shows and where: every window found in the keys' order, the sheet's width and
/// height.
struct Layout<'a> {
    /// The overview's tiles; the switcher's picture height (`ph`).
    grid: Grid,
    spots: Vec<Spot<'a>>,
    /// The overview's workspaces: each one's number and its tile's top-left corner (none in
    /// the switcher).
    tiles: Vec<(i32, f32, f32)>,
    /// Where the switcher's cards start, under the letters typed.
    top: f32,
    width: f32,
    height: f32,
}

fn layout<'a>(st: &State, hypr: &'a hyprland::State) -> Layout<'a> {
    if st.spaces.is_some() {
        return spaces_layout(st, hypr);
    }
    switch_layout(st.room, &switch_list(st, hypr), st.query())
}

// --- The switcher: a row of windows, each in its own shape ---------------------------------

/// The narrowest picture box of a switcher card, as a share of its height: a portrait window's
/// (3:4), so every card holds its title.
const NARROWEST: f32 = 3.0 / 4.0;
/// A window's shape, width over height (1 when not known).
fn aspect(w: &hyprland::Window) -> f32 {
    let finite = |v: f32| if v.is_finite() && v > 0.0 { v } else { 1.0 };
    finite(w.w) / finite(w.h)
}

/// The room the letters typed take over the cards, when there are some.
fn query_h(query: bool) -> f32 {
    if query {
        Height::Row.px() + tok::HAIR
    } else {
        0.0
    }
}

/// The widest the cards' block may be in `room`.
fn avail(room: Room) -> f32 {
    room.wide - 2.0 * margin()
}

/// Items `widths` wide in rows at most `most` wide, `CARD_GAP` apart, as many in a row as
/// fit (Windows' Alt+Tab fills its rows so): each row's items, by index.
fn pack(widths: &[f32], most: f32) -> Vec<Vec<usize>> {
    let gap = CARD_GAP.px();
    let mut rows: Vec<Vec<usize>> = Vec::new();
    let mut used = 0.0;
    for (i, w) in widths.iter().enumerate() {
        match rows.last_mut() {
            Some(r) if used + gap + w <= most => {
                r.push(i);
                used += gap + w;
            }
            _ => {
                rows.push(vec![i]);
                used = *w;
            }
        }
    }
    rows
}

/// `pack`'s rows shared out evenly: as many rows as `most` needs, each as near the same width
/// as whole items let them (the grid's rule, `grid`: six where five fit stand three and three;
/// filled greedily, thirteen cards stood seven, five and one). Each row takes items while its
/// width stays nearer to an even share of what is left than it would with the next; the
/// greedy rows stand when that does not fit.
fn balanced(widths: &[f32], most: f32) -> Vec<Vec<usize>> {
    let rows = pack(widths, most);
    let n = rows.len();
    if n <= 1 {
        return rows;
    }
    let gap = CARD_GAP.px();
    let mut out: Vec<Vec<usize>> = Vec::with_capacity(n);
    let mut i = 0;
    for r in 0..n {
        let rest: f32 = widths[i..].iter().map(|w| w + gap).sum();
        let share = rest / (n - r) as f32;
        let mut row = Vec::new();
        let mut used = 0.0;
        while i < widths.len() {
            let w = widths[i] + gap;
            let last = r + 1 == n;
            if !row.is_empty() && (used + w - gap > most || (!last && used + w / 2.0 > share)) {
                break;
            }
            row.push(i);
            used += w;
            i += 1;
        }
        out.push(row);
    }
    let fits = out
        .iter()
        .all(|r| !r.is_empty() && row_width(widths, r) <= most);
    if i == widths.len() && fits { out } else { rows }
}

/// A row's width: its items and the gaps between them.
fn row_width(widths: &[f32], row: &[usize]) -> f32 {
    row.iter().map(|i| widths[*i]).sum::<f32>() + row.len().saturating_sub(1) as f32 * CARD_GAP.px()
}

/// The switcher's cards for `all` (in the keys' order) in `room`: the windows with the
/// letters typed placed (`query`), sized from them all, so typing never resizes a card.
fn switch_layout<'a>(room: Room, all: &[&'a hyprland::Window], query: &str) -> Layout<'a> {
    let found: Vec<&hyprland::Window> = all
        .iter()
        .copied()
        .filter(|w| query.is_empty() || shows(w, query))
        .collect();
    let typed = !query.is_empty();
    row_layout(room, all, &found, typed)
}

/// A switcher card's picture box for window `w` at height `h`: its own shape, from a portrait
/// window's (`NARROWEST`) to the screen's (`widest`).
fn row_box(w: &hyprland::Window, h: f32, widest: f32) -> f32 {
    (h * aspect(w).clamp(NARROWEST, widest)).round()
}

/// A row card's height at picture height `h`: its line, its picture, its room.
fn row_card_h(h: f32) -> f32 {
    h + 3.0 * CARD_IN.px() + LINE.px()
}

/// The switcher's picture height: the largest from a sixth of the screen down in 4 px steps
/// to a twelfth (`fit`'s rule) at which every window's card fits the room.
fn row_fit(room: Room, all: &[&hyprland::Window]) -> f32 {
    let (sw, sh) = room.screen;
    let widest = sw / sh;
    let step = Space::Tight.px();
    let low = ((sh * SMALLEST / step).floor() * step).max(step);
    let mut h = ((sh * LARGEST / step).floor() * step).max(low);
    loop {
        let widths: Vec<f32> = all
            .iter()
            .map(|w| row_box(w, h, widest) + 2.0 * CARD_IN.px())
            .collect();
        let rows = pack(&widths, avail(room)).len().max(1) as f32;
        let block = rows * row_card_h(h) + (rows - 1.0) * CARD_GAP.px();
        let tall = COLUMN.side() + query_h(true) + 2.0 * inner() + block + COLUMN.side();
        if h <= low || tall <= room.tall {
            return h;
        }
        h -= step;
    }
}

/// The switcher's cards: every picture `row_fit` tall and its window's shape wide, its line over it,
/// the cards in as few rows as the room holds, shared out evenly (`balanced`), each centred; the sheet as wide as the
/// widest row of every window (typing narrows the rows, never the sheet).
fn row_layout<'a>(
    room: Room,
    all: &[&'a hyprland::Window],
    found: &[&'a hyprland::Window],
    query: bool,
) -> Layout<'a> {
    let h = row_fit(room, all);
    let widest = room.screen.0 / room.screen.1;
    let card = |w: &hyprland::Window| row_box(w, h, widest) + 2.0 * CARD_IN.px();
    let all_w: Vec<f32> = all.iter().map(|w| card(w)).collect();
    let inner_w = balanced(&all_w, avail(room))
        .iter()
        .map(|r| row_width(&all_w, r))
        .fold(0.0, f32::max);
    let width = (2.0 * margin() + inner_w).max(Width::Panel.px());
    let widths: Vec<f32> = found.iter().map(|w| card(w)).collect();
    let rows = balanced(&widths, avail(room));
    let top = COLUMN.side() + query_h(query) + inner();
    let card_h = row_card_h(h);
    let mut spots = Vec::with_capacity(found.len());
    for (r, row) in rows.iter().enumerate() {
        let mut x = ((width - row_width(&widths, row)) / 2.0).round();
        let y = top + r as f32 * (card_h + CARD_GAP.px());
        for &i in row {
            let w = found[i];
            let bw = widths[i] - 2.0 * CARD_IN.px();
            let k = (bw / aspect(w)).min(h);
            let size = (
                (k * aspect(w)).floor().clamp(1.0, bw),
                k.floor().clamp(1.0, h),
            );
            spots.push(Spot {
                w,
                x,
                y,
                card: (widths[i], card_h),
                size,
            });
            x += widths[i] + CARD_GAP.px();
        }
    }
    let n = rows.len() as f32;
    let height = if found.is_empty() {
        COLUMN.side() + query_h(query) + nothing_h() + COLUMN.side()
    } else {
        top + n * card_h + (n - 1.0) * CARD_GAP.px() + inner() + COLUMN.side()
    };
    Layout {
        grid: Grid {
            pw: h * widest,
            ph: h,
            across: rows.first().map_or(1, Vec::len),
            width,
        },
        spots,
        tiles: Vec::new(),
        top,
        width,
        height,
    }
}

// --- The overview: the workspaces as they are ---------------------------------------------

/// The workspace you are on (the focused screen's).
fn here(hypr: &hyprland::State) -> Option<i32> {
    hypr.active_on(&hypr.focused_monitor)
}

/// The window you are in, when it is on the workspace you are on.
fn focused_here(hypr: &hyprland::State) -> Option<String> {
    let at = here(hypr)?;
    hypr.windows
        .iter()
        .find(|w| w.address == hypr.window_address && w.workspace == at)
        .map(|w| w.address.clone())
}

/// The workspaces the overview shows, by number: the bar's group holding the one you are on
/// (`shell::bar::group`: empty ones too, to go to) and every other one with windows.
fn spaces_of(st: &State, hypr: &hyprland::State) -> Vec<i32> {
    let n = st.spaces.unwrap_or(1);
    let (first, count) = crate::shell::bar::group(here(hypr).unwrap_or(1), n);
    let mut v: Vec<i32> = (first..first + count as i32).collect();
    for w in &hypr.windows {
        if w.workspace > 0 && !v.contains(&w.workspace) {
            v.push(w.workspace);
        }
    }
    v.sort_unstable();
    v
}

/// The windows on the workspaces it shows (the scratchpad's are not), each workspace's tiled
/// ones first and its floating ones over them (as they stand), then by place. A workspace with
/// a fullscreen or maximized window shows that window alone, as its screen does (Hyprland
/// draws it over the others and hides them): drawn by place, the windows under it were drawn
/// over it, and the keys could land on one out of sight.
fn in_spaces<'a>(st: &State, hypr: &'a hyprland::State) -> Vec<&'a hyprland::Window> {
    let ids = spaces_of(st, hypr);
    let covered = |w: &hyprland::Window| {
        w.fullscreen == 0
            && !w.pinned
            && hypr
                .windows
                .iter()
                .any(|f| f.workspace == w.workspace && f.fullscreen > 0)
    };
    let mut v: Vec<&hyprland::Window> = hypr
        .windows
        .iter()
        .filter(|w| ids.contains(&w.workspace) && !covered(w))
        .collect();
    v.sort_by(|a, b| {
        let tile = |w: &hyprland::Window| ids.iter().position(|i| *i == w.workspace);
        (tile(a), a.floating, a.y as i32, a.x as i32).cmp(&(
            tile(b),
            b.floating,
            b.y as i32,
            b.x as i32,
        ))
    });
    v
}

/// The app icon drawn over each window in the overview.
const SPACE_ICON: f32 = Height::Control.px();

/// The overview's `n` tiles in the column: the tiles' top, and the whole height (the line
/// naming the window chosen under them).
fn spaces_stack(n: usize, g: Grid) -> (f32, f32) {
    let side = COLUMN.side();
    let top = side + inner();
    (
        top,
        top + g.block_h(n.max(1)) + inner() + Height::Row.px() + side,
    )
}

/// The overview's grid for `n` workspaces: each tile's picture box is the screen, scaled (the
/// switcher's rule, `fit`: as large as fits, a sixth of the screen at most).
fn space_grid(room: Room, n: usize) -> Grid {
    fit(room, n, |g| spaces_stack(n, g).1)
}

/// Window `w` in its tile's screen box: its place from the box's corner, and its size, scaled
/// as the screen is (`screen`), kept inside the box, whole pixels.
fn mini(w: &hyprland::Window, g: Grid, screen: (f32, f32)) -> (f32, f32, (f32, f32)) {
    let k = g.pw / screen.0.max(1.0);
    let finite = |v: f32| if v.is_finite() { v } else { 0.0 };
    let x = (finite(w.x) * k).round().clamp(0.0, g.pw - 1.0);
    let y = (finite(w.y) * k).round().clamp(0.0, g.ph - 1.0);
    let bw = (finite(w.w) * k).floor().clamp(1.0, g.pw - x);
    let bh = (finite(w.h) * k).floor().clamp(1.0, g.ph - y);
    (x, y, (bw, bh))
}

/// The overview's layout: its tiles in one row (more rows only when the room is too narrow),
/// every window found where it stands in its tile, the keys' order theirs.
fn spaces_layout<'a>(st: &State, hypr: &'a hyprland::State) -> Layout<'a> {
    let ids = spaces_of(st, hypr);
    let g = space_grid(st.room, ids.len());
    let (top, height) = spaces_stack(ids.len(), g);
    let tiles: Vec<(i32, f32, f32)> = ids
        .iter()
        .enumerate()
        .map(|(i, id)| {
            let (x, y) = g.at(i);
            (*id, margin() + x, top + y)
        })
        .collect();
    let query = st.query();
    let spots = in_spaces(st, hypr)
        .into_iter()
        .filter(|w| query.is_empty() || shows(w, query))
        .filter_map(|w| {
            let &(_, tx, ty) = tiles.iter().find(|(id, _, _)| *id == w.workspace)?;
            let (x, y, size) = mini(w, g, st.room.screen);
            Some(Spot {
                w,
                x: tx + CARD_IN.px() + x,
                y: ty + CARD_IN.px() + y,
                card: size,
                size,
            })
        })
        .collect();
    Layout {
        grid: g,
        spots,
        tiles,
        top,
        width: g.width,
        height,
    }
}

/// Goes to workspace `id` once the panel is gone (as a window is gone to: `focus`).
fn go_to(id: i32) -> Act {
    Act::CloseThen(crate::services::compositor::Action::FocusWorkspace(id))
}

/// The arrows in the overview: to the nearest window or empty workspace that way, by their
/// centres (a window's, an empty tile's), across tiles; Home and End to the first and last.
fn move_in_spaces(st: &mut State, hypr: &hyprland::State, k: super::Key) {
    use super::Key;
    let l = spaces_layout(st, hypr);
    let g = l.grid;
    // Every place the keys can be: each window found, each empty workspace.
    let mut places: Vec<(Option<String>, i32, f32, f32)> = l
        .spots
        .iter()
        .map(|p| {
            (
                Some(p.w.address.clone()),
                p.w.workspace,
                p.x + p.size.0 / 2.0,
                p.y + p.size.1 / 2.0,
            )
        })
        .collect();
    for &(id, x, y) in &l.tiles {
        if !hypr.windows.iter().any(|w| w.workspace == id) {
            places.push((
                None,
                id,
                x + CARD_IN.px() + g.pw / 2.0,
                y + CARD_IN.px() + g.ph / 2.0,
            ));
        }
    }
    if places.is_empty() {
        return;
    }
    let cur = places.iter().position(|(a, id, _, _)| match a {
        Some(a) => st.selected.as_deref() == Some(a.as_str()),
        None => st.selected.is_none() && st.space == Some(*id),
    });
    let pick = |st: &mut State, i: usize| {
        let (a, id, _, _) = &places[i];
        st.selected = a.clone();
        st.space = a.is_none().then_some(*id);
    };
    let Some(cur) = cur else {
        pick(st, 0);
        return;
    };
    let (_, _, cx0, cy0) = places[cur];
    let next = match k {
        Key::Home => Some(0),
        Key::End => Some(places.len() - 1),
        Key::Left | Key::Right | Key::Up | Key::Down => {
            let (dx, dy) = match k {
                Key::Left => (-1.0, 0.0),
                Key::Right => (1.0, 0.0),
                Key::Up => (0.0, -1.0),
                _ => (0.0, 1.0),
            };
            // Ahead that way, the nearest; across the way counts double (a step right stays
            // in its row rather than jump to a closer place below).
            places
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != cur)
                .filter_map(|(i, (_, _, x, y))| {
                    let (ex, ey) = (x - cx0, y - cy0);
                    let ahead = ex * dx + ey * dy;
                    (ahead > 0.5).then(|| {
                        let across = (ex * dy).abs() + (ey * dx).abs();
                        (i, ahead + 2.0 * across)
                    })
                })
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .map(|(i, _)| i)
        }
        _ => None,
    };
    if let Some(i) = next {
        pick(st, i);
    }
}

/// The switcher's windows, in the order it started with (any closed since left out).
fn switch_list<'a>(st: &State, hypr: &'a hyprland::State) -> Vec<&'a hyprland::Window> {
    st.recent
        .iter()
        .filter_map(|a| hypr.windows.iter().find(|w| w.address == *a))
        .collect()
}

/// Every window the keys can go to, in their order (by use): only those with the letters typed.
fn order<'a>(st: &State, hypr: &'a hyprland::State) -> Vec<&'a hyprland::Window> {
    layout(st, hypr).spots.into_iter().map(|p| p.w).collect()
}

/// The window you were in.
fn focused(hypr: &hyprland::State) -> Option<String> {
    hypr.windows
        .iter()
        .min_by_key(|w| w.focus)
        .map(|w| w.address.clone())
}

/// The window the keys chose, if it is still there.
fn chosen(st: &State, hypr: &hyprland::State) -> Option<String> {
    st.selected
        .clone()
        .filter(|a| hypr.windows.iter().any(|w| w.address == *a))
}

/// The keys (or the pointer) on window `a`: no workspace is chosen then.
fn choose(st: &mut State, a: Option<String>) {
    if a.is_some() {
        st.space = None;
    }
    st.selected = a;
}

/// Type to find (WORLD-UX §1 #4): the letters typed find the windows whose app or title has
/// them, the keys on the first of those; a number 1…9 with nothing typed goes to that card
/// (Alt+N without Alt). A window's menu keeps its own keys.
pub fn find(st: &mut State, typed: &str, hypr: &hyprland::State) -> Act {
    if st.menu().is_some() {
        return Act::None;
    }
    if st.query().is_empty()
        && let Some(n) = typed
            .chars()
            .next()
            .and_then(|c| c.to_digit(10))
            .filter(|n| *n > 0)
    {
        return nth(st, hypr, n as usize - 1);
    }
    st.find_edit(|q| q.push_str(typed));
    narrowed(st, hypr);
    Act::None
}

/// The letters typed changed: the keys go to the first window found.
fn narrowed(st: &mut State, hypr: &hyprland::State) {
    let first = order(st, hypr).first().map(|w| w.address.clone());
    choose(st, first);
}

/// One step through its windows (Tab or Shift+Tab, Alt+Tab while it shows).
fn step_by(st: &mut State, hypr: &hyprland::State, forward: bool) {
    let list = order(st, hypr);
    let n = list.len();
    if n == 0 {
        return;
    }
    let cur = st
        .selected
        .clone()
        .or_else(|| focused(hypr))
        .and_then(|a| list.iter().position(|w| w.address == a));
    let next = match cur {
        Some(i) if forward => (i + 1) % n,
        Some(i) => (i + n - 1) % n,
        None if forward => 0,
        None => n - 1,
    };
    let a = Some(list[next].address.clone());
    choose(st, a);
}

/// Goes to a window once the panel is gone: focused while it still held the keyboard,
/// Hyprland gave the focus back to the old window as its layer closed (the switcher's lesson).
fn focus(address: &str) -> Act {
    Act::CloseThen(crate::services::compositor::Action::FocusWindow(
        String::from(address),
    ))
}

/// Enter, or Alt let go: to the window chosen, else the first found.
fn update_submit(st: &mut State, hypr: &hyprland::State) -> Act {
    st.held = false;
    if st.spaces.is_some()
        && st.selected.is_none()
        && let Some(id) = st.space
    {
        return go_to(id);
    }
    let list = order(st, hypr);
    let target = chosen(st, hypr)
        .filter(|a| list.iter().any(|w| w.address == *a))
        .or_else(|| list.first().map(|w| w.address.clone()));
    match target {
        Some(a) => focus(&a),
        None => Act::Close,
    }
}

/// New pictures kept (the same pixels again draw nothing again); a window pictured is no
/// longer missed; pictures of windows that have closed, or at a size it no
/// longer draws, go.
fn keep(st: &mut State, hypr: &hyprland::State, frames: Vec<Frame>) {
    for f in frames {
        if let Some(g) = f.gpu {
            st.missed.remove(&f.address);
            st.gpu.insert(f.address, g);
            continue;
        }
        // The same pixels again (the live pictures' first round after the opening's
        // snapshot): nothing changes, so nothing is drawn again (each new picture redrew the
        // whole panel just after it opened).
        let Some(picture) = crate::ui::picture_rgba(f.width, f.height, f.rgba) else {
            continue;
        };
        st.missed.remove(&f.address);
        let size = (f.width, f.height);
        let kept = st.previews.entry(f.address).or_default();
        match kept.iter_mut().find(|r| r.size == size) {
            Some(r) if r.picture.data() == picture.data() => {}
            Some(r) => r.picture = picture,
            None => kept.push(Ready { size, picture }),
        }
    }
    let wanted: HashSet<(String, (u32, u32))> = all_targets(st, hypr)
        .into_iter()
        .map(|(a, t)| (a, (t.width, t.height)))
        .collect();
    st.previews.retain(|a, v| {
        // Only sizes still drawn, once one is in; until then the old ones stay, drawn scaled
        // until one at the new size comes.
        let drawn = |r: &Ready| wanted.contains(&(a.clone(), r.size));
        if v.iter().any(drawn) {
            v.retain(drawn);
        }
        hypr.windows.iter().any(|w| w.address == *a) && !v.is_empty()
    });
    let open: HashSet<&str> = hypr.windows.iter().map(|w| w.address.as_str()).collect();
    st.missed.retain(|a| open.contains(a.as_str()));
    st.gpu.retain(|a, _| open.contains(a.as_str()));
}

/// The overview closed: its pictures in GPU memory go (the renderer lets their textures go
/// with them, and the capture its buffers).
pub fn closed(st: &mut State) {
    st.gpu.clear();
}

pub fn update(st: &mut State, m: Message, cx: &Cx) -> Act {
    let hypr = cx.hypr;
    match m {
        Message::Focus(a) => {
            st.held = false;
            return focus(&a);
        }
        Message::Rested(rest) => return rested(st, hypr, rest),
        Message::Go(id) => {
            st.held = false;
            return go_to(id);
        }
        Message::Menu(a) => {
            // A menu is read and chosen from: the switcher stays when Alt is let go.
            st.held = false;
            choose(st, Some(a.clone()));
            st.set_menu(Some(Menu {
                address: a,
                selected: 0,
                armed: None,
            }));
        }
        Message::MenuHover(i) => st.menu_select(i),
        Message::MenuDo(i) => {
            st.menu_select(i);
            return menu_do(st, hypr);
        }
        Message::Fresh(token, asked, frames, icons) => {
            // The icons' failure, if they failed, is said as it opens.
            let said = update(st, Message::Icons(icons), cx);
            // A window asked for and not pictured shows its app's icon until one comes.
            let got: HashSet<&str> = frames.iter().map(|f| f.address.as_str()).collect();
            let missed: Vec<String> = asked
                .into_iter()
                .filter(|a| !got.contains(a.as_str()) && !st.previews.contains_key(a))
                .collect();
            st.missed.extend(missed);
            keep(st, hypr, frames);
            if let Some(p) = &mut st.pending
                && p.token == token
            {
                p.pictures = true;
                return ready(st).and(said);
            }
            return said;
        }
        Message::Due(token) => {
            if let Some(p) = &mut st.pending
                && p.token == token
            {
                p.due = true;
                return ready(st);
            }
        }
        Message::Live(frames) => keep(st, hypr, frames),
        Message::Taken(asked, frames) => {
            st.missed.extend(asked);
            keep(st, hypr, frames);
        }
        Message::Icons(icons) => {
            for (class, px, pic) in icons.made {
                st.icons.entry(class).or_default().insert(px, pic);
            }
            // Icons of apps no longer open go.
            st.icons
                .retain(|c, _| hypr.windows.iter().any(|w| w.class == *c));
            if let Some(why) = icons.why {
                return Act::Failed("No app icons".into(), why);
            }
        }
        Message::Binds(b) => st.binds = b,
    }
    Act::None
}

/// The panel's width: its cards' (`fit`).
pub fn width(st: &State, hypr: &hyprland::State) -> f32 {
    if st.spaces.is_some() {
        return space_grid(st.room, spaces_of(st, hypr).len()).width;
    }
    switch_layout(st.room, &switch_list(st, hypr), "").width
}

/// The keys: the arrows move in the grid, Home and End to the first and last, Tab and
/// Shift+Tab step, Shift+← and Shift+→ move the window chosen to the workspace before or after
/// its own, Alt+1…9 goes to the Nth window, Enter to the one chosen, Backspace takes back a
/// letter typed (Space types one while letters are typed).
pub fn key(st: &mut State, k: super::Key, cx: &Cx) -> Act {
    use super::Key;
    let hypr = cx.hypr;
    // The menu has the keys while it is shown.
    if let Some(m) = st.menu() {
        let n = menu_list(hypr, &m.address).map_or(0, |(_, l)| l.len());
        let close = menu_list(hypr, &m.address).and_then(|(_, l)| l.get(m.selected).copied())
            == Some(Do::Close);
        let at = m.selected;
        match k {
            Key::Enter | Key::Space => return menu_do(st, hypr),
            // Ctrl+D again on the Close it asked: closed.
            Key::Ctrl('d') if close => return menu_do(st, hypr),
            Key::Actions => st.set_menu(None),
            Key::Down | Key::Tab if n > 0 => st.menu_select((at + 1) % n),
            Key::Up | Key::BackTab if n > 0 => st.menu_select((at + n - 1) % n),
            Key::Home => st.menu_select(0),
            Key::End => st.menu_select(n.saturating_sub(1)),
            _ => {}
        }
        return Act::None;
    }
    match k {
        // A window's menu: the one the keys chose, else the one you were in.
        Key::Actions => {
            let list = order(st, hypr);
            if let Some(a) = chosen(st, hypr)
                .filter(|a| list.iter().any(|w| w.address == *a))
                .or_else(|| focused(hypr).filter(|a| list.iter().any(|w| w.address == *a)))
            {
                return update(st, Message::Menu(a), cx);
            }
            return Act::None;
        }
        // The chosen window's destructive action (DESIGN-v2 §11: Ctrl+D), Close, asked first
        // in its menu, as Windows' Alt+Tab closes with Delete and GNOME's with W.
        Key::Ctrl('d') => {
            let list = order(st, hypr);
            let Some(a) = chosen(st, hypr).filter(|a| list.iter().any(|w| w.address == *a)) else {
                return Act::None;
            };
            let _ = update(st, Message::Menu(a.clone()), cx);
            let at = menu_list(hypr, &a).and_then(|(_, l)| l.iter().position(|d| *d == Do::Close));
            if let Some(i) = at
                && let Some(m) = st.menu_mut()
            {
                m.selected = i;
                m.armed = Some(Do::Close);
            }
            return Act::None;
        }
        Key::Enter => return update_submit(st, hypr),
        Key::Tab => step_by(st, hypr, true),
        Key::BackTab => step_by(st, hypr, false),
        Key::Move(d) => return move_by(st, hypr, d),
        Key::Nth(i) => return nth(st, hypr, i),
        Key::Backspace => {
            if !st.query().is_empty() {
                st.find_edit(|q| {
                    q.pop();
                });
                narrowed(st, hypr);
            }
        }
        Key::Space if !st.query().is_empty() => {
            st.find_edit(|q| q.push(' '));
            narrowed(st, hypr);
        }
        _ => move_in(st, hypr, k),
    }
    Act::None
}

/// Shift+← (`d` -1) or Shift+→ (1): the window chosen to the workspace before or after its own,
/// without following it (`window_menu::Do::MoveTo`): it keeps its card and its place in the
/// list, its number changes. Nothing before the first.
fn move_by(st: &State, hypr: &hyprland::State, d: i32) -> Act {
    let list = order(st, hypr);
    let Some(w) = chosen(st, hypr).and_then(|a| list.into_iter().find(|w| w.address == a)) else {
        return Act::None;
    };
    match w.workspace + d {
        to if to > 0 => Do::MoveTo(to).act(w),
        _ => Act::None,
    }
}

/// Alt+N (or N with nothing typed): the Nth window, gone to at once.
fn nth(st: &mut State, hypr: &hyprland::State, i: usize) -> Act {
    // In the overview, N is workspace N (the bar's numbers).
    if st.spaces.is_some() {
        return go_to(i as i32 + 1);
    }
    match order(st, hypr).get(i) {
        Some(w) => {
            st.held = false;
            focus(&w.address)
        }
        None => Act::None,
    }
}

/// The arrows in the switcher's grid: Left and Right along the keys' order, Up and Down to the
/// nearest card in the row above or below, Home and End to the first and last. With nothing
/// chosen yet, a key chooses the window you are in (else the first).
fn move_in(st: &mut State, hypr: &hyprland::State, k: super::Key) {
    use super::Key;
    if !matches!(
        k,
        Key::Left | Key::Right | Key::Up | Key::Down | Key::Home | Key::End
    ) {
        return;
    }
    if st.spaces.is_some() {
        return move_in_spaces(st, hypr, k);
    }
    let l = layout(st, hypr);
    let spots = &l.spots;
    let n = spots.len();
    if n == 0 {
        return;
    }
    let at = |a: &str| spots.iter().position(|p| p.w.address == a);
    let Some(cur) = chosen(st, hypr).and_then(|a| at(&a)) else {
        let first = focused(hypr).and_then(|a| at(&a)).unwrap_or(0);
        st.selected = Some(spots[first].w.address.clone());
        return;
    };
    let here = &spots[cur];
    let row = |down: bool| {
        let y = if down {
            spots
                .iter()
                .map(|p| p.y)
                .filter(|y| *y > here.y)
                .reduce(f32::min)
        } else {
            spots
                .iter()
                .map(|p| p.y)
                .filter(|y| *y < here.y)
                .reduce(f32::max)
        }?;
        spots
            .iter()
            .enumerate()
            .filter(|(_, p)| p.y == y)
            .min_by(|(_, a), (_, b)| (a.x - here.x).abs().total_cmp(&(b.x - here.x).abs()))
            .map(|(i, _)| i)
    };
    let next = match k {
        Key::Right => (cur + 1) % n,
        Key::Left => (cur + n - 1) % n,
        Key::Down => row(true).unwrap_or(cur),
        Key::Up => row(false).unwrap_or(cur),
        Key::Home => 0,
        _ => n - 1,
    };
    st.selected = Some(spots[next].w.address.clone());
}

// --- Drawing -------------------------------------------------------------------------------

/// The panel: the letters typed when there are some, then the cards (or, with none found, the
/// faint glyph); a window's menu over its card when shown. Its sheet, edge and material are
/// the hung sheet's (`shell::hang::view`).
#[expect(
    clippy::disallowed_methods,
    reason = "the sheet is its cards' (`fit`), grown where the window menu reaches past it"
)]
pub fn core_view(p: &crate::panels::State, cx: &crate::panels::cx::Cx<'_>) -> View {
    let st = &p.overview;
    let s = cx.scheme;
    let l = layout(st, cx.hypr);
    let query = (!st.query().is_empty()).then(|| {
        COLUMN.line(Height::Row).key("query").child(ui::field_box(
            s,
            Icon::Search,
            ui::text(s, st.query().to_string(), Role::Body, Ink::Primary),
        ))
    });
    let cards = if st.spaces.is_some() {
        spaces_view(st, cx, &l)
    } else if l.spots.is_empty() {
        nothing(s, !st.query().is_empty())
    } else {
        switch_view(st, cx, &l)
    };
    let body = COLUMN.of([ui::sections(s, [query, Some(cards)])]);
    let menu = menu_view(st, cx, &l);
    let height = menu.as_ref().map_or(l.height, |(_, (_, y), h)| {
        l.height.max(y + h + COLUMN.side())
    });
    el().size(l.width, height)
        .child(body)
        .children(menu.map(|(v, (x, y), _)| v.layer().at(x, y)))
}

/// No window to show, a plainly empty list: a faint glyph, no words; the search's when nothing
/// has the letters typed, a window's when there are no windows (Super+Tab on an empty desktop).
fn nothing(s: Scheme, query: bool) -> View {
    let glyph = if query { Icon::Search } else { Icon::AppWindow };
    ui::empty(s, glyph).key("nothing")
}

/// The overview: each workspace a tile, its screen's box with its windows where they stand
/// (their pictures; a click goes to one, a right click opens its menu), its number under it on
/// the accent when it is the one you are on (as the bar numbers it); a press on a tile's free
/// part goes to that workspace. The window the keys are on is ringed, an empty workspace they
/// are on is lit; the line under the row names what the keys are on.
#[expect(
    clippy::disallowed_methods,
    reason = "the tiles stand on the grid (`fit`), each window at its scaled place"
)]
fn spaces_view(st: &State, cx: &Cx<'_>, l: &Layout<'_>) -> View {
    let s = cx.scheme;
    let g = l.grid;
    let current = here(cx.hypr);
    let inset = CARD_IN.px();
    let r = picture_radius();
    let tiles = l.tiles.iter().map(|&(id, x, y)| {
        let has = cx.hypr.windows.iter().any(|w| w.workspace == id);
        let on = current == Some(id);
        // The screen's box: the windows over a quiet fill, cut to the box.
        let mut screen = el()
            .key("screen")
            .size(g.pw, g.ph)
            .radius(r)
            .clip()
            .fill(rgba(s.ink.scale_alpha(tok::FILL)))
            .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)));
        for p in l.spots.iter().filter(|p| p.w.workspace == id) {
            let keyed = st.selected.as_deref() == Some(p.w.address.as_str());
            let (bw, bh) = p.size;
            // Its app's icon over its picture, as end-4's overview marks each window: a small
            // picture of a window is told by its app first.
            let px = SPACE_ICON
                .min(bw.min(bh) - 2.0 * Space::Tight.px())
                .max(0.0);
            let icon = (px >= Role::Caption.icon()).then(|| {
                el().layer().center().child(crate::ui::core::app_picture(
                    s,
                    icon_of(st, &p.w.class, SPACE_ICON),
                    px,
                    Icon::AppWindow,
                ))
            });
            // The keys' window: a ring in the ink, clear over any picture (at `RING`'s veil it
            // read as grey over a dark terminal, rig 2026-12-18), a layer over the picture:
            // as the window's own border it lay under its picture, which fills it, and never
            // showed (rig 2026-12-24).
            let ring = keyed.then(|| el().layer().radius(r).border(tok::XXS, rgba(s.ink)));
            let win = el()
                .size(bw, bh)
                .child(window_picture(st, cx, p.w, bw, bh))
                .children(icon)
                .children(ring)
                .layer()
                .at(p.x - x - inset, p.y - y - inset)
                .on_press(send(msg(Message::Focus(p.w.address.clone()))))
                .on_right_press(send(msg(Message::Menu(p.w.address.clone()))));
            screen = screen.child(el().key(p.w.address.clone()).layer().child(win));
        }
        // Its number, as the bar's workspaces item writes it: the one you are on on the accent.
        let number = ui::text(
            s,
            id.to_string(),
            Role::Body,
            if on {
                Ink::OnAccent
            } else if has {
                Ink::Secondary
            } else {
                Ink::Tertiary
            },
        );
        let mut badge = el()
            .size(LINE.px(), LINE.px())
            .center()
            .radius(tok::FULL)
            .child(number);
        if on {
            badge = badge.fill(rgba(s.accent));
        }
        let keyed = st.selected.is_none() && st.space == Some(id);
        let tile = el()
            .key(format!("ws{id}"))
            .size(g.card_w(), g.card_h())
            .shaped(Shape::On(Surface::Sheet))
            .child(screen.layer().at(inset, inset))
            .child(badge.layer().at(inset, 2.0 * inset + g.ph))
            .on_press(send(msg(Message::Go(id))));
        // From the sheet's corner to the column's (the layout's places are the sheet's).
        lit(tile, s, keyed)
            .layer()
            .at(x - COLUMN.side(), y - COLUMN.side())
    });
    // What the keys are on, named: a window's icon and title and its workspace, else the
    // workspace.
    let named = match st
        .selected
        .as_deref()
        .and_then(|a| l.spots.iter().find(|p| p.w.address == a))
    {
        Some(p) => {
            let title = if p.w.title.trim().is_empty() {
                apps::name_for_class(&p.w.class)
            } else {
                p.w.title.clone()
            };
            COLUMN
                .line(Height::Row)
                .child(crate::ui::core::app_picture(
                    s,
                    icon_of(st, &p.w.class, Role::Body.icon()),
                    Role::Body.icon(),
                    Icon::AppWindow,
                ))
                .child(ui::text_cut(s, title, Role::Body, Ink::Primary))
        }
        None => COLUMN.line(Height::Row).children(
            st.space
                .map(|id| ui::text(s, format!("Workspace {id}"), Role::Body, Ink::Secondary)),
        ),
    };
    let row_h = g.block_h(l.tiles.len().max(1));
    el().w_full()
        .h(l.height - COLUMN.side() * 2.0)
        .children(tiles)
        .child(
            named
                .key("named")
                .layer()
                .at(0.0, inner() + row_h + inner()),
        )
}

/// The switcher's cards, in the order of use, each where `row_layout` put it; a click on one
/// goes there.
#[expect(
    clippy::disallowed_methods,
    reason = "the switcher's cards stand where `row_layout` puts them"
)]
fn switch_view(st: &State, cx: &Cx<'_>, l: &Layout<'_>) -> View {
    let current = cx.hypr.active_on(&cx.hypr.focused_monitor);
    // The cards' section, from the sheet's coordinates (`Layout`) to its own.
    let (ox, oy) = (COLUMN.side(), l.top - inner());
    let elsewhere = |w: &hyprland::Window| (current != Some(w.workspace)).then_some(w.workspace);
    let cards = l.spots.iter().map(|p| {
        row_card(st, cx, p, l.grid.ph, elsewhere(p.w))
            .on_press(send(msg(Message::Focus(p.w.address.clone()))))
            .layer()
            .at(p.x - ox, p.y - oy)
    });
    el().w_full()
        .h(l.height - oy - COLUMN.side())
        .children(cards)
}

/// The keyboard's place on a switcher card (DESIGN-SYSTEM §6): the kit's states, and when
/// chosen its fill and edge.
fn lit(card: View, s: Scheme, keyed: bool) -> View {
    let card = kind(card, s, Kind::Ghost);
    if !keyed {
        return card;
    }
    let t = Kind::Ghost.states(s);
    let card = card.fill(rgba(t.key));
    match t.edge {
        Some(edge) => card.border(tok::HAIR, rgba(edge)),
        None => card,
    }
}

/// A window's title, or its app's name when it has none.
fn title_of(w: &hyprland::Window) -> String {
    if w.title.trim().is_empty() {
        apps::name_for_class(&w.class)
    } else {
        w.title.clone()
    }
}

/// A card's line, `wide` across: its app's icon, its title cut between words, and the
/// workspace it is on when that is another (`elsewhere`), in a keycap's square so every title
/// has the same room.
#[expect(
    clippy::disallowed_methods,
    reason = "a card's line is its picture's width (`switch_layout`)"
)]
fn card_line(
    st: &State,
    s: Scheme,
    w: &hyprland::Window,
    wide: f32,
    elsewhere: Option<i32>,
) -> View {
    let px = Role::Body.icon();
    let place = Height::Key.px();
    let gap = Space::Related.px();
    let room = wide - px - gap - elsewhere.map_or(0.0, |_| gap + place);
    ui::row(Space::Related)
        .w(wide)
        .tall(LINE)
        .center_cross()
        .child(crate::ui::core::app_picture(
            s,
            icon_of(st, &w.class, px),
            px,
            Icon::AppWindow,
        ))
        .child(el().grow().child(ui::text(
            s,
            ui::cut_words(&title_of(w), Role::Body, room.max(0.0)),
            Role::Body,
            Ink::Primary,
        )))
        .children(elsewhere.map(|id| {
            el().size(place, place).center().child(ui::figures(
                s,
                &ui::fmt::count(id.max(0) as usize),
                Role::Caption,
                Ink::Secondary,
            ))
        }))
}

/// A switcher card: its line over its picture box (Windows 11's order: the app and its
/// title, then the window), the whole picture centred in the box. A right click opens its
/// menu.
#[expect(
    clippy::disallowed_methods,
    reason = "a card is its window's shape at the row's height (`row_layout`)"
)]
fn row_card(st: &State, cx: &Cx<'_>, p: &Spot<'_>, h: f32, elsewhere: Option<i32>) -> View {
    let s = cx.scheme;
    let inset = CARD_IN.px();
    let (cw, ch) = p.card;
    let bw = cw - 2.0 * inset;
    let (pw, ph) = p.size;
    let keyed = st.selected.as_deref() == Some(p.w.address.as_str());
    let top = 2.0 * inset + LINE.px();
    let card = el()
        .key(p.w.address.clone())
        .size(cw, ch)
        .shaped(Shape::On(Surface::Sheet))
        .child(
            card_line(st, s, p.w, bw, elsewhere)
                .layer()
                .at(inset, inset),
        )
        .child(window_picture(st, cx, p.w, pw, ph).layer().at(
            inset + ((bw - pw) / 2.0).round(),
            top + ((h - ph) / 2.0).round(),
        ))
        .on_right_press(send(msg(Message::Menu(p.w.address.clone()))));
    lit(card, s, keyed)
}

/// A window's picture at `bw` × `bh`: its last picture (at this size, else another scaled until
/// one at this size arrives); without one, its quiet box, with its app's icon when its picture
/// could not be had (`missed`).
#[expect(
    clippy::disallowed_methods,
    reason = "a picture is sized by the window it shows"
)]
fn window_picture(st: &State, cx: &Cx<'_>, w: &hyprland::Window, bw: f32, bh: f32) -> View {
    use crate::ui::core::app_picture;
    let s = cx.scheme;
    let t = target((bw, bh));
    let r = picture_radius();
    // Every window's shape has its hairline (DESIGN-SYSTEM §3.5): a dark terminal's picture on
    // the black sheet otherwise has no edge at all.
    let edge = rgba(s.ink.scale_alpha(tok::OUTLINE));
    // In GPU memory: the window as the compositor last copied it, scaled here by the GPU.
    if let Some(g) = st.gpu.get(&w.address) {
        return el()
            .key("pic")
            .size(bw, bh)
            .radius(r)
            .child(kestrel_ui::frame(g.clone()).size(bw, bh).radius(r))
            .child(el().layer().radius(r).border(tok::HAIR, edge));
    }
    match picture(st, &w.address, (t.width, t.height)) {
        // The edge a layer over the picture (an image draws no border of its own).
        Some(p) => el()
            .key("pic")
            .size(bw, bh)
            .radius(r)
            .child(kestrel_ui::image(p.picture.clone()).size(bw, bh).radius(r))
            .child(el().layer().radius(r).border(tok::HAIR, edge)),
        None => el()
            .key("wait")
            .size(bw, bh)
            .center()
            .radius(r)
            .fill(rgba(s.ink.scale_alpha(tok::FILL)))
            .border(tok::HAIR, edge)
            .children(st.missed.contains(&w.address).then(|| {
                // Prepared with the windows (`icon_jobs`): never read here.
                let px = icon_px(bw, bh);
                app_picture(s, icon_of(st, &w.class, px), px, Icon::AppWindow)
            })),
    }
}

/// The menu shown and the window it is for, with what it offers.
fn menu_list<'a>(
    hypr: &'a hyprland::State,
    address: &str,
) -> Option<(&'a hyprland::Window, Vec<Do>)> {
    let w = hypr.windows.iter().find(|w| w.address == address)?;
    Some((w, super::window_menu::list(w, &Places::of(hypr))))
}

/// The menu's row the keys are on done (asked once when it asks); the panel stays open to
/// show it done, except for the window rule (Settings opens).
fn menu_do(st: &mut State, hypr: &hyprland::State) -> Act {
    let Some(m) = st.menu() else {
        return Act::None;
    };
    let Some((w, list)) = menu_list(hypr, &m.address) else {
        st.set_menu(None);
        return Act::None;
    };
    let Some(&d) = list.get(m.selected) else {
        return Act::None;
    };
    if d.confirm(w).is_some() && m.armed != Some(d) {
        if let Some(m) = st.menu_mut() {
            m.armed = Some(d);
        }
        return Act::None;
    }
    let act = d.act(w);
    st.set_menu(None);
    act
}

/// The window menu as drawn, where it sits in the panel, and its height.
type Placed = (View, (f32, f32), f32);

/// The menu as drawn: Command's action menu (`command::act_row` rows with the user's shortcuts, on
/// a sheet in the menu's colour with its outline), at its window's corner, kept inside the
/// panel and the room; where it sits and its height. The menu's width, or the panel's inside
/// when that is narrower.
#[expect(
    clippy::disallowed_methods,
    reason = "the menu is the Menu width, or the panel's inside when that is narrower"
)]
fn menu_view(st: &State, cx: &Cx<'_>, l: &Layout<'_>) -> Option<Placed> {
    use crate::ui::core::Lit;
    let m = st.menu()?;
    let (s, hypr) = (cx.scheme, cx.hypr);
    let (w, list) = menu_list(hypr, &m.address)?;
    let rows: Vec<View> = list
        .iter()
        .enumerate()
        .map(|(i, d)| {
            let armed = m.armed == Some(*d);
            let words = match d.confirm(w) {
                Some(q) if armed => q,
                _ => d.title(w),
            };
            let keys: Vec<&str> = d
                .keys(&st.binds)
                .map(|k| k.iter().map(String::as_str).collect())
                .unwrap_or_default();
            let lit = if i == m.selected {
                Lit::Keyboard
            } else {
                Lit::Rest
            };
            crate::ui::core::act_row_with(
                s,
                d.icon(w),
                &words,
                &keys,
                armed,
                d.confirm(w).is_some(),
                lit,
            )
            .key(format!("act-{i}"))
            .on_pointed(send(msg(Message::MenuHover(i))))
            .on_press(send(msg(Message::MenuDo(i))))
        })
        .collect();
    let n = rows.len() as f32;
    let side = COLUMN.side();
    let panel_w = l.width;
    let menu_w = Width::Menu.px().min(panel_w - 2.0 * side);
    let height = n * Height::Control.px() + 2.0 * Surface::Sheet.inset().px();
    let p = l.spots.iter().find(|p| p.w.address == m.address)?;
    let x = p.x.min(panel_w - side - menu_w).max(side);
    // At its window's top, kept inside the room (on a window low on a tall sheet it stands
    // higher, never cut by the screen's edge).
    let y = (p.y + CARD_IN.px())
        .min(st.room.tall - side - height)
        .max(side);
    let view = ui::stack(Space::None)
        .key("menu")
        .w(menu_w)
        // Its own height: a layer is otherwise as tall as the panel under it.
        .h(height)
        .inset(Space::Related, Space::Related)
        .shaped(Shape::Of(Surface::Sheet))
        .fill(rgba(s.menu()))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .children(rows)
        // A press on its own padding stays with it (not the window under it).
        .on_press(|_: &mut crate::ui::core::Outbox| {});
    Some((view, (x, y), height))
}

/// One level back on its stack (`panels::back`): the window's menu goes, else the letters typed;
/// the panel stays. False on its windows (Esc closes it).
pub fn back(st: &mut State) -> bool {
    st.nav.pop().is_some()
}

#[cfg(test)]
mod tests {
    fn window(x: f32, y: f32, w: f32, h: f32) -> super::hyprland::Window {
        super::hyprland::Window {
            x,
            y,
            w,
            h,
            ..Default::default()
        }
    }

    fn at() -> kestrel_runtime::Rectangle {
        kestrel_runtime::Rectangle::new(
            kestrel_runtime::Point::new(0.0, 0.0),
            kestrel_runtime::Size::new(0.0, 0.0),
        )
    }

    /// Three windows on two workspaces, `b` focused now, `c` before it, `a` longest ago.
    fn three() -> super::hyprland::State {
        let win = |address: &str, workspace: i32, focus: i32| super::hyprland::Window {
            address: address.into(),
            class: "kitty".into(),
            workspace,
            focus,
            ..window(0.0, 0.0, 800.0, 600.0)
        };
        super::hyprland::State {
            windows: vec![win("a", 1, 2), win("b", 1, 0), win("c", 2, 1)],
            window_address: "b".into(),
            ..Default::default()
        }
    }

    /// The overview (Super+Tab) shows the workspaces as they are: the bar's group of five and
    /// every other with windows, each window in its workspace's tile where it stands; it starts
    /// on the window you are in; the arrows cross tiles (an empty workspace is a place too),
    /// Enter on one goes there, and a number goes to that workspace.
    #[test]
    fn the_overview_shows_the_workspaces_as_they_are() {
        use crate::panels::Key;
        let mut hypr = three();
        hypr.active = vec![(String::new(), 1)];
        hypr.windows[1].x = 960.0;
        hypr.windows.push(super::hyprland::Window {
            address: "d".into(),
            workspace: 7,
            ..window(0.0, 0.0, 800.0, 600.0)
        });
        let mut st = super::State::default();
        let out = kestrel_runtime::OutputId::for_tests(1);
        let _ = super::prepare(&mut st, &hypr, out, at(), super::Room::default(), 5);
        assert_eq!(super::spaces_of(&st, &hypr), [1, 2, 3, 4, 5, 7]);
        assert_eq!(st.selected.as_deref(), Some("b"), "the window you are in");
        let l = super::spaces_layout(&st, &hypr);
        let tile = |id: i32| l.tiles.iter().find(|t| t.0 == id).copied().unwrap();
        let spot = |a: &str| l.spots.iter().find(|p| p.w.address == a).unwrap();
        // Each window in its own tile, at its place scaled: b right of a on workspace 1.
        assert!(spot("c").x > tile(2).1 && spot("c").x < tile(3).1);
        assert!(spot("b").x > spot("a").x && spot("b").x < tile(2).1);
        // Right from b: c, on the next tile; then the empty workspace 3, where Enter goes.
        super::move_in_spaces(&mut st, &hypr, Key::Right);
        assert_eq!(st.selected.as_deref(), Some("c"));
        super::move_in_spaces(&mut st, &hypr, Key::Right);
        assert_eq!((st.selected.as_deref(), st.space), (None, Some(3)));
        assert!(matches!(
            super::update_submit(&mut st, &hypr),
            super::Act::CloseThen(crate::services::compositor::Action::FocusWorkspace(3))
        ));
        assert!(matches!(
            super::nth(&mut st, &hypr, 4),
            super::Act::CloseThen(crate::services::compositor::Action::FocusWorkspace(5))
        ));
    }

    /// Alt+Tab starts on the window used before this one; Tab steps on through the order of
    /// use, Shift+Tab back; a quick Alt+Tab (let go before it shows) goes there with nothing
    /// drawn.
    #[test]
    fn alt_tab_goes_to_the_window_used_before() {
        use crate::api::WindowSwitch;
        let hypr = three();
        let mut st = super::State::default();
        let out = kestrel_runtime::OutputId::for_tests(1);
        let room = super::Room::default();
        let _ = super::switch(&mut st, &hypr, false, out, at(), room, WindowSwitch::Next);
        assert_eq!(st.recent, ["b", "c", "a"]);
        assert_eq!(st.selected.as_deref(), Some("c"));
        let _ = super::switch(&mut st, &hypr, false, out, at(), room, WindowSwitch::Next);
        assert_eq!(st.selected.as_deref(), Some("a"));
        let _ = super::switch(
            &mut st,
            &hypr,
            false,
            out,
            at(),
            room,
            WindowSwitch::Previous,
        );
        assert_eq!(st.selected.as_deref(), Some("c"));
        match super::switch(&mut st, &hypr, false, out, at(), room, WindowSwitch::Done) {
            super::Act::Dispatch(crate::services::compositor::Action::FocusWindow(a)) => {
                assert_eq!(a, "c");
            }
            _ => panic!("a quick Alt+Tab focuses the window chosen"),
        }
        assert!(st.pending.is_none() && !st.held);
        // Let go again (a stray release): nothing.
        assert!(matches!(
            super::switch(&mut st, &hypr, false, out, at(), room, WindowSwitch::Done),
            super::Act::None
        ));
        // Backwards from the start: the window used longest ago.
        let _ = super::switch(
            &mut st,
            &hypr,
            false,
            out,
            at(),
            room,
            WindowSwitch::Previous,
        );
        assert_eq!(st.selected.as_deref(), Some("a"));
    }

    /// A switcher whose menu opened stays when Alt is let go.
    #[test]
    fn a_menu_keeps_the_switcher_open() {
        use crate::api::WindowSwitch;
        let hypr = three();
        let mut st = super::State::default();
        let out = kestrel_runtime::OutputId::for_tests(1);
        let room = super::Room::default();
        let _ = super::switch(&mut st, &hypr, false, out, at(), room, WindowSwitch::Next);
        st.pending = None;
        st.held = false;
        assert!(matches!(
            super::switch(&mut st, &hypr, true, out, at(), room, WindowSwitch::Done),
            super::Act::None
        ));
    }

    /// A window's picture is the whole window, in its own shape, inside its card's box.
    #[test]
    fn a_picture_is_the_whole_window() {
        let wins: Vec<super::hyprland::Window> = [
            (1920.0, 1080.0),
            (800.0, 1000.0),
            (3840.0, 400.0),
            (f32::NAN, 0.0),
        ]
        .into_iter()
        .map(|(w, h)| window(0.0, 0.0, w, h))
        .collect();
        let all: Vec<&super::hyprland::Window> = wins.iter().collect();
        let l = super::row_layout(super::Room::default(), &all, &all, false);
        for p in &l.spots {
            let (pw, ph) = p.size;
            assert!(pw <= p.card.0 && ph <= l.grid.ph, "{pw} {ph}");
            let (w, h) = (p.w.w, p.w.h);
            if w.is_finite() && h > 0.0 {
                assert!(((pw / ph) - (w / h)).abs() / (w / h) < 0.2, "{pw} {ph}");
            }
        }
    }

    /// A chosen window that closes while the switcher is up hands the mark to the card that
    /// took its place (GNOME's `_itemRemovedHandler`), the one before when it was the last.
    #[test]
    fn a_closed_window_hands_its_mark_on() {
        use crate::api::WindowSwitch;
        let mut hypr = three();
        let mut st = super::State::default();
        let out = kestrel_runtime::OutputId::for_tests(1);
        let room = super::Room::default();
        let _ = super::switch(&mut st, &hypr, false, out, at(), room, WindowSwitch::Next);
        assert_eq!(st.selected.as_deref(), Some("c"));
        hypr.windows.retain(|w| w.address != "c");
        super::windows_changed(&mut st, &hypr);
        assert_eq!(st.selected.as_deref(), Some("a"), "the next card");
        hypr.windows.retain(|w| w.address != "a");
        super::windows_changed(&mut st, &hypr);
        assert_eq!(
            st.selected.as_deref(),
            Some("b"),
            "the last gone: the one before"
        );
    }

    /// A workspace with a fullscreen window shows it alone in the overview, as its screen does.
    #[test]
    fn a_fullscreen_window_hides_its_workspace_s_others() {
        let mut hypr = three();
        hypr.active = vec![(String::new(), 1)];
        hypr.windows[0].fullscreen = 2;
        let mut st = super::State::default();
        let out = kestrel_runtime::OutputId::for_tests(1);
        let _ = super::prepare(&mut st, &hypr, out, at(), super::Room::default(), 5);
        let shown: Vec<&str> = super::in_spaces(&st, &hypr)
            .iter()
            .map(|w| w.address.as_str())
            .collect();
        assert_eq!(shown, ["a", "c"], "b is under a on workspace 1");
    }

    /// The switcher keeps its cards inside the sheet and the room, apart from one another, each
    /// window's picture whole in its card and in its own shape; its rows are shared out evenly.
    #[test]
    fn the_switcher_keeps_its_cards_in_place() {
        let shapes = [
            (1896.0, 1020.0),
            (944.0, 1020.0),
            (640.0, 360.0),
            (944.0, 506.0),
            (3840.0, 400.0),
            (500.0, 1000.0),
        ];
        let wins: Vec<super::hyprland::Window> = (0..13)
            .map(|i| super::hyprland::Window {
                address: format!("w{i}"),
                workspace: 1,
                ..window(
                    0.0,
                    0.0,
                    shapes[i % shapes.len()].0,
                    shapes[i % shapes.len()].1,
                )
            })
            .collect();
        let all: Vec<&super::hyprland::Window> = wins.iter().collect();
        let room = super::Room::default();
        for n in [1, 5, 13] {
            let all = &all[..n];
            for (name, l) in [("row", super::row_layout(room, all, all, false))] {
                assert_eq!(l.spots.len(), n, "{name}");
                assert!(l.width <= room.wide && l.height <= room.tall, "{name} {n}");
                for (i, p) in l.spots.iter().enumerate() {
                    let (cw, ch) = p.card;
                    assert!(
                        p.x >= 0.0 && p.x + cw <= l.width,
                        "{name} {n}: card {i} across"
                    );
                    assert!(
                        p.y >= 0.0 && p.y + ch <= l.height,
                        "{name} {n}: card {i} down"
                    );
                    for q in &l.spots[i + 1..] {
                        let apart = p.x + cw <= q.x
                            || q.x + q.card.0 <= p.x
                            || p.y + ch <= q.y
                            || q.y + q.card.1 <= p.y;
                        assert!(apart, "{name} {n}: cards {i} overlap");
                    }
                    let (pw, ph) = p.size;
                    let (ww, wh) = (p.w.w, p.w.h);
                    assert!(
                        (pw / ph - ww / wh).abs() / (ww / wh) < 0.1,
                        "{name}: shape {i}"
                    );
                    assert!(pw <= cw && ph <= ch, "{name}: picture {i} in its card");
                }
            }
        }
        // Thirteen cards of one shape stand in rows of near the same length (greedily filled
        // they stood seven, five and one).
        let same: Vec<super::hyprland::Window> = (0..13)
            .map(|i| super::hyprland::Window {
                address: format!("s{i}"),
                ..window(0.0, 0.0, 1600.0, 900.0)
            })
            .collect();
        let same: Vec<&super::hyprland::Window> = same.iter().collect();
        let l = super::row_layout(room, &same, &same, false);
        let mut rows: Vec<usize> = Vec::new();
        let mut last = f32::NAN;
        for p in &l.spots {
            if p.y != last {
                rows.push(0);
                last = p.y;
            }
            *rows.last_mut().unwrap() += 1;
        }
        let (lo, hi) = (rows.iter().min().unwrap(), rows.iter().max().unwrap());
        assert!(hi - lo <= 1, "{rows:?}");
    }
}
