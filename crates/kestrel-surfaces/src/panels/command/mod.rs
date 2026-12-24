//! The Command surface (kestrel 2's launcher, docs/DESIGN-v2-2026-12-14.md §2.2): type to find
//! an app, an open window, an app's action, a project or a file used lately; scopes narrow it
//! (`scope`: chips, Tab, `:` and `/`); the results sit under their sections beside the
//! selected one's detail (`view`, `detail`); Ctrl+K opens its action menu (`actions`).
//! Prefixes switch mode: `:` clipboard history, `/` files, `!` what runs (ports, containers,
//! processes), `.` emoji, and, with no chip of their own, `=` maths, `>` run a command, `?` web
//! search, `;` saved texts (`[[snippets]]`, pasted into the app in front), `@` developer sources
//! (SSH hosts, Zed projects, herdr workspaces, git projects: `dev`).
//! What the query is (a place in a file, a commit, an issue, a link, a port, a colour, an
//! email, a quantity) comes first with what Enter does to it (`plumb`).
//! `/` lists the home folder's files once (`services::search::list`) and every keystroke
//! narrows and ranks that list in memory: every word in the name, best first (`rank_files`).
//! Space on a file shows it in Quick Look (`super::quicklook`) in the results' place, as a
//! file browser's Space does; Space or Esc takes it away, and typing on goes on with the
//! query, the space kept (so a second word still narrows).
//! A link's key and words (`gh serde`, `[[quicklinks]]`) put that link first. Alt+1-9 runs
//! the row of that number; the rows under every search come in `[launcher] fallbacks`' order.

// The whole surface is on the kit (row C10): every file under the design kit's lint.
#![deny(clippy::disallowed_methods)]

mod actions;
mod arm;
mod calc;
mod clips;
mod context;
mod convert;
mod detail;
mod dev;
mod emoji;
pub(crate) mod machine;
mod many;
mod pane;
/// What a piece of text is (a place, a commit, a link…) and what to do with it: one table for
/// every surface that holds text (the notifications' menu next).
pub mod plumb;
mod recents;
pub mod running;
mod scope;
mod search;
mod shortcuts;
mod update;
mod verbs;
mod view;
pub use actions::Target;
pub use convert::Answer;
pub use emoji::warm as warm_emoji;
pub use scope::{Scope, in_scope, scope_now};
pub use search::*;
pub use update::*;
pub use view::*;

use super::clipboard::{Clip, clip_list};
use super::cx::Cx;
use crate::services::compositor::Action;
use crate::services::{apps, icons};
use crate::theme;
use crate::theme::tok;
use crate::ui::{self, Icon};
use kestrel_runtime::Task;
use std::collections::HashMap;
use std::path::PathBuf;

/// The most rows a search shows: what the Command surface's body holds under four headings
/// (`view::BODY_H`; the old launcher's card held 8), the first nine with their Alt+N key.
const MAX_RESULTS: usize = 10;
/// Quick Look's card: the whole of the surface's body, under the query and the chips.
const LOOK_W: f32 = view::WIDTH - 2.0 * crate::theme::Space::Related.px();
const LOOK_H: f32 = view::BODY_H - 2.0 * crate::theme::Space::Related.px();

#[derive(Default)]
pub struct State {
    pub query: String,
    /// Its back stack (`Route`): the results; the project chip and a chosen scope under the
    /// query; the marks, a pane's question, the action menu and Quick Look over them, newest
    /// last. Esc and Backspace on the empty query pop it (`back`).
    nav: crate::ui::nav::Stack<Route>,
    /// The projects' summaries the detail shows (branch, remote, latest commits): read off
    /// the UI thread with the projects (each opening, at its first letter), so a project's
    /// detail is whole on the frame it is selected.
    git: HashMap<PathBuf, crate::services::git::Summary>,
    pub selected: usize,
    /// The arrows have been used since opening: until then (and while nothing is typed) no
    /// row is highlighted.
    touched: bool,
    /// The pointer chose the selection (so leaving the rows hides it again).
    by_pointer: bool,
    apps: Vec<apps::App>,
    /// Each app's use now, faded with age (`command::used`), for ordering.
    counts: HashMap<String, u32>,
    /// What was typed → the app launched for it (`state::Launcher::learned`).
    learned: HashMap<String, String>,
    /// The clipboard history, kept current by the shell (read at start, when the history is
    /// unlocked and after every copy: `App::copied`), never emptied at an opening: Super+V
    /// opens on the list as it is, and Enter pastes the newest copy, not one read a moment
    /// later. None until the first read.
    clips: Option<Vec<Clip>>,
    /// The texts of clips read whole for the detail (by entry id; at most `clips::TEXTS`),
    /// and the ones being read.
    texts: HashMap<u64, String>,
    reading: std::collections::HashSet<u64>,
    /// The copied pictures being made for the results (`clips::pictures`), by entry id, and
    /// those whose thumbnail could not be made (not asked for again until the history is read
    /// again).
    picturing: std::collections::HashSet<u64>,
    /// The emoji used lately, newest first (`emoji::recent`).
    emoji: Vec<String>,
    /// How far the results' column is scrolled, in pixels (`view::lines`: only the lines in
    /// view are built, so a history of thousands costs what a page costs).
    scroll: f32,
    /// The ports this user's programs listen on, read off the UI thread at the first letter of
    /// an opening and when the Ports scope is chosen.
    ports: Option<Vec<crate::services::ports::Port>>,
    /// The containers, read from the engine's socket only when the Containers scope is chosen
    /// (asking starts podman's socket-activated service), or why they can't be.
    containers: Option<Result<Vec<crate::services::containers::Container>, String>>,
    /// The container an action is under way for.
    container_busy: Option<String>,
    /// Why the clipboard history can't be listed (its read failed): the `:` rows say it.
    clips_why: Option<String>,
    /// A background read that failed (`Message::Failed`): the last row of a search says it.
    failed: Option<String>,
    /// Why the installed apps / the programs on PATH could not be read (`reload`, before any
    /// opening): said in every opening (`search::entries`) until a read of them works.
    apps_why: Option<String>,
    programs_why: Option<String>,
    /// File search results for the query they were found for.
    files: (String, Vec<PathBuf>),
    /// A pasted path found there (the query it was typed as, the path, whether a folder),
    /// looked at off the UI thread.
    pasted: Option<(String, PathBuf, bool)>,
    /// The home folder's files, listed once when `/` is first typed after opening.
    listed: Option<std::sync::Arc<Vec<crate::services::search::Listed>>>,
    /// The listing is on its way.
    listing: bool,
    /// The query when Space opened Quick Look: typing on means the space was a space.
    spaced: Option<String>,
    /// A script's choice (`kestrel dmenu`): its question number, its lines and what it asks.
    pub dmenu: Option<(u64, Vec<String>, String)>,
    /// Files used lately (the desktop's recently-used list), newest first: read off the UI
    /// thread at the first letter typed in an opening (`more`).
    recent: Vec<PathBuf>,
    /// The machine while the Running scope shows (`services::system::Detail`): its readings
    /// for the detail and its processes for the Processes section, read as the scope is
    /// chosen and every 1.5 s after (`Message::Machine`); gone when another scope shows, so
    /// a pid of an earlier showing is never ended.
    machine: Option<crate::services::system::Detail>,
    /// The process it is to open on (the bar's slowdown item: `Message::Show`): lit as the
    /// Running scope shows, listed whatever its share; gone as the surface closes.
    on: Option<u32>,
    /// What runs, read whole before Command opened on it (`running::read_all`): the opening
    /// takes it, so its first frame has every row.
    prepared: Option<running::Read>,
    /// Asked to open on what runs, its read on the way (`running::ask`).
    running_asked: bool,
    /// The query's first word is a program on PATH (offered as a command to run).
    exe: bool,
    /// The programs on PATH, by name: read off the UI thread with the apps (a keystroke
    /// looked in every PATH folder for its first word).
    programs: std::sync::Arc<std::collections::HashSet<String>>,
    /// A destructive action asked once, and where (`arm`): the next press there does it.
    armed: crate::ui::core::Asked<arm::Armed>,
    /// Counts the action menus opened and closed: an arm made in one holds in that one only.
    menus: u64,
    /// A Shift run under way: the row it began on and the marks before it, so moving back
    /// over a row the run marked unmarks it (a list's Shift+arrows).
    marking: Option<(usize, Vec<many::Mark>)>,
    /// The time zones conversions know (read off the UI thread when the launcher first opens).
    zones: convert::Zones,
    /// The exchange rates kept (from disk, then the bank at most daily).
    rates: Option<crate::services::rates::Rates>,
    /// The rates kept on disk were read (once: none kept stays none until the bank answers;
    /// read again at every opening, a missing file was looked for at each press of Super).
    rates_read: bool,
    /// Why no rates could be read (shown only while none are kept).
    rates_error: Option<String>,
    /// The bank was asked since the launcher opened (asked once per opening at most).
    rates_asked: bool,
    /// The git projects under `[agents] projects_dir`, with their recent agent sessions: read
    /// off the UI thread at the first letter typed in an opening (`more`).
    projects: Vec<crate::services::agents::Project>,
    /// SSH hosts and Zed's recent projects (`dev`), read off the UI thread.
    dev: std::sync::Arc<crate::services::dev::Sources>,
    /// herdr's workspaces, asked of its server each time the launcher opens.
    herdr: Vec<crate::services::herdr::Workspace>,
    /// herdr's panes, asked of its server each time the launcher opens: which pane a terminal
    /// window shows (`pane::of_window`; the last opening's until the answer comes).
    panes: Vec<crate::services::herdr::Pane>,
    /// The window it was opened over (its address), and what is known there of the folders
    /// windows work in: the coding agents' titles and folders (`context`).
    over: Option<String>,
    agent_dirs: Vec<(Vec<String>, PathBuf)>,
    /// Where "Open the next error" is in a pane's output (`pane::Cursor`), kept between
    /// openings: one place per press.
    errors: Option<pane::Cursor>,
    /// That folder, as the opening was given it.
    projects_dir: PathBuf,
    /// The text selected in the app in front, as `kestrel open command --selection` opened the
    /// surface with it (for this opening only; never kept beyond it).
    selection: Option<Selected>,
    /// The files used lately and the projects were asked for in this opening.
    more_asked: bool,
    /// How many selections had been made when the surface last looked (`services::clipboard::
    /// selection_made`): a new one since is offered on top (`picked`).
    selection_seen: u64,
    /// The text selected in an app since the surface last opened, read as it opened (the
    /// explicit ask: never kept beyond this opening, never written anywhere), shown as the
    /// "Selection" row on top with what fits it.
    picked: Option<std::sync::Arc<str>>,
    /// It shows (opened, not closed since): what its rows' detail and pictures need is made
    /// only then (`update::prepared`). Closed, its messages (the clipboard's thumbnails at
    /// start, the apps read again) searched the whole list for rows no one saw, 8-19 ms on the
    /// UI thread each (the user's log 2026-12-16).
    pub shown: bool,
    /// Which opening this is (an answer for an earlier one is dropped).
    opening: u64,
    /// Counts each change to what the searches read (a list read in, an entry deleted): the
    /// chips' counts are kept for a query and this (`scope::counts`).
    generation: u64,
    counted: std::cell::RefCell<Option<scope::Counted>>,
    /// The user's Hyprland binds and what each runs (`keymap`), read at each opening: a row's
    /// real shortcut is drawn from them (`shortcuts`).
    binds: std::sync::Arc<Vec<crate::keymap::Bind>>,
    /// Hyprland's described shortcuts by category (the Shortcuts scope), or why they could not
    /// be read; none until that scope is first shown, then read again at each showing.
    keys: Option<Result<KeyGroups, String>>,
    /// The last things acted on (`recents`), and the projects among them.
    recents: Vec<crate::state::Recent>,
    recent_projects: Vec<crate::services::agents::Project>,
    /// What the query is, settled off the UI thread (`plumb::settle`: the file found, the commit
    /// in a repository), for the query it was read for.
    plumbed: Option<(String, Vec<plumb::Thing>)>,
    /// The apps the user hid from Command (their desktop ids): found in the Apps scope only, where
    /// their menu shows them again (`state::Launcher::hidden`).
    hidden: std::collections::BTreeSet<String>,
}

/// The action menu over the results: whose, and the query and row it was opened on (the
/// results stay shown under it, and Esc goes back to them).
type Menu = (Target, String, usize);

/// A level of Command (docs/ARCHITECTURE-FRONTEND-2026-12-15.md §1.2), holding what it is.
#[derive(Clone, Debug, Default, PartialEq)]
enum Route {
    #[default]
    Results,
    /// The project of the window it was opened over (`context`): its rows first, shown as a
    /// chip before the query until Esc or Backspace on the empty field takes it away.
    Project(context::Context),
    /// The chip chosen (Tab, a press, `open command/<scope>`); with none, All, where a typed
    /// prefix picks one (`scope::mode`). It stands under what is opened over the results.
    Scope(Scope),
    /// The rows marked (Shift+↓ and Shift+↑, `many`): Ctrl+K, a right click, the chords and the
    /// detail act on all of them. A new query keeps the ones it still finds.
    Marks(Vec<many::Mark>),
    /// "Tell me when it prints…" chosen on a pane: the query is the text to wait for.
    Asking(crate::services::herdr::Pane),
    /// The action menu (Ctrl+K or a right click on a row, as Raycast's action panel). What is
    /// typed meanwhile narrows the actions.
    Menu(Menu),
    /// Quick Look on the selected file.
    Look(super::quicklook::Look),
}

impl State {
    /// The newest level `f` reads something from.
    fn on<'a, T: ?Sized>(&'a self, f: impl Fn(&'a Route) -> Option<&'a T>) -> Option<&'a T> {
        self.nav.iter().rev().find_map(f)
    }

    /// The action menu open over the results.
    fn actions(&self) -> Option<&Menu> {
        self.on(|r| match r {
            Route::Menu(m) => Some(m),
            _ => None,
        })
    }

    /// The menu opened over the results (in place of one open).
    fn open_menu(&mut self, m: Menu) {
        self.nav.remove(|r| matches!(r, Route::Menu(_)));
        self.nav.go(Route::Menu(m));
    }

    /// The menu taken away, what it held.
    fn take_menu(&mut self) -> Option<Menu> {
        match self.nav.remove(|r| matches!(r, Route::Menu(_))) {
            Some(Route::Menu(m)) => Some(m),
            _ => None,
        }
    }

    /// The chip chosen (All with none).
    fn scope(&self) -> Scope {
        self.nav
            .iter()
            .find_map(|r| match r {
                Route::Scope(s) => Some(*s),
                _ => None,
            })
            .unwrap_or_default()
    }

    /// The chip chosen: All takes the scope's level away; another stands at its level, under
    /// what is opened over the results.
    fn set_scope(&mut self, s: Scope) {
        if s != Scope::All
            && let Some(Route::Scope(now)) = self.nav.find_mut(|r| matches!(r, Route::Scope(_)))
        {
            *now = s;
            return;
        }
        self.nav.remove(|r| matches!(r, Route::Scope(_)));
        if s == Scope::All {
            return;
        }
        let mut over = Vec::new();
        while !matches!(self.nav.top(), Route::Results | Route::Project(_)) {
            match self.nav.pop() {
                Some(r) => over.push(r),
                None => break,
            }
        }
        self.nav.go(Route::Scope(s));
        for r in over.into_iter().rev() {
            self.nav.go(r);
        }
    }

    /// The rows marked.
    fn marks(&self) -> &[many::Mark] {
        self.on(|r| match r {
            Route::Marks(m) => Some(m.as_slice()),
            _ => None,
        })
        .unwrap_or_default()
    }

    /// The rows marked now (none: the level goes).
    fn set_marks(&mut self, marks: Vec<many::Mark>) {
        if marks.is_empty() {
            self.nav.remove(|r| matches!(r, Route::Marks(_)));
        } else if let Some(Route::Marks(m)) = self.nav.find_mut(|r| matches!(r, Route::Marks(_))) {
            *m = marks;
        } else {
            self.nav.go(Route::Marks(marks));
        }
    }

    /// The pane "Tell me when it prints…" is asked on.
    fn asking(&self) -> Option<&crate::services::herdr::Pane> {
        self.on(|r| match r {
            Route::Asking(p) => Some(p),
            _ => None,
        })
    }

    /// The project chip.
    fn context(&self) -> Option<&context::Context> {
        self.on(|r| match r {
            Route::Project(c) => Some(c),
            _ => None,
        })
    }

    /// Quick Look, when it shows.
    fn look(&self) -> Option<&super::quicklook::Look> {
        self.on(|r| match r {
            Route::Look(l) => Some(l),
            _ => None,
        })
    }

    fn look_mut(&mut self) -> Option<&mut super::quicklook::Look> {
        match self.nav.find_mut(|r| matches!(r, Route::Look(_))) {
            Some(Route::Look(l)) => Some(l),
            _ => None,
        }
    }

    /// Quick Look put away.
    fn look_away(&mut self) {
        self.nav.remove(|r| matches!(r, Route::Look(_)));
    }
}

/// A coding agent's pane in herdr that text can be sent to (`herdr::paste`): its name and
/// its pane.
#[derive(Clone, Debug, PartialEq)]
pub struct AgentPane {
    pub label: String,
    pub pane: String,
    /// Its second line: which pane, so two sessions in one folder are told apart.
    pub detail: String,
}

/// What can be done with a file beside opening it (DESIGN-v2 §11 rule 2's chords).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileDo {
    /// Its path copied (Ctrl+C).
    CopyPath,
    /// Its folder shown, the file in it (Ctrl+O).
    Reveal,
}

/// The selection the surface was opened with: whole, and as the query shows it (one line).
/// While the query is still that, what fits it comes first (`search::selected`).
#[derive(Clone, Debug)]
struct Selected {
    /// Kept once and shared by the rows made of it (a selection can be megabytes).
    text: std::sync::Arc<str>,
    query: String,
}

const EMOJI: &str = include_str!("../../../../../assets/emoji.txt");
const SEARCH_URL: &str = "https://duckduckgo.com/?q=";

#[derive(Clone, Debug)]
pub enum Message {
    /// The pointer left the rows.
    LeaveRows,
    /// The pointer came onto a row: it becomes the selection.
    Hover(usize),
    /// A row's action menu (a right click on row `i`; None: the selected row).
    Actions(Option<usize>),
    /// The action menu put away (a press on the results under it).
    Back,
    /// The selected row's `n`th action (pressed in the detail).
    Do(usize),
    /// A clip's whole text, read for the detail (its id, the text).
    ClipText(u64, String),
    /// Copied pictures asked for the results made (or not): their entry ids, each with its
    /// thumbnail (None: it could not be made) (`clips::pictures`).
    Pictured(Vec<(u64, Option<PathBuf>)>),
    /// The results' column scrolled by the wheel or a touchpad, in pixels (up is positive).
    Scroll(f32),
    /// Its bar dragged: to this share of its length (0 to 1).
    ScrollTo(f32),
    /// The emoji grid to a group's first emoji (the detail's group buttons).
    Group(usize),
    /// The ports, read off the UI thread.
    Ports(Vec<crate::services::ports::Port>),
    /// A new selection, read as this opening (its number) asked.
    Picked(u64, Result<String, String>),
    /// The key bindings read (`shortcuts::read`).
    Binds(std::sync::Arc<Vec<crate::keymap::Bind>>),
    /// Hyprland's described shortcuts read, for the Shortcuts scope.
    Keys(Result<KeyGroups, String>),
    /// The containers, or why they can't be listed.
    Containers(Result<Vec<crate::services::containers::Container>, String>),
    /// A container's start, stop or restart answered.
    ContainerDone(Result<(), String>),
    /// A chip pressed.
    Scope(Scope),
    /// The projects' summaries read (`State::git`).
    Gits(Vec<(PathBuf, crate::services::git::Summary)>),
    /// A picture the detail shows is made: drawn again with it.
    Prepared,
    Query(String),
    Move(i32),
    Submit,
    Launch(usize),
    /// The clipboard history, or why it can't be read.
    Clips(Result<Vec<Clip>, String>),
    /// A background read failed (the apps, the files used lately, the time zones…): said as
    /// the last row of a search, never read as nothing found.
    Failed(String),
    /// The home folder's files, listed off the UI thread.
    Listed(std::sync::Arc<Vec<crate::services::search::Listed>>),
    /// A pasted path looked at: the query it was typed as, and the path and whether it is a
    /// folder if it is there.
    Pasted(String, Option<(PathBuf, bool)>),
    /// Files used lately, read in the background.
    Recent(Vec<PathBuf>),
    /// The projects and their recent agent sessions, read in the background.
    Projects(Vec<crate::services::agents::Project>),
    /// SSH hosts and Zed's recent projects, read in the background.
    Dev(std::sync::Arc<crate::services::dev::Sources>),
    /// herdr's workspaces, asked of its server in the background.
    Herdr(Vec<crate::services::herdr::Workspace>),
    /// herdr's panes, asked of its server as it opens.
    Panes(Vec<crate::services::herdr::Pane>),
    /// A pane's output read for "Open the next error": the pane, and the places in it found
    /// on the disk (`pane::next_error`), or why it could not be read.
    PaneErrors(String, Result<Vec<plumb::Thing>, String>),
    /// The project chip taken away (`context`).
    DropContext,
    /// A reading of the machine (`State::machine`).
    Machine(crate::services::system::Detail),
    /// Open on this process (the bar's slowdown item, before it opens the Running scope).
    Show(u32),
    /// The installed apps, read in the background.
    Apps(Vec<apps::App>),
    /// Why the installed apps could not be read (`reload`).
    AppsFailed(String),
    /// The programs on PATH, read in the background.
    Programs(std::sync::Arc<std::collections::HashSet<String>>),
    /// Why the programs on PATH could not be read (`reload`).
    ProgramsFailed(String),
    /// Every time zone's place names and this computer's zone, read in the background.
    Places(
        std::sync::Arc<HashMap<String, String>>,
        Option<jiff::tz::TimeZone>,
    ),
    /// Time zones a query names, loaded in the background.
    Zones(Vec<(String, jiff::tz::TimeZone)>),
    /// The exchange rates kept on disk, read in the background.
    KeptRates(Option<crate::services::rates::Rates>),
    /// The bank's answer (rates, or why none).
    Rates(Result<crate::services::rates::Rates, String>),
    /// Space: Quick Look on the selected file, or away again.
    Look,
    /// A Quick Look preview is ready.
    Looked(std::sync::Arc<super::quicklook::Preview>),
    /// What the query is, settled off the UI thread: the query it was read for, the things.
    Plumbed(String, Vec<plumb::Thing>),
    /// A snippet's or a link's placeholders filled in off the UI thread (`update::fill`), or
    /// why they can't be: what it is for.
    Filled(Use, Result<crate::placeholders::Filled, String>),
}

/// What can be done with a clipboard entry beside pasting it (its action menu: what the
/// clipboard panel's buttons and menu did, and `kestrel paste …`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ClipDo {
    /// Back on the clipboard only, not pasted (Shift+Enter).
    Copy,
    Paste(crate::paste::Transform),
    /// On the paste stack, or off it when it is on it (true).
    Queue(bool),
    /// The window it was copied in, focused again (its app's latest window once that one is
    /// gone).
    Source,
    /// Kept at the top, or no longer (true: it is pinned).
    Pin(bool),
    /// Out of the history.
    Delete,
    /// Every entry but the pinned out of the history (asked once first).
    Clear,
}

/// What can be done with a port being listened on (the ports panel's buttons).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PortDo {
    /// Its address copied ("localhost:3000").
    Copy,
    /// Its program asked to stop (asked once first).
    Stop,
    /// Told when the port is free again (WORLD-UX #9).
    TellWhenFree,
}

/// What can be done with a container (the containers panel's buttons).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ContainerDo {
    Start,
    Stop,
    Restart,
    /// A port it publishes, opened in the browser.
    Open(u16),
}

/// What can be done with an app beside opening it (its menu: docs/qa/AUDIT-2026-12-15.md
/// gap 10).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AppDo {
    /// Its desktop entry shown in the file manager (Windows' "Open file location").
    ShowInFiles,
    /// Left out of All (found in the Apps scope only), or put back (true: it is hidden).
    Hide(bool),
}

/// What a template filled in is for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Use {
    /// Pasted into the app in front (a snippet).
    Paste,
    /// Opened (a link).
    Open,
}

/// The installed apps and the programs on PATH, off the UI thread: at start, and again each
/// time their folders changed (`services::stale`, `app::Message::Entries`). They are kept
/// current by the watching thread, never read when the launcher opens (every .desktop file
/// read and every program on PATH stat'ed, ~12 000 here, at each press of Super, on threads
/// competing with its first frame). Read before any opening, so a failure is kept until a
/// read that works (`State::apps_why`, `programs_why`), not for one opening as `failed` is.
pub fn reload() -> Task<Message> {
    Task::batch([
        read_or(
            "Reading the installed apps",
            apps::installed,
            Message::Apps,
            Message::AppsFailed,
        ),
        read_or(
            "Reading the programs on PATH",
            apps::programs,
            Message::Programs,
            Message::ProgramsFailed,
        ),
    ])
}

/// `f` on the blocking pool, its answer `then`; a panic in it kept as the launcher's failure
/// to say (`Message::Failed`), never read as nothing there (each read's
/// `.unwrap_or_default()` did: QA 2026-12-05).
fn read<T: Send + 'static>(
    what: &'static str,
    f: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) -> Message + Send + 'static,
) -> Task<Message> {
    read_or(what, f, then, Message::Failed)
}

/// `read`, its failure said as `failed`.
fn read_or<T: Send + 'static>(
    what: &'static str,
    f: impl FnOnce() -> T + Send + 'static,
    then: impl FnOnce(T) -> Message + Send + 'static,
    failed: fn(String) -> Message,
) -> Task<Message> {
    Task::perform(super::blocking(what, f), move |r| match r {
        Ok(v) => then(v),
        Err(why) => failed(why),
    })
}

/// The files used lately and the projects with their agent sessions, read off the UI thread.
/// Only typed queries show them (two letters or more), so they are read at the first letter
/// of an opening, not when it opens: nothing is read while its first frame is drawn, and they
/// are in before the second letter (each is fresh for the query, as Spotlight's are).
fn more(st: &mut State) -> Act {
    if st.more_asked {
        return Act::None;
    }
    st.more_asked = true;
    let recent = read(
        "Reading the files used lately",
        crate::services::recent::files,
        Message::Recent,
    );
    let dir = st.projects_dir.clone();
    let projects = read(
        "Reading the projects",
        move || crate::services::agents::projects(&dir),
        Message::Projects,
    );
    // The clipboard history, if the shell has not read it yet (it keeps it current).
    let clips = if st.clips.is_none() {
        st.clips = Some(Vec::new());
        Task::perform(clip_list(), Message::Clips)
    } else {
        Task::none()
    };
    // The ports, so the Ports chip can say how many match.
    let ports = running::read_ports();
    // The developer sources (SSH hosts, Zed's projects, herdr's workspaces) with them.
    Act::Run(Task::batch([recent, projects, dev::load(), clips, ports]))
}

pub enum Entry<'a> {
    App(&'a apps::App),
    /// An open window: Enter goes to it (its workspace too).
    Window(&'a crate::services::hyprland::Window),
    /// Something to do to a window (its actions, shown instead of the results).
    WindowDo(
        &'a crate::services::hyprland::Window,
        super::window_menu::Do,
    ),
    /// One of an app's own actions ("New Private Window"), started as the app is.
    AppAction(&'a apps::App, &'a apps::AppAction),
    /// The calculator's answer, or a conversion's.
    Calc(Answer),
    Run(String),
    /// What a text is (`plumb`): Enter does its default.
    Thing(plumb::Thing),
    /// One of the things a text is can have done to it (its menu).
    ThingDo(plumb::Thing, plumb::Verb),
    /// Something done to an app beside opening it (its menu).
    AppDo(&'a apps::App, AppDo),
    /// The selection copied transformed.
    Transform(crate::paste::Transform, &'a str),
    /// A clipboard history entry.
    Clip(&'a Clip),
    /// Something to do with a clipboard entry (its action menu): paste it transformed, or put
    /// it on the paste stack.
    ClipDo(&'a Clip, ClipDo),
    /// An emoji and its name, and whether it is listed as one used lately.
    Emoji(&'a str, &'a str, bool),
    /// An emoji copied, not pasted (its menu's second action, Shift+Enter).
    EmojiCopy(&'a str),
    /// A port a program of this user's listens on: Enter opens it in the browser.
    Port(&'a crate::services::ports::Port),
    PortDo(&'a crate::services::ports::Port, PortDo),
    /// A container: Enter starts a stopped one, opens a running one's first port.
    Container(&'a crate::services::containers::Container),
    ContainerDo(&'a crate::services::containers::Container, ContainerDo),
    Web(String),
    /// A search of the home folder's files by name for what was typed (`[launcher] fallbacks`).
    Files(String),
    /// A file (or a pasted path), and whether it is a folder: known from the read that found
    /// it (a stat in the view, run for every frame, froze the shell on a dead network mount).
    File(PathBuf, bool),
    /// A process (the Running scope's): Enter ends one of this user's that the session is
    /// not made of (asked first), and asks to be told when any other ends.
    Process(&'a crate::services::system::Proc),
    /// Told when a process ends (its menu's second action, under End).
    ProcessEnds(&'a crate::services::system::Proc),
    /// A Settings page.
    Setting(crate::panels::settings::Page),
    /// A system switch to flip (Wi-Fi, Do not disturb, night light…).
    Switch(Switch),
    /// Something to do in the system (open a panel, lock, connect a device…).
    Command(Command),
    /// A timer, the stopwatch or an alarm to start ("timer 25m", "stopwatch", "alarm 7:30").
    Clock(crate::clocks::Ask),
    /// A saved text (`;`), pasted into the app in front: with what was typed after its name
    /// (its arguments).
    Snippet(&'a crate::config::Snippet, &'a str),
    /// A link (`[[quicklinks]]`), opened with what was typed after its key.
    Quicklink(&'a crate::config::Quicklink, &'a str),
    /// One of a script's lines (`kestrel dmenu`): Enter answers with it.
    Line(&'a str),
    /// One of the registry's commands (`verbs`): Enter sends it.
    Verb(&'static verbs::Verb),
    /// An app's window when it has one, started again (Ctrl+Enter).
    AppNew(&'a apps::App),
    /// Something done to a file (its path copied, its folder shown).
    FileDo(PathBuf, FileDo),
    /// A file opened with another app than its default.
    OpenWith(PathBuf, &'a apps::App),
    /// Text (a path, the selection) typed into a coding agent's pane, not sent: the user presses
    /// Enter there (PRODUCTIVITY gap 4).
    SendTo(std::sync::Arc<str>, &'a AgentPane),
    /// Back to the window the last jump left (`kestrel back`).
    Back(&'a crate::services::hyprland::Window),
    /// The paste stack while it holds entries (how many): Enter pastes the next.
    Stack(usize),
    /// The text selected in an app since the surface last opened (`State::picked`).
    Selection(&'a str),
    /// Why what was asked for can't be listed (the clipboard history's read failed): one
    /// row saying it, which does nothing when chosen.
    Failed(&'a str),
    /// A coding agent session in a project: a new one, or one of its recent ones resumed
    /// (its id and title).
    Agent(
        &'a crate::services::agents::Project,
        Option<&'a (String, String)>,
    ),
    /// A developer source: an SSH host, a Zed project, a herdr workspace, a git project or
    /// one of its actions.
    Dev(dev::Row<'a>),
    /// Something done to every marked row at once ("Close 4 windows": `many`).
    Many(many::Bulk),
    /// Something done with a herdr pane's output (a terminal window's menu: `pane`).
    Pane(&'a crate::services::herdr::Pane, pane::PaneDo),
    /// A keyboard shortcut (the Shortcuts scope): its bind and its category's place in the
    /// list read (`State::keys`).
    Key(&'a crate::services::hyprland::Bind, usize),
}

/// Hyprland's described shortcuts by category ("Category: what it does").
pub type KeyGroups = Vec<(String, Vec<crate::services::hyprland::Bind>)>;

/// What the launcher asks of the shell (`Action` here is the compositor's).
type Act = super::action::Action<Message>;

/// A use's score halves in this long unused.
const HALF_LIFE: f64 = 7.0 * 24.0 * 3600.0;

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// `score` counted at `at`, as it stands at `now`.
fn faded(score: f32, at: u64, now: u64) -> f32 {
    let age = now.saturating_sub(at) as f64;
    (f64::from(score) * 0.5f64.powf(age / HALF_LIFE)) as f32
}

/// Each app's use now (its faded score, in whole uses) and what was typed for which app. The
/// old plain counts are taken over once, as scores counted now.
fn load_counts() -> (HashMap<String, u32>, HashMap<String, String>) {
    let now = now_secs();
    crate::state::update(|s| {
        let old = std::mem::take(&mut s.command.launches);
        for (id, n) in old {
            s.command.used.entry(id).or_insert((n as f32, now));
        }
    });
    crate::state::get(|s| {
        let counts = s
            .command
            .used
            .iter()
            .map(|(k, (score, at))| (k.clone(), faded(*score, *at, now).round() as u32))
            .collect();
        let learned = s
            .command
            .learned
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        (counts, learned)
    })
}

/// The longest text kept as a learned abbreviation (longer is a search, not a habit).
const LEARN_MAX: usize = 16;

/// `id` launched, from what was typed: its use counted (faded to now, plus one) and the words
/// remembered for it.
fn used(st: &mut State, id: String) {
    let now = now_secs();
    let typed = st.query.trim().to_lowercase();
    let learn = !typed.is_empty() && typed.chars().count() <= LEARN_MAX;
    let mut score = 0.0;
    crate::state::update(|s| {
        let e = s.command.used.entry(id.clone()).or_insert((0.0, now));
        *e = (faded(e.0, e.1, now) + 1.0, now);
        score = e.0;
        if learn {
            s.command.learned.insert(typed.clone(), id.clone());
        }
    });
    st.counts.insert(id.clone(), score.round() as u32);
    if learn {
        st.learned.insert(typed, id);
    }
}

/// The launcher opens; `windows` are the windows open now (their icons are prepared for the
/// window rows), `front` the one it opens over and `agents` the coding agents' sessions (where
/// the window it opens over works: `context`).
pub fn open(
    st: &mut State,
    windows: &[crate::services::hyprland::Window],
    front: &str,
    agents: &[crate::services::agents::Session],
    projects: PathBuf,
) -> Act {
    st.query.clear();
    st.nav = crate::ui::nav::Stack::default();
    st.git.clear();
    st.selected = 0;
    st.touched = false;
    // The list it has shows at once; it is read again in the background (an app installed
    // since appears a moment later). Reading it here cost ~30 ms before the first frame.
    (st.counts, st.learned) = load_counts();
    st.scroll = 0.0;
    st.container_busy = None;
    // Read again for this opening when its scope is chosen (podman's service is started only
    // then), and the ports at the first letter; read already when it opens on what runs.
    let prepared = st.prepared.take();
    st.containers = prepared.as_ref().and_then(|r| r.containers.clone());
    st.ports = prepared.as_ref().and_then(|r| r.ports.clone());
    st.emoji = emoji::recent();
    // A read that failed is said for the opening it failed in (and in the journal).
    st.failed = None;
    st.files = (String::new(), Vec::new());
    st.pasted = None;
    // Listed again on the first `/` of this opening, so new files are found.
    st.listed = None;
    st.listing = false;
    st.spaced = None;
    st.rates_asked = false;
    st.armed.clear();
    many::clear(st);
    st.picturing.clear();
    // Read again on `!`: the last opening's list could end a pid reused since.
    st.machine = prepared.and_then(|r| r.machine);
    st.selection = None;
    st.projects_dir = projects;
    st.more_asked = false;
    st.picked = None;
    st.opening += 1;
    st.shown = true;
    st.plumbed = None;
    st.hidden = crate::state::get(|s| s.command.hidden.clone());
    recents::load(st);
    // Where the window it opens over works: from what is known now (the agents, herdr's panes
    // and the projects as last read), so the chip is there on its first frame.
    st.agent_dirs = context::agent_dirs(agents);
    let front = windows
        .iter()
        .find(|w| !front.is_empty() && w.address == front);
    st.over = front.map(|w| w.address.clone());
    if let Some(c) = front.and_then(|w| context::of(st, w)) {
        st.nav.go(Route::Project(c));
    }
    let windows: Vec<String> = windows.iter().map(|w| w.class.clone()).collect();
    // The user's binds, read again (the user may have changed them): the last read's show meanwhile. herdr's
    // panes, for a terminal window's menu.
    let mut tasks = vec![
        shortcuts::read(),
        Task::perform(crate::services::herdr::panes(), Message::Panes),
    ];
    // A selection made since the last opening: read now, as it opens (the explicit ask), and
    // offered on top. Nothing of an older one is read again.
    let made = crate::services::clipboard::selection_made();
    if made != st.selection_seen {
        st.selection_seen = made;
        let opening = st.opening;
        tasks.push(Task::perform(
            super::blocking(
                "Reading the selection",
                crate::services::clipboard::selection_text,
            ),
            move |r| Message::Picked(opening, r.and_then(|r| r)),
        ));
    }
    // What conversions need, read once: the time zones' places and the rates kept on disk.
    if st.zones.places.is_empty() {
        tasks.push(read(
            "Reading the time zones",
            || {
                (
                    std::sync::Arc::new(convert::read_places()),
                    jiff::tz::TimeZone::try_system().ok(),
                )
            },
            |(p, local)| Message::Places(p, local),
        ));
    }
    if st.rates.is_none() && !st.rates_read {
        st.rates_read = true;
        tasks.push(read(
            "Reading the kept exchange rates",
            crate::services::rates::cached,
            Message::KeptRates,
        ));
    }
    // The apps and programs are kept current (`reload`); the files used lately and the
    // projects are read at the first letter (`more`).
    tasks.push(warm(windows, true).discard());
    Act::Run(Task::batch(tasks))
}

/// The installed app with desktop id `id` (`firefox.desktop`, or without `.desktop`).
pub fn app_named<'a>(st: &'a State, id: &str) -> Option<&'a apps::App> {
    let want = id.trim_end_matches(".desktop");
    st.apps
        .iter()
        .find(|a| a.id.trim_end_matches(".desktop") == want)
}

/// `kestrel app <id>`: the app's most recently used window (focused once nothing of kestrel's
/// is over it), else the app started; its use counted as a launch from here is.
pub fn launch_or_focus(
    st: &mut State,
    id: &str,
    windows: &[crate::services::hyprland::Window],
) -> Result<Action, String> {
    let a = app_named(st, id).ok_or_else(|| format!("No app is called {id}"))?;
    let act = match actions::app_windows(a, windows).first() {
        Some(w) => Action::FocusWindow(w.address.clone()),
        None => Action::Exec(apps::command_line(a)?),
    };
    let id = a.id.clone();
    used(st, id);
    Ok(act)
}

/// The surface closed: the text selected in an app goes with it (never kept beyond the
/// opening it was read for).
pub fn closed(st: &mut State) {
    st.shown = false;
    st.machine = None;
    st.on = None;
    st.selection = None;
    st.picked = None;
    st.nav = crate::ui::nav::Stack::default();
    many::clear(st);
}

/// Opened with the text selected in the app in front (`kestrel open command --selection`): it
/// is the query, one line, and what fits it comes first while the query is still it.
pub fn with_selection(st: &mut State, text: String, live: &Live) -> Act {
    let query: String = text
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(500)
        .collect();
    st.selection = Some(Selected {
        text: text.into(),
        query: query.clone(),
    });
    update(st, Message::Query(query), live)
}

// --- Web, files, processes -------------------------------------------------------------------

// --- Calculator ---------------------------------------------------------------------------

/// `path` found with `/`, the arrows on it and in Quick Look (the screen pictures).
#[cfg(any(test, feature = "testing"))]
pub fn looking_at(st: &mut State, path: PathBuf) {
    let q = format!(
        "/{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    st.query = q.clone();
    st.files = (q, vec![path.clone()]);
    st.selected = 0;
    st.touched = true;
    let mut look = super::quicklook::Look::default();
    look.now(path, LOOK_W, LOOK_H);
    st.nav.go(Route::Look(look));
}

#[cfg(test)]
mod tests {
    use super::calc::calc;

    #[test]
    fn an_app_is_not_found_by_its_reverse_dns_prefix() {
        use super::search::id_name;
        assert_eq!(
            id_name("com.github.wwmm.easyeffects.desktop"),
            "easyeffects"
        );
        assert_eq!(id_name("code.desktop"), "code");
        assert_eq!(id_name("org.gnome.Nautilus"), "Nautilus");
    }

    #[test]
    fn maths() {
        assert_eq!(calc("2+2*3").as_deref(), Some("8"));
        assert_eq!(calc("(2+2)*3").as_deref(), Some("12"));
        assert_eq!(calc("2^10").as_deref(), Some("1024"));
        assert_eq!(calc("1/4").as_deref(), Some("0.25"));
        assert_eq!(calc("-3+1").as_deref(), Some("-2"));
        assert_eq!(calc("2+").as_deref(), None);
        assert_eq!(calc("abc"), None);
    }
}

#[cfg(test)]
mod search_tests {
    use super::*;

    fn app(id: &str, name: &str, generic: &str, keywords: &str, exec: &str) -> apps::App {
        apps::App {
            id: id.into(),
            name: name.into(),
            generic: generic.into(),
            comment: String::new(),
            icon: String::new(),
            exec: exec.into(),
            keywords: keywords.into(),
            terminal: false,
            wm_class: String::new(),
            mime: String::new(),
            actions: Vec::new(),
            categories: String::new(),
        }
    }

    fn with_apps() -> State {
        State {
            apps: vec![
                app(
                    "firefox.desktop",
                    "Firefox",
                    "Web Browser",
                    "internet;www",
                    "firefox %u",
                ),
                app(
                    "org.kde.dolphin.desktop",
                    "Dolphin",
                    "File Manager",
                    "files;folders",
                    "dolphin",
                ),
                app(
                    "kitty.desktop",
                    "kitty",
                    "Terminal",
                    "shell;prompt",
                    "/usr/bin/kitty",
                ),
                app(
                    "code.desktop",
                    "Visual Studio Code",
                    "Text Editor",
                    "vscode",
                    "code",
                ),
                app("fire.desktop", "Fire Alarm", "", "", "fire"),
            ],
            ..State::default()
        }
    }

    fn query(st: &mut State, q: &str) {
        st.query = q.into();
    }

    /// Nothing typed and nothing done here but opening apps: the apps opened most, by use,
    /// never the unused ones (it was an empty box: the user's report 2026-12-19).
    #[test]
    fn nothing_typed_offers_the_apps_used_most() {
        let mut st = with_apps();
        query(&mut st, "");
        assert!(
            names(&st).is_empty(),
            "none used yet: nothing, not every app A-Z"
        );
        st.counts.insert("kitty.desktop".into(), 9);
        st.counts.insert("firefox.desktop".into(), 14);
        st.counts.insert("code.desktop".into(), 0);
        assert_eq!(names(&st), ["app:Firefox", "app:kitty"]);
    }

    fn names(st: &State) -> Vec<String> {
        names_in(st, &Live::default())
    }

    fn names_in(st: &State, live: &Live) -> Vec<String> {
        entries(st, live)
            .iter()
            .map(|e| match e {
                Entry::App(a) => format!("app:{}", a.name),
                Entry::Key(b, _) => format!("key:{}", b.what),
                Entry::Window(w) => format!("window:{}", w.title),
                Entry::WindowDo(w, d) => format!("do:{}", d.title(w)),
                Entry::AppAction(a, act) => format!("action:{}:{}", a.name, act.name),
                Entry::Calc(v) => format!("calc:{}", v.text),
                Entry::Run(c) => format!("run:{c}"),
                Entry::Web(t) => format!("web:{t}"),
                Entry::Files(t) => format!("files:{t}"),
                Entry::Clip(c) => format!("clip:{}", c.preview),
                Entry::Thing(t) => format!("thing:{}", t.text()),
                Entry::ThingDo(t, v) => format!("thingdo:{}:{v:?}", t.text()),
                Entry::AppDo(a, d) => format!("appdo:{}:{d:?}", a.name),
                Entry::Transform(t, _) => format!("transform:{}", t.word()),
                Entry::ClipDo(c, d) => format!("clipdo:{}:{d:?}", c.preview),
                Entry::Emoji(e, _, _) => format!("emoji:{e}"),
                Entry::EmojiCopy(e) => format!("emojicopy:{e}"),
                Entry::Port(p) => format!("port:{}", p.port),
                Entry::PortDo(p, d) => format!("portdo:{}:{d:?}", p.port),
                Entry::Container(c) => format!("container:{}", c.name),
                Entry::ContainerDo(c, d) => format!("containerdo:{}:{d:?}", c.name),
                Entry::Snippet(sn, args) => format!("snippet:{}:{args}", sn.name),
                Entry::Line(l) => format!("line:{l}"),
                Entry::Verb(v) => format!("verb:{}", v.title),
                Entry::AppNew(a) => format!("new:{}", a.name),
                Entry::FileDo(p, d) => format!("filedo:{}:{d:?}", p.display()),
                Entry::OpenWith(p, a) => format!("openwith:{}:{}", p.display(), a.name),
                // By its pane: the text is the same for every row (and can be megabytes).
                Entry::SendTo(_, a) => format!("send:{}", a.pane),
                Entry::Back(w) => format!("back:{}", w.title),
                Entry::Stack(n) => format!("stack:{n}"),
                Entry::Selection(t) => format!("selection:{t}"),
                Entry::Quicklink(l, args) => format!("link:{}:{args}", l.name),
                Entry::Failed(why) => format!("failed:{why}"),
                Entry::Agent(p, r) => {
                    format!("agent:{}:{}", p.name, r.map_or("new", |(_, t)| t.as_str()))
                }
                Entry::Dev(r) => format!("dev:{}", r.title()),
                Entry::File(p, _) => format!("file:{}", p.display()),
                Entry::Process(p) => format!("process:{}", p.name),
                Entry::ProcessEnds(p) => format!("processends:{}", p.name),
                Entry::Setting(p) => format!("setting:{}", p.name()),
                Entry::Switch(w) => format!("switch:{}", w.name()),
                Entry::Command(c) => format!("command:{}", c.title()),
                Entry::Clock(a) => format!("clock:{a:?}"),
                Entry::Many(b) => format!("many:{}", b.label(false)),
                Entry::Pane(p, d) => format!("pane:{}:{d:?}", p.id),
            })
            .collect()
    }

    /// Nothing typed: the last things done, the apps used most, then the pinned clips, then
    /// nothing: no wall of every app (2026-12-15 audit gap 10). The Apps chip still lists them
    /// all, most used first.
    #[test]
    fn nothing_typed_lists_what_was_done_and_the_pinned_then_nothing() {
        let mut st = with_apps();
        st.counts.insert("kitty.desktop".into(), 9);
        assert_eq!(names(&st), ["app:kitty"], "the used one, no apps A-Z");
        let mut clips = crate::panels::clipboard::sample_clips(4);
        clips[2].pin = Some(0);
        st.clips = Some(clips);
        st.recents = vec![
            crate::state::Recent::Run {
                line: "make check".into(),
            },
            crate::state::Recent::Clip { id: 3 },
        ];
        let n = names(&st);
        assert_eq!(
            n.len(),
            3,
            "the pinned clip that is a recent one shows once: {n:?}"
        );
        assert_eq!(n[0], "run:make check");
        assert!(n[1].starts_with("clip:"), "{n:?}");
        assert_eq!(n[2], "app:kitty");
        let mut clips = st.clips.take().unwrap();
        clips[0].pin = Some(1);
        st.clips = Some(clips);
        assert_eq!(names(&st).len(), 4);
        // The Apps chip: every app, the most used first.
        st.set_scope(Scope::Apps);
        assert_eq!(names(&st)[0], "app:kitty");
    }

    /// Word starts: "ki" finds kitty, never Blender through a keyword's middle ("tracking").
    #[test]
    fn matching_is_on_word_starts() {
        let mut st = with_apps();
        st.apps.push(app(
            "blender.desktop",
            "Blender",
            "3D modeler",
            "3d;tracking;rendering",
            "blender",
        ));
        query(&mut st, "ki");
        let n = names(&st);
        assert_eq!(n[0], "app:kitty");
        assert!(!n.contains(&"app:Blender".to_string()), "{n:?}");
        // A keyword's start still finds it.
        query(&mut st, "track");
        assert!(names(&st).contains(&"app:Blender".to_string()));
    }

    /// A developer's tool (CMake) and an app the user hid are left out of All; the Apps chip finds
    /// them, and an app's menu shows it again.
    #[test]
    fn tools_and_hidden_apps_are_found_in_apps_only() {
        let mut st = with_apps();
        let mut cmake = app("cmake-gui.desktop", "CMake", "", "", "cmake-gui");
        cmake.categories = "Development;Building;".into();
        st.apps.push(cmake);
        let live = Live::default();
        query(&mut st, "cmake");
        assert!(!names(&st).contains(&"app:CMake".to_string()));
        st.set_scope(Scope::Apps);
        assert_eq!(names(&st)[0], "app:CMake");
        st.set_scope(Scope::All);
        // Hidden from its menu: gone from All, in Apps with "Show in Command".
        let _ = update(&mut st, Message::Query("kitty".into()), &live);
        let _ = update(&mut st, Message::Actions(Some(0)), &live);
        let labels: Vec<String> = entries(&st, &live)
            .iter()
            .map(|e| actions::label(e, &st, &live))
            .collect();
        assert_eq!(labels, ["Open", "Show in folder", "Hide from Command"]);
        let _ = update(&mut st, Message::Launch(2), &live);
        assert!(st.actions().is_none(), "the menu went with it");
        assert!(crate::state::get(|s| s
            .command
            .hidden
            .contains("kitty.desktop")));
        assert!(!names(&st).contains(&"app:kitty".to_string()));
        let _ = scope::choose(&mut st, Scope::Apps, &live);
        assert_eq!(names(&st)[0], "app:kitty");
        let _ = update(&mut st, Message::Actions(Some(0)), &live);
        assert!(
            entries(&st, &live)
                .iter()
                .any(|e| actions::label(e, &st, &live) == "Show in Command")
        );
    }

    #[test]
    fn a_name_prefix_ranks_first() {
        let mut st = with_apps();
        query(&mut st, "fire");
        let n = names(&st);
        // Both start with "fire"; the shorter name is closer to what was typed.
        assert_eq!(n[0], "app:Firefox");
        assert_eq!(n[1], "app:Fire Alarm");
    }

    #[test]
    fn what_was_launched_for_the_same_words_comes_first_and_old_use_fades() {
        let mut st = with_apps();
        // "fire" found Firefox first; Fire Alarm was launched for it last time.
        st.learned.insert("fire".into(), "fire.desktop".into());
        query(&mut st, "fire");
        assert_eq!(names(&st)[0], "app:Fire Alarm");
        // A use halves in a week unused.
        let week = 7 * 24 * 3600;
        assert!((super::faded(8.0, 0, week) - 4.0).abs() < 0.01);
        assert!((super::faded(8.0, 0, 0) - 8.0).abs() < 0.01);
    }

    #[test]
    fn launches_lift_an_app_over_a_slightly_better_match() {
        let mut st = with_apps();
        st.counts.insert("fire.desktop".into(), 20);
        query(&mut st, "fire");
        assert_eq!(names(&st)[0], "app:Fire Alarm");
    }

    #[test]
    fn letters_in_order_find_an_app_by_its_name() {
        let mut st = with_apps();
        query(&mut st, "vsc");
        assert_eq!(names(&st)[0], "app:Visual Studio Code");
    }

    #[test]
    fn generic_names_and_keywords_find_apps() {
        let mut st = with_apps();
        query(&mut st, "browser");
        assert_eq!(names(&st)[0], "app:Firefox");
        query(&mut st, "folders");
        assert_eq!(names(&st)[0], "app:Dolphin");
    }

    #[test]
    fn keywords_need_the_text_as_typed() {
        let mut st = with_apps();
        // Letters scattered through "shell;prompt" are no match for a keyword.
        query(&mut st, "spt");
        assert!(!names(&st).contains(&"app:kitty".to_string()));
    }

    #[test]
    fn a_query_that_finds_nothing_still_offers_the_web() {
        let mut st = with_apps();
        query(&mut st, "zzqqxx");
        assert_eq!(names(&st), ["web:zzqqxx"]);
    }

    #[test]
    fn a_program_on_path_is_offered_unless_an_app_runs_it() {
        let mut st = with_apps();
        st.exe = true;
        query(&mut st, "htop -d 5");
        let n = names(&st);
        assert_eq!(n[n.len() - 2], "run:htop -d 5");
        assert_eq!(n[n.len() - 1], "web:htop -d 5");
        // "kitty" is an app whose program is kitty (by its full path): not offered twice.
        query(&mut st, "kitty");
        let n = names(&st);
        assert_eq!(n[0], "app:kitty");
        assert!(!n.iter().any(|e| e.starts_with("run:")), "{n:?}");
    }

    #[test]
    fn the_always_offered_rows_come_in_the_order_set() {
        use crate::config::Fallback::{Files, Run, Web};
        let mut st = with_apps();
        st.exe = true;
        query(&mut st, "htop");
        let with = |fallbacks: Vec<crate::config::Fallback>| Live {
            command: crate::config::CommandConfig { fallbacks },
            ..Live::default()
        };
        let rows = |live: &Live, st: &State| -> Vec<String> {
            entries(st, live)
                .iter()
                .map(|e| match e {
                    Entry::Run(c) => format!("run:{c}"),
                    Entry::Web(t) => format!("web:{t}"),
                    Entry::Files(t) => format!("files:{t}"),
                    _ => "other".into(),
                })
                .collect()
        };
        assert_eq!(
            rows(&with(vec![Web, Run, Files]), &st),
            ["web:htop", "run:htop", "files:htop"]
        );
        assert!(rows(&with(Vec::new()), &st).is_empty());
        // Enter on the files row: the `/` search for it.
        let live = with(vec![Files]);
        let _ = update(&mut st, Message::Query("notes".into()), &live);
        let i = entries(&st, &live)
            .iter()
            .position(|e| matches!(e, Entry::Files(_)))
            .unwrap();
        let _ = update(&mut st, Message::Launch(i), &live);
        assert_eq!(st.query, "/notes");
    }

    #[test]
    fn alt_and_a_digit_runs_that_row() {
        use crate::panels::Key;
        let mut st = with_apps();
        query(&mut st, "?rust");
        assert!(matches!(
            key(&mut st, Key::Nth(0), &Live::default()),
            Act::Many(_)
        ));
        // A row that is not there: nothing.
        assert!(matches!(
            key(&mut st, Key::Nth(5), &Live::default()),
            Act::None
        ));
    }

    #[test]
    fn results_never_pass_the_limit() {
        let mut st = State {
            apps: (0..30)
                .map(|i| app(&format!("a{i}"), &format!("Tool {i}"), "", "", "x"))
                .collect(),
            exe: true,
            ..State::default()
        };
        query(&mut st, "tool");
        let n = names(&st);
        assert_eq!(n.len(), MAX_RESULTS);
        assert_eq!(n.last().map(String::as_str), Some("web:tool"));
    }

    #[test]
    fn a_clock_row_takes_its_room_from_the_results() {
        let mut st = State {
            apps: (0..30)
                .map(|i| app(&format!("a{i}"), &format!("timer {i}"), "", "", "x"))
                .collect(),
            exe: true,
            ..State::default()
        };
        query(&mut st, "timer 25m");
        assert!(names(&st).len() <= MAX_RESULTS);
    }

    #[test]
    fn a_plain_number_is_no_sum_and_an_accented_emoji_search_is_safe() {
        let mut st = with_apps();
        query(&mut st, "7");
        assert!(!names(&st).iter().any(|n| n.starts_with("calc:")));
        // Cut at a byte inside "é", this panicked the shell.
        query(&mut st, ".café");
        let _ = names(&st);
        query(&mut st, ".日本語");
        let _ = names(&st);
    }

    #[test]
    fn a_bare_sum_is_answered_on_top() {
        let mut st = with_apps();
        query(&mut st, "2+2");
        assert_eq!(names(&st)[0], "calc:4");
        query(&mut st, "(1+2)*3");
        assert_eq!(names(&st)[0], "calc:9");
        // A number that is no sum: no answer row.
        query(&mut st, "2+");
        assert!(!names(&st).iter().any(|e| e.starts_with("calc:")));
    }

    #[test]
    fn prefixes_switch_what_is_searched() {
        let mut st = with_apps();
        query(&mut st, "=2*21");
        assert_eq!(names(&st), ["calc:42"]);
        query(&mut st, "=2*");
        assert!(names(&st).is_empty());
        query(&mut st, "? rust lifetimes ");
        assert_eq!(names(&st), ["web:rust lifetimes"]);
        query(&mut st, "?");
        assert!(names(&st).is_empty());
        query(&mut st, "> make check");
        assert_eq!(names(&st), ["run:make check"]);
        query(&mut st, ">");
        assert!(names(&st).is_empty());
    }

    #[test]
    fn a_timer_stopwatch_or_alarm_is_offered_on_top() {
        use crate::clocks::Ask;
        let mut st = with_apps();
        query(&mut st, "timer 25m");
        assert_eq!(
            names(&st)[0],
            format!("clock:{:?}", Ask::Timer(25 * 60_000))
        );
        query(&mut st, "alarm 7:30");
        assert_eq!(names(&st)[0], format!("clock:{:?}", Ask::Alarm(7, 30)));
        query(&mut st, "stopwatch");
        assert_eq!(names(&st)[0], format!("clock:{:?}", Ask::Stopwatch));
        // Not a request to start one: nothing offered.
        query(&mut st, "timer pause");
        assert!(!names(&st).iter().any(|n| n.starts_with("clock:")));
        query(&mut st, "timer");
        assert!(!names(&st).iter().any(|n| n.starts_with("clock:")));
    }

    #[test]
    fn enter_on_a_timer_starts_it() {
        let mut st = with_apps();
        let _ = update(
            &mut st,
            Message::Query("timer 1h30".into()),
            &Live::default(),
        );
        // The typed command, not the typed text (A18).
        assert!(matches!(
            update(&mut st, Message::Submit, &Live::default()),
            Act::CloseThenDo(crate::api::Command::Clock(crate::clocks::Ask::Timer(ms)))
                if ms == 90 * 60_000
        ));
    }

    #[test]
    fn emoji_words_match_without_their_last_letter() {
        let mut st = State::default();
        query(&mut st, ".smile");
        let n = names(&st);
        assert!(!n.is_empty());
        assert!(n.contains(&"emoji:🙂".to_string()), "{n:?}");
        assert!(n.iter().all(|e| e.starts_with("emoji:")), "{n:?}");
        query(&mut st, ".zzqqxx");
        assert!(names(&st).is_empty());
    }

    #[test]
    fn clipboard_entries_filter_by_their_text() {
        let mut st = State {
            clips: Some(crate::panels::clipboard::sample_clips(30)),
            ..State::default()
        };
        query(&mut st, ":");
        assert_eq!(names(&st).len(), 30, "the whole history, not the best ten");
        query(&mut st, ": EXAMPLE.COM/page/3");
        let n = names(&st);
        assert!(!n.is_empty());
        assert!(n.iter().all(|e| e.contains("example.com/page/3")), "{n:?}");
        query(&mut st, ":nothing like this");
        assert!(names(&st).is_empty());
    }

    fn listed(path: &str, days_old: u64) -> crate::services::search::Listed {
        let p = PathBuf::from(path);
        crate::services::search::Listed {
            name: p.file_name().unwrap().to_string_lossy().to_lowercase(),
            size: 0,
            modified: std::time::SystemTime::now()
                .checked_sub(std::time::Duration::from_secs(days_old * 86_400)),
            path: p,
        }
    }

    #[test]
    fn files_are_ranked_from_one_listing_and_never_empty_between_keys() {
        let typed = |st: &mut State, q: &str| {
            let _ = update(st, Message::Query(q.into()), &Live::default());
        };
        let mut st = State::default();
        let _ = update(&mut st, Message::Query("/wa".into()), &Live::default());
        let list = vec![
            listed("/x/deep/a/b/c/old-wallpaper-backup.png", 400),
            listed("/x/wallpaper.jpg", 400),
            listed("/x/dark-wallpaper.png", 2),
            listed("/x/notes.md", 1),
        ];
        let _ = update(
            &mut st,
            Message::Listed(std::sync::Arc::new(list)),
            &Live::default(),
        );
        typed(&mut st, "/wallpaper");
        let n = names(&st);
        // The whole name first; a word that begins one of the name's words before one inside.
        assert_eq!(n[0], "file:/x/wallpaper.jpg", "{n:?}");
        assert_eq!(n.len(), 3, "{n:?}");
        // Every word must be in the name: a second word narrows.
        typed(&mut st, "/wallpaper dark");
        assert_eq!(names(&st), ["file:/x/dark-wallpaper.png"]);
        typed(&mut st, "/nothing like it");
        assert!(names(&st).is_empty());
    }

    #[test]
    fn snippets_are_found_by_name_or_text_and_fill_in_the_date() {
        let snippet = |name: &str, text: &str| crate::config::Snippet {
            name: name.into(),
            text: crate::placeholders::Template::parse(text).unwrap(),
        };
        let live = Live {
            snippets: vec![
                snippet("addr", "221B Baker Street"),
                snippet(
                    "sig",
                    "Thanks, {argument name=who default=all} \u{2014} {date}",
                ),
                snippet("signoff", "Bye"),
            ],
            ..Live::default()
        };
        let mut st = State {
            query: ";baker".into(),
            ..State::default()
        };
        let found = |st: &State| -> Vec<String> {
            entries(st, &live)
                .iter()
                .filter_map(|e| match e {
                    Entry::Snippet(sn, args) => Some(format!("{}:{args}", sn.name)),
                    _ => None,
                })
                .collect()
        };
        assert_eq!(found(&st), ["addr:"]);
        // Its name, then what it is filled with: that snippet first, the rest by name.
        st.query = ";sig John Smith".into();
        assert_eq!(found(&st), ["sig:John Smith"]);
        st.query = ";SIG".into();
        assert_eq!(found(&st), ["sig:", "signoff:"]);
        // One that takes nothing is no keyword for more words.
        st.query = ";addr x".into();
        assert!(found(&st).is_empty());
    }

    #[test]
    fn a_links_key_puts_it_first_and_its_name_finds_it() {
        let link = |key: &str, name: &str, url: &str| crate::config::Quicklink {
            key: key.into(),
            name: name.into(),
            url: crate::placeholders::Template::parse(url).unwrap(),
        };
        let live = Live {
            quicklinks: vec![
                link("gh", "GitHub", "https://github.com/search?q={query}"),
                link("aw", "Arch Wiki", "https://wiki.archlinux.org"),
            ],
            ..Live::default()
        };
        let mut st = with_apps();
        let names = |st: &State| -> Vec<String> {
            entries(st, &live)
                .iter()
                .map(|e| match e {
                    Entry::Quicklink(l, args) => format!("link:{}:{args}", l.name),
                    Entry::Web(t) => format!("web:{t}"),
                    _ => "other".into(),
                })
                .collect()
        };
        st.query = "gh serde json".into();
        let n = names(&st);
        assert_eq!(n[0], "link:GitHub:serde json");
        assert_eq!(n.last().map(String::as_str), Some("web:gh serde json"));
        st.query = "GH".into();
        assert_eq!(names(&st)[0], "link:GitHub:");
        st.query = "wiki".into();
        assert_eq!(names(&st)[0], "link:Arch Wiki:");
        // A bookmark takes no words: its key and more is no keyword.
        st.query = "aw pacman".into();
        assert!(!names(&st).iter().any(|e| e.starts_with("link:")));
        // `?` stays the web search.
        st.query = "?gh serde".into();
        assert_eq!(names(&st), ["web:gh serde"]);
        // Enter fills the link in with the words, encoded, and opens it.
        st.query = "gh serde json".into();
        match update(&mut st, Message::Submit, &live) {
            Act::Run(_) => {}
            _ => panic!("not filled in"),
        }
        let f = live.quicklinks[0]
            .url
            .expand(&crate::placeholders::Fill {
                clipboard: None,
                selection: None,
                args: "serde json",
                now: chrono::Local::now(),
                url: true,
            })
            .unwrap();
        assert_eq!(f.text, "https://github.com/search?q=serde%20json");
    }

    #[test]
    fn typing_on_after_space_opened_quick_look_keeps_the_space() {
        let mut st = State {
            query: "/wallpaper".into(),
            spaced: Some("/wallpaper".into()),
            ..State::default()
        };
        let _ = update(
            &mut st,
            Message::Query("/wallpaperd".into()),
            &Live::default(),
        );
        assert_eq!(st.query, "/wallpaper d");
    }

    #[test]
    fn settings_pages_and_switches_are_found_by_everyday_words() {
        let mut st = State::default();
        query(&mut st, "wifi");
        let n = names(&st);
        assert!(n.contains(&"switch:Wi-Fi".to_string()), "{n:?}");
        query(&mut st, "w");
        let n = names(&st);
        assert!(
            !n.iter()
                .any(|e| e.starts_with("setting:") || e.starts_with("switch:")),
            "one letter matches too much: {n:?}"
        );
    }

    #[test]
    fn the_first_arrow_press_shows_where_you_are() {
        // Nothing typed: the pinned clips are the rows.
        let pinned = || {
            let mut c = crate::panels::clipboard::sample_clips(3);
            for (i, c) in c.iter_mut().enumerate() {
                c.pin = Some(i);
            }
            State {
                clips: Some(c),
                ..with_apps()
            }
        };
        let mut st = pinned();
        let _ = update(&mut st, Message::Move(1), &Live::default());
        assert_eq!(st.selected, 0, "down: the top");
        let mut st = pinned();
        let _ = update(&mut st, Message::Move(-1), &Live::default());
        assert_eq!(
            st.selected,
            entries(&st, &Live::default()).len() - 1,
            "up: the bottom"
        );
        // Then the arrows move, and wrap around.
        let _ = update(&mut st, Message::Move(1), &Live::default());
        assert_eq!(st.selected, 0);
        let _ = update(&mut st, Message::Move(-1), &Live::default());
        assert_eq!(st.selected, entries(&st, &Live::default()).len() - 1);
    }

    #[test]
    fn opening_reads_nothing_the_first_letter_reads_the_rest_once() {
        let mut st = with_apps();
        let _ = open(&mut st, &[], "", &[], PathBuf::from("/nonexistent"));
        assert!(!st.more_asked, "nothing read as it opens");
        let _ = update(&mut st, Message::Query("=2".into()), &Live::default());
        assert!(!st.more_asked, "a prefix shows neither");
        let _ = update(&mut st, Message::Query("f".into()), &Live::default());
        assert!(st.more_asked, "read at the first letter");
        // Opened again: read again at its first letter (fresh for each opening).
        let _ = open(&mut st, &[], "", &[], PathBuf::from("/nonexistent"));
        assert!(!st.more_asked);
    }

    #[test]
    fn typing_resets_the_selection() {
        let mut st = with_apps();
        st.selected = 3;
        let _ = update(&mut st, Message::Query("fi".into()), &Live::default());
        assert_eq!(st.selected, 0);
        // With text typed, the first press already moves.
        let _ = update(&mut st, Message::Move(1), &Live::default());
        assert_eq!(st.selected, 1);
    }

    #[test]
    fn arrows_on_an_empty_list_do_nothing() {
        let mut st = State {
            query: "?".into(),
            ..State::default()
        };
        let _ = update(&mut st, Message::Move(1), &Live::default());
        assert_eq!(st.selected, 0);
    }

    #[test]
    fn enter_on_a_web_search_opens_it_encoded() {
        let mut st = with_apps();
        let _ = update(
            &mut st,
            Message::Query("?c++ & rust".into()),
            &Live::default(),
        );
        match update(&mut st, Message::Submit, &Live::default()) {
            Act::Many(v) => match v.as_slice() {
                [Act::Dispatch(Action::Open(url)), Act::Close] => {
                    assert_eq!(url, "https://duckduckgo.com/?q=c%2B%2B+%26+rust");
                }
                _ => panic!("not an open and close"),
            },
            _ => panic!("not an open and close"),
        }
    }

    #[test]
    fn enter_on_an_emoji_types_it() {
        let mut st = State::default();
        let _ = update(
            &mut st,
            Message::Query(".slightly smiling".into()),
            &Live::default(),
        );
        match update(&mut st, Message::Submit, &Live::default()) {
            Act::Many(v) => assert!(matches!(
                v.as_slice(),
                [Act::Type(e), Act::Close] if e == "🙂"
            )),
            _ => panic!("not typed"),
        }
    }

    #[test]
    fn enter_with_nothing_found_does_nothing() {
        let mut st = State::default();
        let _ = update(&mut st, Message::Query("?".into()), &Live::default());
        assert!(matches!(
            update(&mut st, Message::Submit, &Live::default()),
            Act::None
        ));
    }

    #[test]
    fn ctrl_k_lists_the_rows_default_then_its_own_actions() {
        let mut st = with_apps();
        st.apps[0].actions = vec![apps::AppAction {
            name: "New Private Window".into(),
            exec: "firefox --private-window".into(),
            icon: String::new(),
        }];
        let live = Live::default();
        let _ = update(&mut st, Message::Query("firefox".into()), &live);
        let found = entries(&st, &live).len();
        let _ = update(&mut st, Message::Actions(Some(0)), &live);
        let labels: Vec<String> = entries(&st, &live)
            .iter()
            .map(|e| actions::label(e, &st, &live))
            .collect();
        assert_eq!(
            labels,
            [
                "Open",
                "New Private Window",
                "Show in folder",
                "Hide from Command"
            ]
        );
        // Typed in the menu, it narrows; the results under it stay as they were.
        let _ = update(&mut st, Message::Query("priv".into()), &live);
        assert_eq!(entries(&st, &live).len(), 1);
        assert_eq!(view::rows(&st, &live).len(), found);
        // Esc: the results again, the query and the row kept.
        assert!(back(&mut st));
        assert_eq!(st.query, "firefox");
    }

    /// A clipboard entry's menu: Copy (Enter's), the pastes it can have, and the stack; one
    /// pasted is `kestrel paste`'s command, and Ctrl+S on its row queues it.
    #[test]
    fn ctrl_k_on_a_clip_lists_its_pastes_and_the_stack() {
        use crate::api::{Command, Paste};
        use crate::panels::Key;
        use crate::paste::Transform;
        let mut st = State {
            clips: Some(crate::panels::clipboard::sample_clips(3)),
            ..State::default()
        };
        let live = Live::default();
        let _ = update(&mut st, Message::Query(":".into()), &live);
        // Entry 1 is text ("Copied text number 1, …").
        let i = entries(&st, &live)
            .iter()
            .position(|e| matches!(e, Entry::Clip(c) if c.entry.id == 1))
            .unwrap();
        let _ = update(&mut st, Message::Actions(Some(i)), &live);
        let labels: Vec<String> = entries(&st, &live)
            .iter()
            .map(|e| actions::label(e, &st, &live))
            .collect();
        assert_eq!(
            labels,
            [
                "Paste",
                "Copy",
                "Paste as plain text",
                "Add to the paste stack",
                "Pin",
                "Delete",
                "Delete all but the pinned"
            ]
        );
        match update(&mut st, Message::Launch(2), &live) {
            Act::Many(v) => assert!(matches!(
                v.as_slice(),
                [
                    Act::Do(Command::Paste(Paste::As(Transform::Plain, Some(1)))),
                    Act::Close
                ]
            )),
            _ => panic!("not pasted"),
        }
        // Ctrl+S on the row: queued (the detail may read its whole text with it).
        let _ = update(&mut st, Message::Query(":".into()), &live);
        st.selected = i;
        let queued = |a: &Act| matches!(a, Act::Do(Command::Paste(Paste::Queue(Some(1)))));
        match key(&mut st, Key::Ctrl('s'), &live) {
            Act::Many(v) => assert!(v.iter().any(queued)),
            a => assert!(queued(&a)),
        }
    }

    /// Opened with the selection: it is the query, and what fits it comes first (a link to
    /// open, its quicklinks filled with it, it copied transformed), its fallbacks last; typed
    /// over, it is a search like any other.
    #[test]
    fn the_selection_opens_with_what_fits_it_first() {
        let link = |key: &str, name: &str, url: &str| crate::config::Quicklink {
            key: key.into(),
            name: name.into(),
            url: crate::placeholders::Template::parse(url).unwrap(),
        };
        let live = Live {
            quicklinks: vec![
                link("gh", "GitHub", "https://github.com/search?q={query}"),
                link("aw", "Arch Wiki", "https://wiki.archlinux.org"),
            ],
            command: crate::config::CommandConfig {
                fallbacks: vec![crate::config::Fallback::Web],
            },
            ..Live::default()
        };
        let mut st = with_apps();
        let _ = with_selection(&mut st, "https://example.org/A".into(), &live);
        let n = names_in(&st, &live);
        assert_eq!(n[0], "thing:https://example.org/A");
        assert!(
            n.contains(&"link:GitHub:https://example.org/A".to_string()),
            "{n:?}"
        );
        assert!(
            !n.contains(&"link:Arch Wiki:https://example.org/A".to_string()),
            "{n:?}"
        );
        assert!(!n.iter().any(|e| e.starts_with("transform:")), "{n:?}");
        assert_eq!(
            n.last().map(String::as_str),
            Some("web:https://example.org/A")
        );
        // A JSON selection, several lines: the query is one line, the copy pretty.
        let _ = with_selection(&mut st, "{\"a\": [1,\n 2]}".into(), &live);
        assert_eq!(st.query, "{\"a\": [1, 2]}");
        let n = names_in(&st, &live);
        assert_eq!(n[1], "transform:json", "{n:?}");
        match update(&mut st, Message::Launch(1), &live) {
            Act::Many(v) => assert!(matches!(v.as_slice(), [Act::Run(_), Act::Close])),
            _ => panic!("not copied"),
        }
        // Typed over: a search like any other.
        let _ = update(&mut st, Message::Query("fire".into()), &live);
        assert!(
            !names_in(&st, &live)
                .iter()
                .any(|n| n.starts_with("transform:"))
        );
        // Each opening starts without it.
        let _ = open(&mut st, &[], "", &[], PathBuf::from("/nonexistent"));
        assert!(st.selection.is_none());
    }

    #[test]
    fn ctrl_k_on_a_plain_row_offers_what_enter_does() {
        let mut st = with_apps();
        let live = Live::default();
        let _ = update(&mut st, Message::Query("?rust".into()), &live);
        let _ = update(&mut st, Message::Actions(None), &live);
        assert_eq!(entries(&st, &live).len(), 1);
        match update(&mut st, Message::Launch(0), &live) {
            Act::Many(v) => assert!(matches!(
                v.as_slice(),
                [Act::Dispatch(Action::Open(_)), Act::Close]
            )),
            _ => panic!("not opened"),
        }
        assert!(st.actions().is_none(), "the menu went with it");
    }

    #[test]
    fn tab_moves_between_the_chips_and_in_the_menu_along_its_rows() {
        use crate::panels::Key;
        let mut st = with_apps();
        let live = Live::default();
        let _ = update(&mut st, Message::Query("fire".into()), &live);
        let _ = key(&mut st, Key::Tab, &live);
        assert_eq!(scope::current(&st), Scope::Apps);
        assert_eq!(st.query, "fire");
        assert!(
            entries(&st, &live)
                .iter()
                .all(|e| matches!(e, Entry::App(_) | Entry::AppAction(..)))
        );
        let _ = key(&mut st, Key::BackTab, &live);
        assert_eq!(scope::current(&st), Scope::All);
        // Typed, the prefix picks its chip.
        let _ = update(&mut st, Message::Query(":fire".into()), &live);
        assert_eq!(scope::current(&st), Scope::Clipboard);
        // In the menu, Tab moves along its rows.
        let _ = update(&mut st, Message::Query("fire".into()), &live);
        let _ = update(&mut st, Message::Actions(Some(0)), &live);
        let _ = key(&mut st, Key::Tab, &live);
        assert_eq!(scope::current(&st), Scope::All);
        // Esc: the menu, then the scope, then nothing (the surface closes).
        assert!(back(&mut st));
        let _ = key(&mut st, Key::Tab, &live);
        assert!(back(&mut st));
        assert!(!back(&mut st));
    }

    /// Enter on an app with windows goes to its most recently used one; Ctrl+Enter (its menu's
    /// "New window") starts another; with none, Enter starts it (U2).
    #[test]
    fn enter_goes_to_an_open_app_and_ctrl_enter_starts_another() {
        use crate::panels::Key;
        let mut st = with_apps();
        let win = |address: &str, focus: i32| crate::services::hyprland::Window {
            address: address.into(),
            class: "firefox".into(),
            focus,
            ..Default::default()
        };
        let live = Live {
            windows: vec![win("0xa", 3), win("0xb", 1)],
            ..Live::default()
        };
        let _ = update(&mut st, Message::Query("firefox".into()), &live);
        assert!(matches!(
            update(&mut st, Message::Submit, &live),
            Act::CloseThen(Action::FocusWindow(a)) if a == "0xb"
        ));
        let _ = update(&mut st, Message::Query("firefox".into()), &live);
        let started =
            |a: &Act| matches!(a, Act::Dispatch(Action::Exec(l)) if l.starts_with("firefox"));
        match key(&mut st, Key::CtrlEnter, &live) {
            Act::Many(v) => assert!(v.iter().any(started), "a new one started"),
            a => assert!(started(&a)),
        }
        let _ = update(&mut st, Message::Query("firefox".into()), &Live::default());
        match update(&mut st, Message::Submit, &Live::default()) {
            Act::Many(v) => assert!(v.iter().any(started)),
            a => assert!(started(&a)),
        }
    }

    /// Every prefix picks its scope, a chip's or one with no chip (the user's typed shortcuts kept);
    /// Tab steps the eight chips and All only.
    #[test]
    fn every_prefix_is_a_scope() {
        for s in Scope::every() {
            if let Some(c) = s.prefix() {
                assert_eq!(scope::mode(Scope::All, &format!("{c}x")), (s, "x"));
            }
        }
        let mut st = with_apps();
        query(&mut st, "=6*7");
        assert_eq!(scope::current(&st), Scope::Calculator);
        assert_eq!(names(&st), ["calc:42"]);
        // All answers it without the prefix.
        query(&mut st, "6*7");
        assert_eq!(names(&st)[0], "calc:42");
        let live = Live::default();
        let mut seen = Vec::new();
        for _ in 0..Scope::CHIPS.len() {
            let _ = scope::step(&mut st, 1, &live);
            seen.push(scope::current(&st));
        }
        assert_eq!(seen.len(), 9);
        assert!(seen.iter().all(|s| Scope::CHIPS.contains(s)), "{seen:?}");
        // The words the three had still open Running.
        for w in ["processes", "ports", "containers", "running"] {
            assert_eq!(Scope::named(w), Some(Scope::Running), "{w}");
        }
    }

    /// A panel of its own (the shortcuts) is one of its scopes: chosen from the results, it
    /// shows here, what was typed to find it gone, never closed and opened again.
    #[test]
    fn its_own_scopes_open_in_place() {
        let mut st = with_apps();
        let live = Live::default();
        query(&mut st, "shortcuts");
        let i = entries(&st, &live)
            .iter()
            .position(|e| matches!(e, Entry::Command(Command::Open(_))))
            .expect("the shortcuts are found");
        let a = update(&mut st, Message::Launch(i), &live);
        assert_eq!(scope::current(&st), Scope::Shortcuts);
        assert!(st.query.is_empty());
        assert!(!matches!(a, Act::Close | Act::CloseThenDo(_)));
    }

    /// Running: the ports, the containers and the processes, in that order, under `!`.
    #[test]
    fn running_holds_ports_containers_and_processes() {
        let mut st = State {
            ports: Some(vec![crate::services::ports::Port {
                port: 5173,
                exposed: false,
                pid: Some(7),
                program: "node".into(),
                connections: 0,
            }]),
            containers: Some(Ok(vec![crate::services::containers::Container {
                id: "c1".into(),
                name: "db".into(),
                image: "postgres:16".into(),
                state: "running".into(),
                status: "Up".into(),
                ports: vec![5432],
            }])),
            machine: Some(crate::services::system::Detail {
                cores: vec![10],
                procs: vec![crate::services::system::Proc {
                    pid: 42,
                    name: "node".into(),
                    cpu: 1.0,
                    rss: 1024,
                    own: true,
                }],
                ..Default::default()
            }),
            ..State::default()
        };
        query(&mut st, "!");
        assert_eq!(scope::current(&st), Scope::Running);
        assert_eq!(names(&st), ["port:5173", "container:db", "process:node"]);
        query(&mut st, "!node");
        assert_eq!(names(&st), ["port:5173", "process:node"]);
    }

    /// The query is read as a thing: a colour and a port at once (the text tells), a place in
    /// a file once found on the disk (`Message::Plumbed`, for this very query); Enter does its
    /// default, Ctrl+K lists the rest.
    #[test]
    fn what_the_query_is_comes_first() {
        let mut st = with_apps();
        let live = Live::default();
        query(&mut st, "#4c8df6");
        assert_eq!(names(&st)[0], "thing:#4c8df6");
        let _ = update(&mut st, Message::Query("localhost:5173".into()), &live);
        assert_eq!(names(&st)[0], "thing:localhost:5173");
        let _ = update(&mut st, Message::Actions(Some(0)), &live);
        let labels: Vec<String> = entries(&st, &live)
            .iter()
            .map(|e| actions::label(e, &st, &live))
            .collect();
        assert_eq!(
            labels,
            ["Open localhost:5173", "Copy address", "Show in Running"]
        );
        // "Show in Running": the scope, narrowed to it.
        let _ = update(&mut st, Message::Launch(2), &live);
        assert_eq!(scope::current(&st), Scope::Running);
        assert_eq!(scope::typed(&st), "5173");
        // A place: shown once settled for this query, never for another.
        st.set_scope(Scope::All);
        let _ = update(&mut st, Message::Query("src/main.rs:42".into()), &live);
        assert!(!names(&st).iter().any(|n| n.starts_with("thing:")));
        let found = plumb::Thing::Place {
            text: "src/main.rs:42".into(),
            path: PathBuf::from("/p/kestrel/src/main.rs"),
            line: Some(42),
            col: None,
            found: true,
        };
        let _ = update(
            &mut st,
            Message::Plumbed("src/main.rs:4".into(), vec![found.clone()]),
            &live,
        );
        assert!(!names(&st).iter().any(|n| n.starts_with("thing:")));
        let _ = update(
            &mut st,
            Message::Plumbed("src/main.rs:42".into(), vec![found]),
            &live,
        );
        assert_eq!(names(&st)[0], "thing:src/main.rs:42");
        let live = Live {
            editor: Some("nvim".into()),
            ..Live::default()
        };
        assert_eq!(
            actions::label(&entries(&st, &live)[0], &st, &live),
            "Open in nvim at line 42"
        );
    }

    #[test]
    fn urls_encode_everything_but_the_safe_letters() {
        assert_eq!(encode("a b"), "a+b");
        assert_eq!(encode("Az09-_.~"), "Az09-_.~");
        assert_eq!(encode("é/?"), "%C3%A9%2F%3F");
    }
}

#[cfg(test)]
mod path_tests {
    use super::{pasted, pasted_target as pasted_path};
    use crate::services::open::percent_decode;

    #[test]
    fn pasted_paths_open() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(
            pasted_path("/tmp").as_deref(),
            Some(std::path::Path::new("/tmp"))
        );
        assert_eq!(
            pasted_path("'/tmp'").as_deref(),
            Some(std::path::Path::new("/tmp"))
        );
        assert_eq!(
            pasted_path("file:///tmp").as_deref(),
            Some(std::path::Path::new("/tmp"))
        );
        assert_eq!(pasted_path("~").unwrap(), std::path::PathBuf::from(&home));
        assert!(pasted(pasted_path("/no/such/thing/here").unwrap()).is_none());
        assert_eq!(
            pasted(std::path::PathBuf::from("/tmp")),
            Some((std::path::PathBuf::from("/tmp"), true))
        );
        assert!(pasted_path("firefox").is_none());
        assert_eq!(percent_decode("/a%20b/c%25"), "/a b/c%");
    }
}
