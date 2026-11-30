//! The file picker: what an app gets when it asks to open or save a file (through the desktop
//! portal, `services::filechooser`). Modelled on the macOS open and save panels and GTK 4's
//! chooser:
//! - a header with the title, Cancel and the confirm button; saving, the name under it (the
//!   name without its extension selected, so typing keeps the `.pdf`; a path typed there saves
//!   there);
//! - back, forward and the path as crumbs; a click on the path bar (or Ctrl+L) makes it a field
//!   to type a path in, as Files, Explorer and every browser do (Tab completes, Enter goes;
//!   `/` or `~` typed in the search moves there too, as GTK's chooser does), and the search
//!   (this folder, then the folders below on the same drive);
//! - places in a sidebar, the folder as a list with Name / Size / Modified columns (a click on
//!   a column sorts by it, again reverses it; remembered per folder, Downloads newest first),
//!   kept up to date while it shows (files appearing, going);
//! - at the bottom: New folder, Hidden files, a line that says what is wrong or about to
//!   happen (a file about to be replaced, a folder that could not be made), the app's own
//!   choices, and its file types as one menu (a browser's three "Webpage" types ran off the
//!   panel as chips). The type chosen goes back to the app, and saving, it changes the name's
//!   extension to match (as macOS does).
//!
//! Click selects, a second click (or Enter) opens a folder or chooses the file; Alt+Left,
//! Alt+Right and Alt+Up go back, forward and up. Esc backs out one step (a menu, a new
//! folder's name, Quick Look, a search, a Replace asked) and only then cancels.
//! Space shows the selected file in Quick Look (`super::quicklook`) in the list's place, once
//! the list has the keyboard (an arrow or a click since the last letter typed: until then
//! Space types in the search, as in Finder); Space or Esc takes it away, the arrows move on.

mod folder;
mod places;
mod update;
mod view;

pub use update::{key, update};
pub use view::core_view;
pub(crate) use view::{human_size, when};

use crate::services::filechooser::{self, Answer, Chosen, Request};
use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::{self, Icon};
use kestrel_runtime::Task;
use std::path::{Path, PathBuf};
use std::time::{Instant, SystemTime};

use folder::*;
use places::{Place, Places};
use view::{folder_name, kind_icon, pretty};

pub const WIDTH: f32 = crate::theme::tok::PANEL_XL;
const ROWS: usize = 12;
const ROW_H: f32 = 40.0;
const SIDEBAR: f32 = 184.0;
const SIZE_W: f32 = 84.0;
const DATE_W: f32 = 132.0;
/// The places and the list together.
const MIDDLE_H: f32 = ROWS as f32 * (ROW_H + 2.0) + 26.0 + 40.0 + 16.0;
/// Quick Look's card: the columns' and the list's place, under the path and search (40 tall,
/// 8 above the list).
const LOOK_W: f32 = WIDTH - 2.0 * crate::theme::tok::PANEL_PAD - SIDEBAR - crate::theme::tok::XL;
const LOOK_H: f32 = MIDDLE_H - 40.0 - crate::theme::tok::M;

#[derive(Clone, Debug)]
pub struct Item {
    path: PathBuf,
    name: String,
    dir: bool,
    size: u64,
    modified: Option<SystemTime>,
    /// Where it is, for results from elsewhere (a search, recent files): "Pictures/Roll".
    rel: Option<String>,
    /// Its type by its name (shared MIME database; read once, no file opened), for the app's
    /// file-type filters.
    mime: Option<String>,
}

/// What the list shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Mode {
    /// The current folder.
    #[default]
    Folder,
    /// A typed or pasted path: what is in its folder that starts like it.
    Path,
    /// Search: matches here, then in every folder below.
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
    /// The current folder's contents.
    listing: Vec<Item>,
    /// What the list shows (the listing, completions, search results or recent files).
    items: Vec<Item>,
    mode: Mode,
    sort: Sort,
    hidden: bool,
    /// Folders visited before / after (Back, Forward).
    back: Vec<PathBuf>,
    forward: Vec<PathBuf>,
    /// A new folder being named.
    new_folder: Option<String>,
    /// Saving over this existing file was asked for once; the next Save replaces it.
    replace: Option<PathBuf>,
    query: String,
    selected: Option<usize>,
    /// Several chosen (when the app allows more than one): of the list shown, as GTK's and
    /// macOS's pickers keep it (a click picks one, Ctrl adds or takes one away, Shift a run);
    /// a new list (another folder, a search, the filter) starts with none.
    picked: Vec<PathBuf>,
    /// Where a Shift-click's run starts (the last plain or Ctrl click).
    anchor: Option<PathBuf>,
    /// Ctrl and Shift as held now (for a click).
    mods: kestrel_runtime::keyboard::Modifiers,
    top: usize,
    scroll: f32,
    /// Where the list is scrolled, in rows (fractional: it moves by the pixel).
    pos: f32,
    /// Saving: the name typed.
    name: String,
    /// The app's file type filter in use.
    filter: usize,
    /// The last click (row, when), to tell a double click.
    click: Option<(PathBuf, Instant)>,
    /// A search of the folders below is running.
    searching: bool,
    /// The sidebar's places (`view::places`), read once when a request begins: the view drew
    /// them from disk (bookmark files, every folder and drive checked) at every redraw, each
    /// key typed into the path included.
    places: Places,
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
    /// Quick Look on the selected item.
    look: super::quicklook::Look,
    /// A menu open over the foot (the file types, one of the app's choices).
    menu: Option<Menu>,
    /// The answer to each of the app's choices, in their order (an option's id; a check box:
    /// "true" / "false").
    answers: Vec<String>,
    /// What went wrong just now (a folder that could not be made), said in the foot until the
    /// next thing is done.
    problem: Option<String>,
    /// Why the folder shown could not be read (no permission, gone).
    unreadable: Option<String>,
    /// A right-click menu open (its rows are `Which::Context`'s).
    context: Option<Context>,
    /// A file or folder being renamed in its row: which, and the name typed.
    renaming: Option<(PathBuf, String)>,
    /// What was just done, said in the foot (moved to the trash, renamed, ejected).
    notice: Option<String>,
    /// What was just thrown away, for Undo.
    undo: Vec<crate::services::trash::Trashed>,
    /// Shown as a grid of thumbnails (remembered).
    grid: bool,
    /// The path bar is a field being typed in (a click on it, Ctrl+L, or `/` or `~` typed in
    /// the search); `query` holds its text.
    editing_path: bool,
}

/// A menu over the foot: which, and the row the keyboard is on.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Menu {
    which: Which,
    at: usize,
}

/// What a foot menu chooses.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    /// The app's file types.
    Type,
    /// One of the app's choices (its index).
    Choice(usize),
    /// A right-click menu (`State::context`).
    Context,
}

/// What a right-click (or the Menu key) was on.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A file or folder in the list.
    Item(PathBuf),
    /// A place in the sidebar.
    Place(Place),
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

/// Where row `p` of those shown sits, from the top of the places-and-list part: under the
/// path bar (40), the columns (26) and their gaps, a new folder's row first if one is being
/// named, moved by the scroll.
fn row_y(st: &State, p: usize) -> f32 {
    let below = if st.new_folder.is_some() { 1.0 } else { 0.0 };
    40.0 + tok::M + 26.0 + tok::M + ((p / per_line(st)) as f32 + below - st.pos) * line_h(st)
}

/// The list's lines: a row each, or a grid's row of `GRID_COLS` tiles. The scroll (`pos`,
/// `top`) counts lines.
fn per_line(st: &State) -> usize {
    if st.grid { GRID_COLS } else { 1 }
}

/// A line's height and the gap under it.
fn line_h(st: &State) -> f32 {
    if st.grid { TILE_STRIDE } else { STRIDE }
}

/// How many lines the list shows (a grid's last one may be cut).
fn lines_shown(st: &State) -> f32 {
    LIST_H / line_h(st)
}

/// The list's height.
const LIST_H: f32 = ROWS as f32 * STRIDE;
/// The grid: tiles across, each this wide and tall, the gap under a row, the picture's box.
const GRID_COLS: usize = 5;
const TILE_W: f32 = (WIDTH - 2.0 * tok::PANEL_PAD - SIDEBAR - tok::XL) / GRID_COLS as f32;
const TILE_H: f32 = 112.0;
const TILE_STRIDE: f32 = TILE_H + 4.0;
const THUMB_W: f32 = 96.0;
const THUMB_H: f32 = 72.0;

/// Where a right-click menu on a row opens across (from the left of the places and list
/// part): over the names, past the sidebar and the icons.
const CONTEXT_X: f32 = SIDEBAR + tok::XL + 48.0;

/// One row of the list and the gap under it.
const STRIDE: f32 = ROW_H + 2.0;
/// The header's height (title, Cancel, the confirm button).
const HEADER_H: f32 = 40.0;
/// The name field's height (saving).
const NAME_H: f32 = 40.0;

#[derive(Clone, Debug)]
pub enum Message {
    /// Thumbnails made in the background are ready.
    Pictures,
    Go(PathBuf),
    Up,
    Query(String),
    Name(String),
    /// A row clicked: its file.
    Click(PathBuf),
    /// Ctrl or Shift pressed or let go.
    Mods(kestrel_runtime::keyboard::Modifiers),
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
    /// Search results from the folders below: (for which query, items).
    Found(PathBuf, String, Vec<Item>),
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
    Began(u64, PathBuf, Places, Read),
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
    /// Ctrl+D: the folder shown pinned in the sidebar (GTK's bookmarks).
    Pin,
    /// The places read again, and what went wrong on the way (pinning, unpinning).
    Placed(Option<String>, Places),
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
    /// Put back what was just thrown away.
    Undo,
    /// A list, or a grid of thumbnails.
    Grid,
    /// Put back (the first of them, to select), or why not.
    Undone(Result<Option<PathBuf>, String>),
    /// One of the app's check boxes turned on or off (its index).
    Check(usize),
    /// A typed path's completions, for that text.
    Completed(String, Vec<Item>),
    /// Files opened lately, read for the folder read numbered so.
    RecentRead(u64, Vec<Item>),
    /// Space: Quick Look on the selection, or away again.
    Look,
    /// Esc with Quick Look shown: away.
    LookAway,
    /// A Quick Look preview is ready.
    Looked(std::sync::Arc<super::quicklook::Preview>),
}

type Act = super::action::Action<Message>;

/// A folder read: its items, or why it could not be read.
pub type Read = Result<Vec<Item>, String>;

fn home() -> PathBuf {
    std::env::var_os("HOME").map_or_else(|| PathBuf::from("/"), PathBuf::from)
}

/// A new request: start where the app asked, else in the last folder used, else home. Its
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
    let start = req.folder.clone().or_else(last_folder);
    // Hidden files as they were last left.
    st.hidden = crate::state::get(|s| s.files.hidden);
    st.grid = crate::state::get(|s| s.files.grid);
    take(st, req);
    st.waiting = at;
    st.reading += 1;
    let (token, hidden) = (st.reading, st.hidden);
    Act::Run(Task::perform(
        async move {
            // The drives from udisks while the folder is read.
            let volumes = crate::services::disks::list();
            let read = tokio::task::spawn_blocking(move || {
                let start = start.filter(|p| p.is_dir()).unwrap_or_else(home);
                let items = read(&start, hidden, sort_for(&start));
                (start, items)
            });
            let (volumes, read) = futures::join!(volumes, read);
            let (start, items) = read.unwrap_or_else(|_| (home(), Ok(Vec::new())));
            let places = tokio::task::spawn_blocking(move || places::read(&volumes))
                .await
                .unwrap_or_default();
            (start, places, items)
        },
        move |(dir, places, items)| Message::Began(token, dir, places, items),
    ))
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
    st.menu = None;
    st.context = None;
    st.renaming = None;
    st.notice = None;
    st.undo.clear();
    st.problem = None;
    st.replace = None;
    st.picked.clear();
    st.look.close();
    st.list_keys = false;
    st.new_folder = None;
    st.req = Some(req);
}

/// The picker closed without an answer (Esc, a click outside, another panel): cancelled.
pub fn closed(st: &mut State) {
    st.look.close();
    st.menu = None;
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
    st.look.close();
    st.menu = None;
    true
}

/// Esc: backs out of the newest thing shown over the list, as macOS's panels do; `false`
/// when there is nothing left to back out of (Esc then cancels).
pub fn back(st: &mut State) -> bool {
    if st.menu.take().is_some() {
        st.context = None;
        return true;
    }
    if st.renaming.take().is_some() {
        return true;
    }
    // A path being typed: the path bar again, showing where the list is.
    if st.editing_path {
        st.editing_path = false;
        if st.mode == Mode::Path {
            let _ = update::update(st, Message::Query(String::new()));
        } else {
            st.query.clear();
        }
        return true;
    }
    if st.look.is_open() {
        st.look.close();
        return true;
    }
    if st.new_folder.take().is_some() {
        st.problem = None;
        return true;
    }
    if st.replace.take().is_some() {
        return true;
    }
    // What went wrong, said in the foot: read, and put away.
    if st.problem.take().is_some() {
        return true;
    }
    if !st.query.is_empty() {
        let _ = update::update(st, Message::Query(String::new()));
        return true;
    }
    false
}

/// Whether the picker is up for a request (the folder sub keeps it current).
pub fn watching(st: &State) -> Option<PathBuf> {
    // Not while a request is still opening: `dir` is the last picker's folder then.
    (st.req.is_some() && st.waiting.is_none() && !st.dir.as_os_str().is_empty())
        .then(|| st.dir.clone())
}

/// A request open on `dir`, `name` selected and in Quick Look (the screen pictures).
#[cfg(test)]
pub(crate) fn looking_at(st: &mut State, req: Request, dir: PathBuf, name: &str) {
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
    st.look.now(dir.join(name), LOOK_W, LOOK_H);
}

/// The picker in one of its states, for the screen pictures: `save` (a browser's Save page:
/// three types, the name selected), `save-menu` (its type menu open), `save-replace` (saving
/// over a file), `folder-failed` (a new folder that could not be made), `open-many` (three
/// files picked), `unreadable` (a folder that cannot be read).
#[cfg(test)]
pub(crate) fn picture(st: &mut State, dir: PathBuf, what: &str) {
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
        accept: "_Upload".into(),
        ..Default::default()
    };
    let read_here = |st: &mut State, dir: &Path| {
        folder::enter(st, dir.to_path_buf());
        let items = folder::read(dir, st.hidden, st.sort);
        folder::listed(st, items);
    };
    st.places = places::read(&[]);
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
                    st.menu = Some(Menu {
                        which: Which::Type,
                        at: 2,
                    });
                }
                "save-replace" => {
                    st.name = "main.rs".into();
                    st.replace = Some(dir.join("main.rs"));
                }
                "folder-failed" => {
                    st.new_folder = Some("Drafts".into());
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
        assert!(st.editing_path);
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
            super::Message::Began(token, dir.clone(), Vec::new(), Ok(Vec::new())),
        );
        assert_eq!(
            st.dir, dir,
            "the opening was dropped: the picker never opens"
        );
    }

    /// Search results from another folder are not merged into this one's (bug hunt #5).
    #[test]
    fn a_search_from_another_folder_is_not_merged() {
        use crate::services::filechooser::Request;
        let mut st = super::State {
            req: Some(Request::default()),
            ..Default::default()
        };
        load_now(&mut st, std::env::temp_dir());
        let _ = super::update(&mut st, super::Message::Query("zz".into()));
        let before = st.items.len();
        let it = super::folder::item("/etc/hostname".into(), Some("etc".into())).unwrap();
        let _ = super::update(
            &mut st,
            super::Message::Found("/etc".into(), "zz".into(), vec![it]),
        );
        assert_eq!(
            st.items.len(),
            before,
            "results from another folder were merged in"
        );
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
        st.menu = Some(super::Menu {
            which: super::Which::Type,
            at: 0,
        });
        st.new_folder = Some("x".into());
        assert!(super::back(&mut st) && st.menu.is_none());
        assert!(super::back(&mut st) && st.new_folder.is_none());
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
            let _ = super::update(st, super::Message::Mods(m));
            let p = st.items[at(st, n)].path.clone();
            // Apart in time: not a double click.
            st.click = None;
            let _ = super::update(st, super::Message::Click(p));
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
