//! The file picker: what an app gets when it asks to open or save a file (through the desktop
//! portal, `services::filechooser`). Modelled on the macOS open and save panels and GTK 4's
//! chooser:
//! - a header with the title; saving, the name under it (the name without its extension
//!   selected, so typing keeps the `.pdf`; a path typed there saves there);
//! - back, forward and the path as crumbs; a click on the path bar (or Ctrl+L) makes it a field
//!   to type a path in, as Files, Explorer and every browser do (Tab completes, Enter goes;
//!   `/` or `~` typed in the search moves there too, as GTK's chooser does), and the search
//!   (this folder, then the folders below on the same drive);
//! - places in a sidebar in named groups (Places, Pinned, Locations, as Finder names its
//!   sidebar's), the folder as a list with Name / Size / Modified columns (a click on
//!   a column sorts by it, again reverses it; remembered per folder, Downloads newest first),
//!   kept up to date while it shows (files appearing, going);
//! - at the bottom, the one dialog foot: New folder, Hidden files, a line that says what is
//!   wrong or about to happen (a file about to be replaced, a folder that could not be made),
//!   the app's own choices, and its file types as one menu (a browser's three "Webpage" types
//!   ran off the panel as chips); then Cancel and the confirm button at the trailing end. The
//!   type chosen goes back to the app, and saving, it changes the name's extension to match
//!   (as macOS does).
//!
//! Click selects, a second click (or Enter) opens a folder or chooses the file; Alt+Left,
//! Alt+Right and Alt+Up go back, forward and up. Esc backs out one step (a menu, a new
//! folder's name, Quick Look, a search, a Replace asked) and only then cancels.
//! Ctrl+D moves the selection to the Trash (the shell's chord for a row's destructive action;
//! Ctrl+Z, or the foot's Undo, puts the last batch back where it was, then the one before:
//! the shell's one undo, `app::undo`);
//! Delete stays with the search field. Row chords act only while the list has the keyboard
//! (`keyboard_on_list`). Ctrl+K with nothing selected, or a right click on the path bar, is
//! the folder shown's menu (Pin to sidebar, Copy path): a search's folder, a typed path's
//! nearest one.
//! Space shows the selected file in Quick Look (`super::quicklook`) in the list's place, once
//! the list has the keyboard (an arrow or a click since the last letter typed: until then
//! Space types in the search, as in Finder); Space or Esc takes it away, the arrows move on.

mod folder;
mod places;
mod update;
mod view;

pub use update::{key, update};
pub use view::core_view;
pub use view::day;

use crate::services::filechooser::{self, Answer, Chosen, Request};
use crate::theme::{Height, Space};
use crate::ui::{self, Icon};
use kestrel_runtime::Task;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use folder::*;
use places::{Place, Places, Sidebar};
use view::{folder_name, kind_icon, pretty};

/// The sheet's width (`Width::Dialog`): the places, the list and the preview side by side.
pub const WIDTH: f32 = crate::theme::tok::PANEL_DIALOG;
/// The places' column and the preview's; the list takes what is between (the rules counted).
const SIDEBAR: f32 = 208.0;
const PANE_W: f32 = 320.0;
const LIST_W: f32 = WIDTH - SIDEBAR - PANE_W - 2.0 * crate::theme::tok::HAIR;
/// A row of the list (the regular density), a search group's heading, the columns' heads.
const ROW_H: f32 = Height::Row.px();
const HEAD_H: f32 = Height::Control.px();
const COLUMNS_H: f32 = Height::Control.px();
/// Rows the list shows at once, and its height: the sheet keeps one size, as Command's.
const ROWS: usize = 13;
const LIST_H: f32 = ROWS as f32 * ROW_H;
/// Under the line typed in: the columns' heads and the list (the places and the preview as
/// tall).
const BODY_H: f32 = COLUMNS_H + LIST_H;
/// Quick Look's card (Space): the list's and the preview's place together.
const LOOK_W: f32 = LIST_W + crate::theme::tok::HAIR + PANE_W;
const LOOK_H: f32 = BODY_H;
/// The preview's column inside its padding, and its picture's box.
const PANE_IN: f32 = PANE_W - 2.0 * Space::Section.px();
const PANE_PIC_H: f32 = 200.0;
/// A row's size and date columns.
const SIZE_W: f32 = 84.0;
const DATE_W: f32 = 132.0;
/// A row's lead: its picture or its kind's glyph in a well, a small control's square.
const LEAD: f32 = Height::Small.px();

#[derive(Clone, Debug)]
pub struct Item {
    path: PathBuf,
    name: String,
    /// The name in lower case (what typing and the file types match, made once).
    low: String,
    /// Where a search found it (`folder::find`), for its group's heading.
    group: Group,
    dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    /// Where it is, for results from elsewhere (a search, recent files): "Pictures/Roll".
    rel: Option<String>,
    /// Its type by its name (shared MIME database; read once, no file opened), for the app's
    /// file-type filters.
    mime: Option<String>,
}

/// Where a search's result was found: in the folder shown, among the files used lately, or
/// anywhere in home (`folder::find`), in that order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Group {
    #[default]
    Here,
    Recent,
    Home,
}

/// What the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    /// The current folder.
    #[default]
    Folder,
    /// A typed or pasted path: what is in its folder that starts like it.
    Path,
    /// Typed words: this folder's matches, then recent files', then home's (`folder::find`).
    Search,
    /// Files opened lately (the desktop's recent-files list).
    Recent,
}

/// What the list is sorted by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum By {
    #[default]
    Name,
    Size,
    Modified,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Sort {
    by: By,
    /// Z to A, largest first, newest first.
    desc: bool,
}

impl Sort {
    fn key(self) -> String {
        let by = match self.by {
            By::Name => "name",
            By::Size => "size",
            By::Modified => "modified",
        };
        if self.desc {
            format!("{by}-desc")
        } else {
            by.to_string()
        }
    }

    fn parse(k: &str) -> Option<Self> {
        let (by, desc) = match k.strip_suffix("-desc") {
            Some(b) => (b, true),
            None => (k, false),
        };
        let by = match by {
            "name" => By::Name,
            "size" => By::Size,
            "modified" => By::Modified,
            _ => return None,
        };
        Some(Self { by, desc })
    }
}

/// How `dir` is sorted: as it was last sorted, else Downloads newest first (what was just
/// downloaded is what is usually wanted), everything else by name.
fn sort_for(dir: &Path) -> Sort {
    let key = dir.to_string_lossy().into_owned();
    if let Some(s) = crate::state::get(|s| s.files.sort.get(&key).cloned())
        .as_deref()
        .and_then(Sort::parse)
    {
        return s;
    }
    if dir == home().join("Downloads") {
        Sort {
            by: By::Modified,
            desc: true,
        }
    } else {
        Sort::default()
    }
}

#[derive(Default)]
pub struct State {
    pub req: Option<Request>,
    dir: PathBuf,
    /// The current folder's contents, and which folder they are of (going to another, the
    /// old one's stay until its read is in: `listing_of` tells them apart).
    listing: Vec<Item>,
    listing_of: PathBuf,
    /// What the list shows (the listing, completions, search results or recent files). Set
    /// only through `folder::set_items`, which keeps `visible` with it.
    items: Vec<Item>,
    /// Of `items`, those the app's file type lets through, in order: worked out when the items
    /// or the type change, not at every key, scroll and redraw (15-20 ms an event on a big
    /// folder with a browser's filters).
    visible: Vec<usize>,
    /// What a search looks through besides the folder: the home folder's files (the shell's one
    /// listing, `services::search::home_listing`) and the files used lately, read as the
    /// request opens. Typing ranks them in memory: nothing walks the disk per key.
    home: Option<std::sync::Arc<Vec<crate::services::search::Listed>>>,
    recent_pool: Vec<Item>,
    mode: Mode,
    sort: Sort,
    hidden: bool,
    /// Folders visited before / after (Back, Forward).
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// Its back stack: the list, and what is shown over it (the path bar being typed in, Quick
    /// Look, a new folder's name, a renaming, Replace asked, a menu), newest last. Esc pops it
    /// (`back`), as macOS's panels back out of the newest thing first.
    nav: crate::ui::nav::Stack<Route>,
    query: String,
    selected: Option<usize>,
    /// Several chosen (when the app allows more than one): of the list shown, as GTK's and
    /// macOS's pickers keep it (a click picks one, Ctrl adds or takes one away, Shift a run);
    /// a new list (another folder, a search, the filter) starts with none.
    picked: Vec<PathBuf>,
    /// Where a Shift-click's run starts (the last plain or Ctrl click).
    anchor: Option<PathBuf>,
    /// Where the list is scrolled, in pixels.
    pos: f32,
    /// The selected item's preview beside the list (Quick Look's card at the pane's size; Space
    /// shows the big one, `Route::Look`).
    pane: super::quicklook::Look,
    /// Saving: the name typed.
    name: String,
    /// The app's file type filter in use.
    filter: usize,
    /// The last click (row, when), to tell a double click.
    click: Option<(PathBuf, Instant)>,
    /// The sidebar's places (`view::places`), read once when a request begins: the view drew
    /// them from disk (bookmark files, every folder and drive checked) at every redraw, each
    /// key typed into the path included.
    places: Places,
    /// Why some or all of the places could not be read (`places::Sidebar::why`): said under
    /// them until a read that worked.
    places_why: Option<String>,
    /// The newest folder read asked for (`folder::load`): an older read that comes in later
    /// is dropped.
    reading: u64,
    /// A request begun and waiting for its folder to be read: where the picker opens then,
    /// complete on its first frame.
    waiting: Option<(kestrel_runtime::OutputId, kestrel_runtime::Rectangle)>,
    /// A folder just made: selected once the folder is read again.
    select: Option<PathBuf>,
    /// The list has the keyboard (an arrow or a click since the last letter typed): Space
    /// shows the selection in Quick Look instead of typing.
    list_keys: bool,
    /// The answer to each of the app's choices, in their order (an option's id; a check box:
    /// "true" / "false").
    answers: Vec<String>,
    /// What went wrong just now (a folder that could not be made), said in the foot until the
    /// next thing is done.
    problem: Option<String>,
    /// Why the folder shown could not be read (no permission, gone).
    unreadable: Option<String>,
    /// A typed path's completions as last read: the whole path they were read for, what is
    /// there, and why its folder can't be read (if it can't). The view reads these, never the
    /// disk.
    typed: Option<(String, Probe, Option<String>)>,
    /// What was just done, said in the foot (moved to the trash, renamed, ejected).
    notice: Option<String>,
    /// The foot's notice that says what was just moved to the Trash: while it is the one
    /// shown, Undo stands beside it (the shell's one undo, `app::undo`, keeps the batch).
    trash_notice: Option<String>,
}

/// A level of the picker: its list, or what is shown over it.
#[derive(Clone, Debug, Default, PartialEq)]
enum Route {
    #[default]
    List,
    /// The path bar is a field being typed in (a click on it, Ctrl+L, or `/` or `~` typed in
    /// the search); `query` holds its text.
    Path,
    /// Quick Look on the selected item.
    Look(super::quicklook::Look),
    /// A new folder being named.
    NewFolder(String),
    /// A file or folder being renamed in its row: which, and the name typed.
    Rename(PathBuf, String),
    /// Saving over this existing file was asked for once; the next Save replaces it.
    Replace(PathBuf),
    /// A menu over the foot (the file types, one of the app's choices) or a right-click menu.
    Menu(Menu),
}

impl State {
    /// `r` shown over the list, in place of one of its kind.
    fn open(&mut self, r: Route) {
        let kind = std::mem::discriminant(&r);
        self.nav.remove(|x| std::mem::discriminant(x) == kind);
        self.nav.go(r);
    }

    /// The level `f` picks put away, wherever it stands; what it held.
    fn shut(&mut self, f: impl Fn(&Route) -> bool) -> Option<Route> {
        self.nav.remove(f)
    }

    /// Whether the path bar is a field being typed in.
    fn editing_path(&self) -> bool {
        self.nav.iter().any(|r| *r == Route::Path)
    }

    /// Quick Look, when it shows.
    fn look(&self) -> Option<&super::quicklook::Look> {
        self.nav.iter().rev().find_map(|r| match r {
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
        self.shut(|r| matches!(r, Route::Look(_)));
    }

    /// The new folder's name being typed.
    fn new_folder(&self) -> Option<&str> {
        self.nav.iter().rev().find_map(|r| match r {
            Route::NewFolder(n) => Some(n.as_str()),
            _ => None,
        })
    }

    /// What is being renamed, and the name typed.
    fn renaming(&self) -> Option<(&Path, &str)> {
        self.nav.iter().rev().find_map(|r| match r {
            Route::Rename(p, n) => Some((p.as_path(), n.as_str())),
            _ => None,
        })
    }

    /// The file Save was asked once to replace.
    fn replace(&self) -> Option<&Path> {
        self.nav.iter().rev().find_map(|r| match r {
            Route::Replace(p) => Some(p.as_path()),
            _ => None,
        })
    }

    /// The menu open.
    fn menu(&self) -> Option<&Menu> {
        self.nav.iter().rev().find_map(|r| match r {
            Route::Menu(m) => Some(m),
            _ => None,
        })
    }
}

/// Whether a field or a question holds the keyboard: a name being typed (renaming, a new
/// folder), the path bar or a typed path, Replace asked, a menu open.
fn held(st: &State) -> bool {
    st.renaming().is_some()
        || st.new_folder().is_some()
        || st.editing_path()
        || st.mode == Mode::Path
        || st.replace().is_some()
        || st.menu().is_some()
}

/// Whether the list has the keyboard: an arrow or a click reached it since the last letter
/// typed, and no field or question holds it (`held`). Every chord on a row (Ctrl+D, Ctrl+K,
/// F2) asks this and nothing else, so one typed while a name is being written or Replace asks
/// does nothing (Ctrl+D trashed the selection while a folder was being renamed); a chord on no
/// one row (Ctrl+A, Ctrl+Z) asks only that nothing else holds the keyboard.
pub(super) fn keyboard_on_list(st: &State) -> bool {
    st.list_keys && !held(st)
}

/// A menu over the foot or a right-click menu: which, the row the keyboard is on, and for a
/// right-click menu what it was on.
#[derive(Clone, Debug, PartialEq)]
struct Menu {
    which: Which,
    at: usize,
    context: Option<Context>,
}

/// What a foot menu chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// The app's file types.
    Type,
    /// One of the app's choices (its index).
    Choice(usize),
    /// A right-click menu (`Menu::context`).
    Context,
}

/// What a right-click (or the Menu key) was on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A file or folder in the list.
    Item(PathBuf),
    /// A place in the sidebar.
    Place(Place),
    /// The folder shown (a typed path's nearest one, a search's): Ctrl+K with nothing
    /// selected, or a right click on the path bar.
    Folder(PathBuf),
}

/// What a right-click menu offers.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Do {
    Open,
    Rename,
    Trash,
    CopyPath,
    Pin,
    Unpin,
    Mount,
    Eject,
}

/// A right-click menu: on what, and where its card sits (in the panel).
#[derive(Clone, Debug, PartialEq)]
struct Context {
    target: Target,
    x: f32,
    y: f32,
}

/// One line of the list: a search group's heading (its group and how many it holds), or a row
/// (its place among those shown, `State::visible`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Line {
    Head(Group, usize),
    Row(usize),
}

impl Line {
    pub(super) fn height(self) -> f32 {
        match self {
            Line::Head(..) => HEAD_H,
            Line::Row(_) => ROW_H,
        }
    }
}

/// The list's lines: the rows shown, under their group's heading while a search shows
/// (here, used lately, home).
pub(super) fn lines(st: &State) -> Vec<Line> {
    let mut v = Vec::with_capacity(st.visible.len() + 3);
    let search = st.mode == Mode::Search;
    let mut group = None;
    for (n, &i) in st.visible.iter().enumerate() {
        if search {
            let g = st.items[i].group;
            if group != Some(g) {
                let count = st.visible[n..]
                    .iter()
                    .take_while(|&&j| st.items[j].group == g)
                    .count();
                v.push(Line::Head(g, count));
                group = Some(g);
            }
        }
        v.push(Line::Row(n));
    }
    v
}

/// Where the list's content starts in it: under a new folder's row while one is named.
fn list_top(st: &State) -> f32 {
    if st.new_folder().is_some() {
        ROW_H
    } else {
        0.0
    }
}

/// Where row `p` (of those shown) starts in the list's content, its headings counted.
pub(super) fn line_y(st: &State, p: usize) -> f32 {
    let mut y = list_top(st);
    for l in lines(st) {
        if l == Line::Row(p) {
            return y;
        }
        y += l.height();
    }
    y
}

/// The list's content's height.
pub(super) fn content_h(st: &State) -> f32 {
    list_top(st) + lines(st).iter().map(|l| l.height()).sum::<f32>()
}

/// Where row `p` of those shown sits from the top of the body (under the line typed in), the
/// scroll counted: where its menu opens.
fn row_y(st: &State, p: usize) -> f32 {
    COLUMNS_H + line_y(st, p) - st.pos
}

/// Where a row's menu opens across (from the body's left): over the names, past the places
/// and the row's lead. The folder shown's menu: under the line, at its start.
const CONTEXT_X: f32 = SIDEBAR + 2.0 * Height::Control.px();
const PATH_X: f32 = Space::Inset.px();

#[derive(Clone, Debug)]
pub enum Message {
    /// Thumbnails made in the background are ready.
    Pictures,
    Go(PathBuf),
    Up,
    Query(String),
    Name(String),
    /// A row clicked: its file, and the modifiers held as it was (`kestrel_runtime::modifiers`,
    /// read at the press: Ctrl adds or takes away, Shift picks a run).
    Click(PathBuf, kestrel_runtime::keyboard::Modifiers),
    Accept,
    Cancel,
    Scroll(f32),
    Filter(usize),
    Back,
    Forward,
    Hidden,
    /// Sort by this column (the one in use: the other way round).
    SortBy(By),
    Recent,
    /// What a search looks through besides the folder, read as the request opened: the home
    /// folder's files and the files used lately.
    Pools(
        Option<std::sync::Arc<Vec<crate::services::search::Listed>>>,
        Result<Vec<Item>, String>,
    ),
    NewFolder,
    FolderName(String),
    CreateFolder,
    /// A new folder was made: read the folder again, it selected.
    FolderMade(PathBuf),
    /// A new folder could not be made: (its name, why).
    FolderFailed(String, String),
    /// A folder's items, read off the UI thread for the read numbered so (`State::reading`).
    Listed(u64, Read),
    /// A request's first folder, its places and its items, read off the UI thread.
    Began(u64, PathBuf, Sidebar, Read),
    /// Something in the folder shown changed on disk: read again, nothing else moves.
    Changed,
    /// The folder read again for `Changed`, for the read numbered so.
    Refreshed(u64, Read),
    /// The path bar becomes a field, the folder's path in it, selected (a click on it,
    /// Ctrl+L).
    EditPath,
    /// Open or close a foot menu.
    Menu(Which),
    /// The menu open: choose its row.
    MenuPick(usize),
    /// Close the menu (a click beside it).
    MenuAway,
    /// The places read again, and what went wrong on the way (pinning, unpinning).
    Placed(Option<String>, Sidebar),
    /// A drive came or went: the places read again.
    Drives,
    /// A place clicked: its folder, or a drive mounted first.
    Place(Place),
    /// A drive mounted (where), or why not.
    Mounted(Result<PathBuf, String>),
    /// A drive let go, or why not.
    Ejected(Result<String, String>),
    /// A right-click (or the Menu key) on something, its menu's card at (x, y) in the places
    /// and list part.
    ContextOn(Target, f32, f32),
    /// One of a menu's actions done straight away (a drive's eject button).
    ContextPick(Target, Do),
    /// Renaming: the name typed.
    RenameText(String),
    /// Renamed to (or why not).
    Renamed(Result<PathBuf, String>),
    /// Thrown away (or why not).
    Trashed(Result<Vec<crate::services::trash::Trashed>, String>),
    /// The last thing done put back (the foot's Undo, Ctrl+Z): the shell's one undo.
    Undo,
    /// What is at the path the confirm button was pressed for, looked at off the UI thread
    /// (`update::accept`).
    Checked(PathBuf, update::At),
    /// The preview beside the list is ready (`State::pane`).
    Paned(std::sync::Arc<super::quicklook::Preview>),
    /// One of the app's check boxes turned on or off (its index).
    Check(usize),
    /// A typed path's completions, for that text.
    Completed(String, Completed),
    /// Files opened lately, read for the folder read numbered so.
    RecentRead(u64, Result<Vec<Item>, String>),
    /// Space: Quick Look on the selection, or away again.
    Look,
    /// Ctrl+D once the list has the keyboard: the selection (or all picked) to the Trash
    /// (Ctrl+Z puts it back).
    TrashSelected,
    /// A Quick Look preview is ready.
    Looked(std::sync::Arc<super::quicklook::Preview>),
}

type Act = super::action::Action<Message>;

/// A folder read: its items, or why it could not be read.
pub type Read = Result<Vec<Item>, String>;

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// A new request: start where the app asked, else where that app last used the picker, else
/// home. Its
/// folder and places are read off the UI thread; the picker opens under `at` (if anywhere)
/// once they are in (`Message::Began`), so it shows complete on its first frame.
pub fn begin(
    st: &mut State,
    req: Request,
    at: Option<(kestrel_runtime::OutputId, kestrel_runtime::Rectangle)>,
) -> Act {
    // One at a time: an earlier request still open is cancelled.
    if let Some(old) = st.req.take() {
        filechooser::answer(old.id, Answer::Cancel);
    }
    let start = req.folder.clone().or_else(|| last_folder(&req.app));
    // Hidden files as they were last left.
    st.hidden = crate::state::get(|s| s.files.hidden);
    take(st, req);
    st.waiting = at;
    st.reading += 1;
    let (token, hidden) = (st.reading, st.hidden);
    // What typing searches besides the folder, read beside it (the list never waits for them).
    let pools = Task::perform(
        async {
            let home = super::blocking("Listing the home folder's files", || {
                crate::services::search::home_listing(super::command::HOME_FRESH)
            });
            let recent = super::blocking("Reading the files used lately", recent);
            let (home, recent) = futures::join!(home, recent);
            (home.ok().flatten(), recent)
        },
        |(home, recent)| Message::Pools(home, recent),
    );
    Act::Run(pools).and(Act::Run(Task::perform(
        async move {
            // The folder and the places but the drives: udisks (a system bus connection, a
            // 25 s timeout) held the picker back; the drives are read once it is open.
            let read = tokio::task::spawn_blocking(move || {
                let start = start.filter(|p| p.is_dir()).unwrap_or_else(home);
                let items = read(&start, hidden, sort_for(&start));
                (start, items)
            });
            let read = read.await;
            // The read failing is said in the list's place (it showed home, empty).
            let (start, items) = read.unwrap_or_else(|e| {
                log::error!("file picker: the folder's read failed: {e}");
                (
                    home(),
                    Err(format!("The folder's read failed inside kestrel ({e})")),
                )
            });
            let places = places::load_from(Ok(Vec::new())).await;
            (start, places, items)
        },
        move |(dir, places, items)| Message::Began(token, dir, places, items),
    )))
}

/// `req` is the picker's now: its name, file type and choices as the app set them, nothing
/// left of the one before.
fn take(st: &mut State, req: Request) {
    st.name = req.name.clone();
    // The app's chosen filter first (its `current_filter`), else its first.
    st.filter = req.current.unwrap_or(0);
    // Each of its choices as it set it, else its first option (a check box: off).
    st.answers = req
        .choices
        .iter()
        .map(|c| {
            if !c.initial.is_empty() {
                c.initial.clone()
            } else {
                c.options
                    .first()
                    .map_or_else(|| "false".to_string(), |(id, _)| id.clone())
            }
        })
        .collect();
    st.nav = crate::ui::nav::Stack::default();
    st.notice = None;
    st.trash_notice = None;
    st.problem = None;
    st.picked.clear();
    st.list_keys = false;
    st.req = Some(req);
    // Its file types are not the last request's.
    folder::refresh_visible(st);
}

/// The picker closed without an answer (Esc, a click outside, another panel): cancelled.
pub fn closed(st: &mut State) {
    st.nav = crate::ui::nav::Stack::default();
    if let Some(r) = st.req.take() {
        filechooser::answer(r.id, Answer::Cancel);
    }
}

/// The app took request `id` back: forgotten without an answer (its portal call has one).
/// Whether it was the one shown (or about to be).
pub fn gone(st: &mut State, id: u64) -> bool {
    if st.req.as_ref().is_none_or(|r| r.id != id) {
        return false;
    }
    st.req = None;
    st.waiting = None;
    st.nav = crate::ui::nav::Stack::default();
    true
}

/// One level back (`panels::back`): the newest thing shown over the list goes, as macOS's
/// panels back out; on the list itself, the problem said in the foot is put away, then the
/// search typed (its field's own text) is cleared. `false` with nothing left to back out of
/// (Esc then cancels).
pub fn back(st: &mut State) -> bool {
    match st.nav.pop() {
        // A path being typed: the path bar again, showing where the list is.
        Some(Route::Path) => {
            if st.mode == Mode::Path {
                let _ = update::update(st, Message::Query(String::new()));
            } else {
                st.query.clear();
            }
            true
        }
        Some(Route::NewFolder(_)) => {
            st.problem = None;
            true
        }
        Some(_) => true,
        // What went wrong, said in the foot: read, and put away.
        None if st.problem.take().is_some() => true,
        None if !st.query.is_empty() => {
            let _ = update::update(st, Message::Query(String::new()));
            true
        }
        None => false,
    }
}

/// Whether the picker is up for a request (the folder sub keeps it current).
pub fn watching(st: &State) -> Option<PathBuf> {
    // Not while a request is still opening: `dir` is the last picker's folder then.
    (st.req.is_some() && st.waiting.is_none() && !st.dir.as_os_str().is_empty())
        .then(|| st.dir.clone())
}

/// A request open on `dir`, `name` selected and in Quick Look (the screen pictures).
#[cfg(any(test, feature = "testing"))]
pub fn looking_at(st: &mut State, req: Request, dir: PathBuf, name: &str) {
    take(st, req);
    folder::enter(st, dir.clone());
    let items = folder::read(&dir, st.hidden, st.sort);
    folder::listed(st, items);
    st.selected = st.items.iter().position(|i| i.name == name);
    if name.is_empty() {
        st.list_keys = false;
        return;
    }
    st.list_keys = true;
    let mut look = super::quicklook::Look::default();
    look.now(dir.join(name), LOOK_W, LOOK_H);
    st.open(Route::Look(look));
}

/// The picker in one of its states, for the screen pictures: `save` (a browser's Save page:
/// three types, the name selected), `save-menu` (its type menu open), `save-replace` (saving
/// over a file), `folder-failed` (a new folder that could not be made), `open-many` (three
/// files picked), `unreadable` (a folder that cannot be read).
#[cfg(any(test, feature = "testing"))]
pub fn picture(st: &mut State, dir: PathBuf, what: &str) {
    use crate::services::filechooser::Filter;
    let web = |name: &str, glob: &str| Filter {
        name: name.into(),
        globs: vec![glob.into()],
        mimes: vec![],
    };
    let save = Request {
        id: 1,
        save: true,
        title: "Save File".into(),
        name: "Roll 2026.html".into(),
        filters: vec![
            web("Webpage, HTML Only", "*.[hH][tT][mM][lL]"),
            web("Webpage, Single File", "*.[mM][hH][tT][mM][lL]"),
            web("Webpage, Complete", "*.[hH][tT][mM][lL]"),
        ],
        current: Some(1),
        ..Default::default()
    };
    let open = Request {
        id: 1,
        multiple: true,
        title: "Upload".into(),
        // As the portal's request reads it (`filechooser::without_mnemonic`): "_Upload" sent.
        accept: "Upload".into(),
        ..Default::default()
    };
    let read_here = |st: &mut State, dir: &Path| {
        folder::enter(st, dir.to_path_buf());
        let items = folder::read(dir, st.hidden, st.sort);
        folder::listed(st, items);
    };
    st.places = places::read(&[]).places;
    match what {
        "open-many" => {
            take(st, open);
            read_here(st, &dir);
            st.picked = st
                .items
                .iter()
                .filter(|i| !i.dir)
                .take(3)
                .map(|i| i.path.clone())
                .collect();
            st.selected = st
                .items
                .iter()
                .position(|i| Some(&i.path) == st.picked.last());
        }
        // A path typed past the field's width (the caret ran out of sight: 2026-12-03), with
        // an upload's filters as Chromium sends them ("Custom Files" beside its own "All Files").
        "path-long" => {
            let upload = Request {
                filters: vec![
                    Filter {
                        name: "Custom Files".into(),
                        globs: vec!["*.png".into(), "*.jpg".into(), "*.webp".into()],
                        mimes: vec![],
                    },
                    web("All Files", "*.*"),
                ],
                ..open
            };
            take(st, upload);
            read_here(st, &dir);
            st.open(Route::Path);
            st.query = format!(
                "{}/Projects/kestrel/docs/research/a-folder-with-a-rather-long-name/and-another-one-inside-it/",
                dir.display()
            );
            st.open(Route::Menu(Menu {
                which: Which::Type,
                at: 0,
                context: None,
            }));
        }
        "unreadable" => {
            take(st, open);
            folder::enter(st, dir.clone());
            folder::listed(
                st,
                Err("You don’t have permission to open this folder".into()),
            );
        }
        _ => {
            take(st, save);
            read_here(st, &dir);
            match what {
                "save-menu" => {
                    st.open(Route::Menu(Menu {
                        which: Which::Type,
                        at: 2,
                        context: None,
                    }));
                }
                "save-replace" => {
                    st.name = "main.rs".into();
                    st.open(Route::Replace(dir.join("main.rs")));
                }
                "folder-failed" => {
                    st.open(Route::NewFolder("Drafts".into()));
                    st.problem = Some("“Drafts” can’t be made: already exists here".into());
                }
                _ => {}
            }
        }
    }
}

#[cfg(test)]
mod tests {
    /// A path pasted as another app copies it is the path: a `file://` URI (encoded, with or
    /// without `localhost`) or quoted; anything else is taken as typed.
    #[test]
    fn pasted_uris_and_quoted_paths_are_the_path() {
        use super::folder::plain_path;
        let p = |s: &str| plain_path(s);
        assert_eq!(
            p("file:///home/u/My%20Videos").as_deref(),
            Some("/home/u/My Videos")
        );
        assert_eq!(p("file://localhost/tmp/a").as_deref(), Some("/tmp/a"));
        assert_eq!(p("'/home/u/a b'").as_deref(), Some("/home/u/a b"));
        assert_eq!(p("\"~/Videos\"").as_deref(), Some("~/Videos"));
        assert_eq!(p("'file:///tmp/x'").as_deref(), Some("/tmp/x"));
        // Taken as typed: a plain path, a search, a quote typed in a name, another host.
        assert_eq!(p("/home/u"), None);
        assert_eq!(p("notes"), None);
        assert_eq!(p("'notes'"), None);
        assert_eq!(p("file://server/share"), None);
    }

    /// A pasted URI shows in the path bar as the path it names, its folder listed.
    #[test]
    fn a_pasted_uri_becomes_the_path_in_the_bar() {
        let mut st = super::State {
            dir: "/".into(),
            ..Default::default()
        };
        let _ = super::update(&mut st, super::Message::Query("file:///tmp/".into()));
        assert_eq!(st.query, "/tmp/");
        assert!(st.editing_path());
    }

    /// A change on disk while a request opens never loses the opening (bug hunt #4).
    #[test]
    fn a_change_on_disk_while_opening_does_not_lose_the_opening() {
        use crate::services::filechooser::Request;
        let dir = std::env::temp_dir();
        let mut st = super::State {
            dir: "/".into(),
            ..Default::default()
        };
        st.req = Some(Request::default());
        st.waiting = Some((
            kestrel_runtime::OutputId::for_tests(1),
            kestrel_runtime::Rectangle::default(),
        ));
        st.reading += 1;
        let token = st.reading;
        let _ = super::update(&mut st, super::Message::Changed);
        let _ = super::update(
            &mut st,
            super::Message::Began(token, dir.clone(), Default::default(), Ok(Vec::new())),
        );
        assert_eq!(
            st.dir, dir,
            "the opening was dropped: the picker never opens"
        );
    }

    /// Typing finds this folder's matches first, then the files used lately, then home's;
    /// the first is the keys' place and stays theirs when the others arrive (results merged
    /// in late used to re-sort under Enter).
    #[test]
    fn typing_finds_here_then_recent_then_home() {
        use crate::services::filechooser::Request;
        let base = std::env::temp_dir().join(format!("kestrel-find-{}", std::process::id()));
        let (here, other) = (base.join("here"), base.join("other"));
        std::fs::create_dir_all(&here).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(here.join("invoice-12.pdf"), "").unwrap();
        std::fs::write(here.join("notes.txt"), "").unwrap();
        std::fs::write(other.join("invoice-11.pdf"), "").unwrap();
        let mut st = super::State {
            req: Some(Request::default()),
            ..Default::default()
        };
        load_now(&mut st, here.clone());
        let _ = super::update(&mut st, super::Message::Query("inv".into()));
        let names = |st: &super::State| -> Vec<String> {
            super::shown(st)
                .iter()
                .map(|&i| st.items[i].name.clone())
                .collect()
        };
        assert_eq!(names(&st), ["invoice-12.pdf"]);
        let first = st.selected;
        assert_eq!(first, Some(0), "the best is the keys' place");
        let recent = super::folder::item(other.join("invoice-11.pdf"), None).unwrap();
        let home = vec![crate::services::search::Listed {
            path: "/elsewhere/invoice-10.pdf".into(),
            name: "invoice-10.pdf".into(),
            size: 1,
            modified: None,
        }];
        let _ = super::update(
            &mut st,
            super::Message::Pools(Some(std::sync::Arc::new(home)), Ok(vec![recent])),
        );
        assert_eq!(
            names(&st),
            ["invoice-12.pdf", "invoice-11.pdf", "invoice-10.pdf"]
        );
        assert_eq!(st.selected, first, "the keys' place did not move");
        let _ = std::fs::remove_dir_all(&base);
    }

    /// The folders the files used lately are in most, three at most, never one already a place
    /// or home, and only where two or more were used.
    #[test]
    fn frequent_folders_come_from_the_files_used_lately() {
        let it = |path: &str| super::Item {
            path: path.into(),
            name: String::new(),
            low: String::new(),
            group: super::Group::Recent,
            dir: false,
            size: 0,
            modified: None,
            rel: None,
            mime: None,
        };
        let recent = [
            it("/w/invoices/a.pdf"),
            it("/w/invoices/b.pdf"),
            it("/w/invoices/c.pdf"),
            it("/w/shots/a.png"),
            it("/w/shots/b.png"),
            it("/w/once/a.txt"),
            it("/w/placed/a.txt"),
            it("/w/placed/b.txt"),
        ];
        let places = vec![vec![super::places::Place {
            name: "placed".into(),
            icon: crate::ui::Icon::Folder,
            path: Some("/w/placed".into()),
            kind: super::places::Kind::Fixed,
        }]];
        let names: Vec<String> = super::places::frequent(&places, &recent)
            .into_iter()
            .map(|p| p.name)
            .collect();
        assert_eq!(names, ["invoices", "shots"]);
    }

    #[test]
    fn save_names_keep_their_extension() {
        assert_eq!(super::stem_len("Roll 2026.html"), 9);
        assert_eq!(super::stem_len("backup.tar.gz"), 6);
        assert_eq!(super::stem_len(".bashrc"), 7);
        assert_eq!(super::stem_len("README"), 6);
        assert_eq!(super::stem_len("été.txt"), 3);
        use crate::services::filechooser::Filter;
        let f = |g: &str| Filter {
            name: String::new(),
            globs: vec![g.into()],
            mimes: vec![],
        };
        assert_eq!(
            super::filter_ext(&f("*.[mM][hH][tT][mM][lL]")).as_deref(),
            Some("mhtml")
        );
        assert_eq!(super::filter_ext(&f("*.pdf")).as_deref(), Some("pdf"));
        assert_eq!(super::filter_ext(&f("*")), None);
        assert_eq!(
            super::retype("page.html", &f("*.[mM][hH][tT][mM][lL]")).as_deref(),
            Some("page.mhtml")
        );
        assert_eq!(super::retype("page.HTML", &f("*.[hH][tT][mM][lL]")), None);
        assert_eq!(super::retype("page", &f("*.pdf")), None);
    }

    /// Esc backs out one step at a time, and only then lets the picker cancel.
    #[test]
    fn escape_backs_out_first() {
        let mut st = super::State {
            req: Some(Default::default()),
            ..Default::default()
        };
        st.open(super::Route::NewFolder("x".into()));
        st.open(super::Route::Menu(super::Menu {
            which: super::Which::Type,
            at: 0,
            context: None,
        }));
        assert!(super::back(&mut st) && st.menu().is_none());
        assert!(super::back(&mut st) && st.new_folder().is_none());
        assert!(!super::back(&mut st), "nothing left: Esc cancels");
    }

    #[test]
    fn globs_match_like_a_shell() {
        assert!(super::glob("*.png", "Shot.PNG"));
        assert!(super::glob("*.tar.*", "a.tar.gz"));
        assert!(!super::glob("*.png", "a.jpg"));
        // Chromium's patterns: one class per letter.
        assert!(super::glob("*.[jJ][pP][gG]", "2.jpg"));
        assert!(super::glob("*.[jJ][pP][gG]", "Shot.JPG"));
        assert!(!super::glob("*.[jJ][pP][gG]", "a.png"));
        assert!(super::glob("*.[jJ][pP][eE][gG]", "photo.jpeg"));
        assert!(super::glob("*.mp[34]", "a.mp4"));
        assert!(super::glob("[a-c]*", "Beta"));
        assert!(!super::glob("[!a-c]*", "beta"));
        assert!(super::glob("[]x]", "]"));
        // An unclosed `[` is a plain character.
        assert!(super::glob("a[b", "a[b"));
    }

    #[test]
    fn names_sort_like_people_count() {
        use std::cmp::Ordering::*;
        assert_eq!(super::natural("Shot 2.png", "Shot 10.png"), Less);
        assert_eq!(super::natural("a", "B"), Less);
        assert_eq!(super::natural("x01", "x1"), Equal);
    }

    #[test]
    fn sort_keys_round_trip() {
        for k in [
            "name",
            "name-desc",
            "size-desc",
            "modified-desc",
            "modified",
        ] {
            assert_eq!(
                super::Sort::parse(k).map(super::Sort::key).as_deref(),
                Some(k)
            );
        }
        assert!(super::Sort::parse("kind").is_none());
    }

    #[test]
    fn by_date_mixes_folders_in() {
        use std::time::{Duration, UNIX_EPOCH};
        let it = |name: &str, dir: bool, t: u64| super::Item {
            path: name.into(),
            name: name.into(),
            low: name.to_lowercase(),
            group: super::Group::Here,
            dir,
            size: 1,
            modified: Some(UNIX_EPOCH + Duration::from_secs(t)),
            rel: None,
            mime: None,
        };
        let mut v = vec![
            it("old dir", true, 1),
            it("new.msix", false, 9),
            it("mid", true, 5),
        ];
        super::sort(
            &mut v,
            super::Sort {
                by: super::By::Modified,
                desc: true,
            },
        );
        assert_eq!(v[0].name, "new.msix");
        super::sort(&mut v, super::Sort::default());
        assert!(v[0].dir && v[1].dir && !v[2].dir);
    }

    /// An upload's filters as Chromium sends them ("Custom files": types and patterns,
    /// chosen first by `current_filter`): every file of those types shows, whatever the
    /// case of its name; others only under "All files".
    #[test]
    fn upload_filters_show_what_the_app_takes() {
        use crate::services::filechooser::{Filter, Request};
        if crate::services::open::type_by_name("a.png").is_none() {
            return; // no shared MIME database here
        }
        let file = |name: &str| super::Item {
            path: name.into(),
            name: name.into(),
            low: name.to_lowercase(),
            group: super::Group::Here,
            dir: false,
            size: 1,
            modified: None,
            rel: None,
            mime: crate::services::open::type_by_name(name),
        };
        let mut st = super::State {
            req: Some(Request {
                filters: vec![Filter {
                    name: "Custom files".into(),
                    globs: vec!["*.pdf".into()],
                    mimes: vec!["image/*".into(), "application/pdf".into()],
                }],
                current: Some(0),
                ..Default::default()
            }),
            ..Default::default()
        };
        st.filter = 0;
        for shown in [
            "IMG_0001.HEIC",
            "photo.webp",
            "scan.JPG",
            "Report.PDF",
            "a.avif",
        ] {
            assert!(super::folder::passes(&st, &file(shown)), "{shown} hidden");
        }
        for hidden in ["notes.txt", "song.mp3"] {
            assert!(!super::folder::passes(&st, &file(hidden)), "{hidden} shown");
        }
        // "All files": past the app's own.
        st.filter = 1;
        assert!(super::folder::passes(&st, &file("song.mp3")));
    }

    /// Picking several, as GTK and macOS do: a click picks one, Ctrl adds, Shift picks a run,
    /// and another folder (or a search) starts with nothing picked: a file picked in one
    /// folder was sent along with the next folder's.
    /// `folder::load` with its read done here and now.
    fn load_now(st: &mut super::State, dir: std::path::PathBuf) {
        super::folder::enter(st, dir.clone());
        let items = super::folder::read(&dir, st.hidden, st.sort);
        super::folder::listed(st, items);
    }

    #[test]
    fn picks_belong_to_the_list_shown() {
        use crate::services::filechooser::Request;
        use kestrel_runtime::keyboard::Modifiers;
        let dir = std::env::temp_dir().join(format!("kestrel-pick-{}", std::process::id()));
        let other = dir.join("other");
        std::fs::create_dir_all(&other).unwrap();
        for f in ["a.txt", "b.txt", "c.txt", "d.txt"] {
            std::fs::write(dir.join(f), "").unwrap();
        }
        std::fs::write(other.join("z.txt"), "").unwrap();
        let mut st = super::State {
            req: Some(Request {
                multiple: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        load_now(&mut st, dir.clone());
        let at = |st: &super::State, n: &str| st.items.iter().position(|i| i.name == n).unwrap();
        let names = |st: &super::State| {
            let mut v: Vec<String> = st
                .picked
                .iter()
                .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
                .collect();
            v.sort();
            v
        };
        let click = |st: &mut super::State, n: &str, m: Modifiers| {
            let p = st.items[at(st, n)].path.clone();
            // Apart in time: not a double click.
            st.click = None;
            let _ = super::update(st, super::Message::Click(p, m));
        };
        click(&mut st, "a.txt", Modifiers::empty());
        click(&mut st, "b.txt", Modifiers::empty());
        assert_eq!(names(&st), ["b.txt"], "a plain click picks only that file");
        click(&mut st, "d.txt", Modifiers::CTRL);
        assert_eq!(names(&st), ["b.txt", "d.txt"], "Ctrl adds");
        click(&mut st, "d.txt", Modifiers::CTRL);
        assert_eq!(names(&st), ["b.txt"], "Ctrl again takes it away");
        click(&mut st, "a.txt", Modifiers::empty());
        click(&mut st, "c.txt", Modifiers::SHIFT);
        assert_eq!(
            names(&st),
            ["a.txt", "b.txt", "c.txt"],
            "Shift picks the run"
        );
        // Into another folder: nothing carried over.
        load_now(&mut st, other.clone());
        assert!(
            st.picked.is_empty(),
            "another folder starts with nothing picked"
        );
        click(&mut st, "z.txt", Modifiers::empty());
        assert_eq!(names(&st), ["z.txt"]);
        // A search starts a new list too.
        let _ = super::update(&mut st, super::Message::Query("z".into()));
        assert!(st.picked.is_empty(), "a search starts with nothing picked");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
