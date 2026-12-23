//! The action menu (Ctrl+K, a right click): what can be done with the selected row, as
//! Raycast's action panel and Alfred's universal actions list it (docs/DESIGN-v2 §2.1). Its
//! first action is the row's default (what Enter does), then the thing's own: a window's
//! (`window_menu`), a git project's (`dev::ProjectDo`), an app's own actions from its desktop
//! entry, a file's, a clip's, the selection's. A row with nothing more lists its default
//! alone, so Ctrl+K answers on every row. What is typed while it is open narrows it; Esc goes
//! back to the results as they were.
//!
//! **The Thing → Actions table** (DESIGN-v2 §11 rule 2) is `of` with `chord`: each kind of
//! thing's default on Enter, its second and third actions on fixed chords (Ctrl+Enter, Ctrl+N,
//! Ctrl+C, Ctrl+O; Shift+Enter copies; Ctrl+S and Ctrl+P a clip's stack and pin) and its
//! destructive one on Ctrl+D (Raycast's Remove on Linux and Windows; Delete and Ctrl+X stay
//! the field's). The detail, the menu and the keys all read it, so a key shown is the key that
//! works. A destructive action on a live thing (a window, a process, a port's program, a
//! container) asks first (`arm`): its question shows and the same chord, or Enter, does it.

use super::*;

/// The row an action menu is opened on when it is not a row's: the window Command opened over
/// (Ctrl+K with nothing chosen, `update`).
pub(super) const NO_ROW: usize = usize::MAX;

/// Whose actions the menu shows.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A window, by its address.
    Window(String),
    /// A git project, by its folder.
    Project(PathBuf),
    /// An app, by its desktop entry's id.
    App(String),
    /// A clipboard history entry, by its number.
    Clip(u64),
    /// A port being listened on, by its number.
    Port(u16),
    /// A container, by its id.
    Container(String),
    /// A process, by its pid.
    Process(u32),
    /// An emoji (paste it, or copy it).
    Emoji(&'static str, &'static str),
    /// A file, and whether it is a folder.
    File(PathBuf, bool),
    /// What a text is (`plumb`).
    Thing(super::plumb::Thing),
    /// The text selected in an app (`State::picked`).
    Selection,
    /// The paste stack.
    Stack,
    /// The marked rows (`many`): what they all share.
    Marked,
    /// Any other row (its index is kept with the menu): its default alone.
    Row,
}

/// A key that does one of a thing's actions from the list, without its menu.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Chord {
    ShiftEnter,
    CtrlEnter,
    CtrlN,
    CtrlC,
    CtrlO,
    CtrlS,
    CtrlP,
    /// The destructive one.
    CtrlD,
}

impl Chord {
    /// Its keys as drawn.
    pub fn keys(self) -> &'static [&'static str] {
        match self {
            Chord::ShiftEnter => &["Shift", "\u{21b5}"],
            Chord::CtrlEnter => &["Ctrl", "\u{21b5}"],
            Chord::CtrlN => &["Ctrl", "N"],
            Chord::CtrlC => &["Ctrl", "C"],
            Chord::CtrlO => &["Ctrl", "O"],
            Chord::CtrlS => &["Ctrl", "S"],
            Chord::CtrlP => &["Ctrl", "P"],
            Chord::CtrlD => &["Ctrl", "D"],
        }
    }

    /// The chord a key is. Delete and Ctrl+X are never one: they edit the field
    /// (`render::input`).
    pub fn of(k: crate::panels::Key) -> Option<Chord> {
        use crate::panels::Key;
        Some(match k {
            Key::ShiftEnter => Chord::ShiftEnter,
            Key::CtrlEnter => Chord::CtrlEnter,
            Key::Ctrl('n') => Chord::CtrlN,
            Key::Ctrl('c') => Chord::CtrlC,
            Key::Ctrl('o') => Chord::CtrlO,
            Key::Ctrl('s') => Chord::CtrlS,
            Key::Ctrl('p') => Chord::CtrlP,
            Key::Ctrl('d') => Chord::CtrlD,
            _ => return None,
        })
    }
}

/// Whether action `e` is destructive (its glyph red at rest: `crate::ui::core::act_row_with`): what the
/// table puts on Ctrl+D, and a window's force quit (asked first, as its close is).
pub(super) fn destructive(e: &Entry<'_>) -> bool {
    chord(e) == Some(Chord::CtrlD)
        || matches!(
            e,
            Entry::WindowDo(_, crate::panels::window_menu::Do::ForceQuit)
        )
}

/// The chord of action `e` in its thing's list (the table's fixed chords).
pub(super) fn chord(e: &Entry<'_>) -> Option<Chord> {
    use crate::panels::window_menu::Do;
    Some(match e {
        Entry::AppNew(_) => Chord::CtrlEnter,
        Entry::Dev(dev::Row::ProjectDo(_, dev::ProjectDo::Terminal)) => Chord::CtrlEnter,
        Entry::Dev(dev::Row::ProjectDo(_, dev::ProjectDo::Claude)) => Chord::CtrlN,
        Entry::FileDo(_, FileDo::CopyPath) => Chord::CtrlC,
        Entry::FileDo(_, FileDo::Reveal) => Chord::CtrlO,
        Entry::ClipDo(_, ClipDo::Copy) | Entry::EmojiCopy(_) => Chord::ShiftEnter,
        Entry::ClipDo(_, ClipDo::Queue(_)) => Chord::CtrlS,
        Entry::ClipDo(_, ClipDo::Pin(_)) => Chord::CtrlP,
        Entry::ThingDo(_, plumb::Verb::ShowFolder) => Chord::CtrlO,
        Entry::ThingDo(_, plumb::Verb::Copy) => Chord::CtrlC,
        Entry::ThingDo(_, plumb::Verb::GitShow) => Chord::CtrlEnter,
        Entry::ClipDo(_, ClipDo::Delete) => Chord::CtrlD,
        Entry::PortDo(_, PortDo::Copy) => Chord::CtrlC,
        Entry::PortDo(_, PortDo::Stop) => Chord::CtrlD,
        Entry::WindowDo(_, Do::Close) => Chord::CtrlD,
        Entry::ContainerDo(_, ContainerDo::Stop) => Chord::CtrlD,
        Entry::Many(b) => return b.chord(),
        _ => return None,
    })
}

/// The menu's target for a row; none for a row that does nothing (a reason a list is short).
pub(super) fn target(e: &Entry<'_>) -> Option<Target> {
    Some(match e {
        Entry::Window(w) => Target::Window(w.address.clone()),
        Entry::Dev(dev::Row::Project(p)) => Target::Project(p.dir.clone()),
        Entry::App(a) => Target::App(a.id.clone()),
        Entry::Clip(c) => Target::Clip(c.entry.id),
        Entry::Port(p) => Target::Port(p.port),
        Entry::Container(c) => Target::Container(c.id.clone()),
        Entry::Process(p) => Target::Process(p.pid),
        Entry::Emoji(e, _, _) => match super::emoji::find(e) {
            Some((e, n)) => Target::Emoji(e, n),
            None => Target::Row,
        },
        Entry::File(p, dir) => Target::File(p.clone(), *dir),
        Entry::Selection(_) => Target::Selection,
        Entry::Thing(t) => Target::Thing(t.clone()),
        Entry::Stack(_) => Target::Stack,
        Entry::Failed(_) => return None,
        _ => Target::Row,
    })
}

/// The open menu's actions, narrowed by what is typed in it.
pub(super) fn list<'a>(st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    let Some((target, saved, row)) = st.actions() else {
        return Vec::new();
    };
    let q = st.query.trim();
    let all = match target {
        Target::Row => results(st, live, saved)
            .into_iter()
            .nth(*row)
            .into_iter()
            .collect(),
        t => of(t, st, live),
    };
    all.into_iter()
        .filter(|e| q.is_empty() || apps::score_contains(q, &label(e, st, live)).is_some())
        .collect()
}

/// The open windows of `a`, the most recently focused first: its desktop entry's window class,
/// or its id (and that id's last dotted part), as the windows' classes are matched to apps
/// everywhere (`apps::by_class`).
pub fn app_windows<'a>(
    a: &apps::App,
    windows: &'a [crate::services::hyprland::Window],
) -> Vec<&'a crate::services::hyprland::Window> {
    let id = a.id.trim_end_matches(".desktop").to_lowercase();
    let last = id.rsplit('.').next().unwrap_or(&id).to_string();
    let wm = a.wm_class.to_lowercase();
    let mut v: Vec<&crate::services::hyprland::Window> = windows
        .iter()
        .filter(|w| {
            let c = w.class.to_lowercase();
            !c.is_empty() && ((!wm.is_empty() && c == wm) || c == id || c == last)
        })
        .collect();
    v.sort_by_key(|w| w.focus);
    v
}

/// Each kind of thing's actions, its default first (none for `Row`: the row itself is its one
/// action).
pub(super) fn of<'a>(target: &Target, st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    match target {
        Target::Window(address) => {
            let Some(w) = live.windows.iter().find(|w| w.address == *address) else {
                return Vec::new();
            };
            // A terminal showing a herdr pane: what can be done with its output (`pane`).
            let pane = super::pane::of_window(st, w)
                .map(|p| super::pane::actions(p, live))
                .unwrap_or_default();
            std::iter::once(Entry::Window(w))
                .chain(
                    crate::panels::window_menu::list(w, &live.places)
                        .into_iter()
                        .map(|d| Entry::WindowDo(w, d)),
                )
                .chain(pane)
                .collect()
        }
        Target::Project(dir) => dev::project_actions("", st, dir),
        // Its window (or started), a new one when it has one (Ctrl+Enter), its own actions, its
        // entry's folder, and hidden from All (or shown there again).
        Target::App(id) => {
            let Some(a) = st.apps.iter().find(|a| a.id == *id) else {
                return Vec::new();
            };
            let open = !app_windows(a, &live.windows).is_empty();
            // Its own "New Window" action is the same as kestrel's (Ctrl+Enter): listed once
            // (both showed, "New window" over "New Window").
            std::iter::once(Entry::App(a))
                .chain(open.then_some(Entry::AppNew(a)))
                .chain(
                    a.actions
                        .iter()
                        .filter(|x| !(open && x.name.trim().eq_ignore_ascii_case("new window")))
                        .map(|x| Entry::AppAction(a, x)),
                )
                .chain([
                    Entry::AppDo(a, AppDo::ShowInFiles),
                    Entry::AppDo(a, AppDo::Hide(st.hidden.contains(&a.id))),
                ])
                .collect()
        }
        // Its default, its kind's other actions, its text typed into an agent's pane.
        Target::Thing(t) => {
            let text: std::sync::Arc<str> = t.text().into();
            std::iter::once(Entry::Thing(t.clone()))
                .chain(
                    plumb::verbs(t)
                        .into_iter()
                        .skip(1)
                        .map(|v| Entry::ThingDo(t.clone(), v)),
                )
                .chain(super::search::sends(&text, live))
                .collect()
        }
        // Paste first (Enter's), then copy, its pastes, the stack, what it opens as, pin,
        // delete (`clips::actions`).
        Target::Clip(id) => match st.clips.iter().flatten().find(|c| c.entry.id == *id) {
            Some(c) => super::clips::actions(c, st, live),
            None => Vec::new(),
        },
        Target::Port(n) => match st.ports.iter().flatten().find(|p| p.port == *n) {
            Some(p) => [
                Entry::Port(p),
                Entry::PortDo(p, PortDo::Copy),
                Entry::PortDo(p, PortDo::TellWhenFree),
            ]
            .into_iter()
            .chain(p.pid.map(|_| Entry::PortDo(p, PortDo::Stop)))
            .collect(),
            None => Vec::new(),
        },
        Target::Container(id) => match &st.containers {
            Some(Ok(list)) => list
                .iter()
                .filter(|c| c.id == *id)
                .flat_map(|c| {
                    super::running::container_actions(c)
                        .into_iter()
                        .map(move |d| Entry::ContainerDo(c, d))
                })
                .collect(),
            _ => Vec::new(),
        },
        // End (one that can be ended here), then told when it ends.
        Target::Process(pid) => st
            .machine
            .iter()
            .flat_map(|d| &d.procs)
            .filter(|p| p.pid == *pid)
            .flat_map(|p| {
                super::running::endable(p)
                    .then_some(Entry::Process(p))
                    .into_iter()
                    .chain([Entry::ProcessEnds(p)])
            })
            .collect(),
        Target::Emoji(e, n) => vec![Entry::Emoji(e, n, false), Entry::EmojiCopy(e)],
        // Open, its path copied, its folder shown, the other apps that open its kind, its
        // path typed into an agent's pane.
        Target::File(p, dir) => {
            let mut v = vec![
                Entry::File(p.clone(), *dir),
                Entry::FileDo(p.clone(), FileDo::CopyPath),
            ];
            if !dir {
                v.push(Entry::FileDo(p.clone(), FileDo::Reveal));
                v.extend(
                    super::search::opens(st, p)
                        .into_iter()
                        .map(|a| Entry::OpenWith(p.clone(), a)),
                );
            }
            let path: std::sync::Arc<str> = p.to_string_lossy().into();
            v.extend(super::search::sends(&path, live));
            v
        }
        Target::Selection => match &st.picked {
            Some(t) => super::search::selection_actions(t, live),
            None => Vec::new(),
        },
        // Paste the next (Enter's); emptied.
        Target::Stack => {
            let left = live.paste_stack.left();
            if left == 0 {
                return Vec::new();
            }
            let clear = super::verbs::VERBS.iter().find(|v| {
                matches!(
                    (v.command)(),
                    crate::api::Command::Paste(crate::api::Paste::Clear)
                )
            });
            std::iter::once(Entry::Stack(left))
                .chain(clear.map(Entry::Verb))
                .collect()
        }
        Target::Marked => super::many::actions(st, live),
        Target::Row => Vec::new(),
    }
}

/// A row's actions as the menu lists them (none for a row that does nothing).
pub(super) fn of_row<'a>(e: &Entry<'_>, st: &'a State, live: &'a Live) -> Vec<Entry<'a>> {
    match target(e) {
        None | Some(Target::Row) => Vec::new(),
        Some(t) => of(&t, st, live),
    }
}

/// What a row's actions are called and drawn with, for the detail's list: (glyph, words, the
/// keys that do it from the list: Enter the first, the table's chord after).
pub(super) fn shown(e: &Entry<'_>, st: &State, live: &Live) -> Vec<(Icon, String, Vec<String>)> {
    let own = |i: usize, a: &Entry<'_>| -> Vec<String> {
        match (i, chord(a)) {
            (0, _) => vec!["\u{21b5}".into()],
            (_, Some(c)) => c.keys().iter().map(|k| (*k).to_string()).collect(),
            _ => super::shortcuts::of(a, &st.binds)
                .map(<[String]>::to_vec)
                .unwrap_or_default(),
        }
    };
    match target(e) {
        None => Vec::new(),
        Some(Target::Row) => vec![(glyph(e), label(e, st, live), own(0, e))],
        Some(t) => of(&t, st, live)
            .iter()
            .enumerate()
            .map(|(i, a)| (glyph(a), label(a, st, live), own(i, a)))
            .collect(),
    }
}

/// An action's words in the menu: a thing's own action by its name, a row's default by what
/// it does (Raycast's "Open Application", "Copy to Clipboard"). An action that asks first
/// says its question once armed ("Force quit Firefox?"). An app with a window open says what
/// Enter does then, "Go to window" (GNOME's), read from the windows open now.
pub(super) fn label(e: &Entry<'_>, st: &State, live: &Live) -> String {
    match e {
        Entry::Key(b, _) => b.what.clone(),
        Entry::WindowDo(w, d) => match super::arm::question(e) {
            Some(q) if super::arm::asked(st, e) => q,
            _ => d.title(w),
        },
        Entry::Dev(r) => match r {
            dev::Row::ProjectDo(..) => r.title(),
            dev::Row::Project(_) => "Open project".into(),
            dev::Row::Zed(_) => "Open in Zed".into(),
            dev::Row::Ssh(_) => "Connect in a terminal".into(),
            dev::Row::Herdr(_) => "Show workspace".into(),
        },
        Entry::AppAction(_, act) => act.name.clone(),
        Entry::App(a) if !app_windows(a, &live.windows).is_empty() => "Go to window".into(),
        Entry::App(_) => "Open".into(),
        Entry::AppNew(_) => "New window".into(),
        Entry::Window(_) => "Go to window".into(),
        Entry::Calc(a) if a.copy => "Copy answer".into(),
        Entry::Calc(_) => "Answer".into(),
        Entry::Run(_) => "Run".into(),
        Entry::Clip(_) => "Paste".into(),
        Entry::Thing(t) => plumb::verbs(t)
            .first()
            .map_or_else(String::new, |v| plumb::label(t, *v, live.editor.as_deref())),
        Entry::ThingDo(t, v) => plumb::label(t, *v, live.editor.as_deref()),
        Entry::AppDo(_, AppDo::ShowInFiles) => "Show in folder".into(),
        Entry::AppDo(_, AppDo::Hide(false)) => "Hide from Command".into(),
        Entry::AppDo(_, AppDo::Hide(true)) => "Show in Command".into(),
        Entry::Transform(t, _) => t.copy_title().into(),
        Entry::ClipDo(_, d) => d.title(),
        Entry::Port(_) => "Open in the browser".into(),
        Entry::PortDo(p, d) => d.title(p, super::arm::asked(st, e)),
        Entry::Container(_) | Entry::ContainerDo(..) if super::arm::asked(st, e) => {
            super::arm::question(e).unwrap_or_default()
        }
        Entry::Container(c) => super::running::container_default(c).title(),
        Entry::ContainerDo(_, d) => d.title(),
        Entry::Emoji(..) | Entry::Snippet(..) => "Paste".into(),
        Entry::EmojiCopy(_) => "Copy".into(),
        Entry::Web(_) => "Search the web".into(),
        Entry::Files(_) => "Search files".into(),
        Entry::File(_, true) => "Open folder".into(),
        Entry::File(..) => "Open".into(),
        Entry::FileDo(_, FileDo::CopyPath) => "Copy path".into(),
        Entry::FileDo(_, FileDo::Reveal) => "Show in folder".into(),
        Entry::OpenWith(_, a) => format!("Open with {}", a.name),
        Entry::SendTo(_, a) => format!("Send to {}", a.label),
        Entry::Process(p) if !super::running::endable(p) => "Tell me when it ends".into(),
        Entry::Process(p) if super::arm::asked(st, e) => format!("End {}?", p.name),
        Entry::Process(..) => "End process".into(),
        Entry::ProcessEnds(_) => "Tell me when it ends".into(),
        Entry::Setting(_) => "Open in Settings".into(),
        Entry::Switch(_) => "Switch".into(),
        Entry::Command(c) => match c.confirm() {
            Some(q) if super::arm::asked(st, e) => q.to_string(),
            _ => c.title(),
        },
        Entry::Verb(v) => v.title.into(),
        Entry::Clock(crate::clocks::Ask::Cancel(_)) => "End".into(),
        Entry::Clock(_) => "Start".into(),
        Entry::Quicklink(..) => "Open link".into(),
        Entry::Line(_) => "Choose".into(),
        Entry::Agent(_, None) => "Start session".into(),
        Entry::Agent(_, Some(_)) => "Resume session".into(),
        Entry::Back(_) => "Go back".into(),
        Entry::Stack(_) => "Paste the next".into(),
        Entry::Selection(t) => super::search::selection_default(t, live),
        Entry::Failed(why) => why.to_string(),
        Entry::Many(b) => b.label(super::arm::asked(st, e)),
        Entry::Pane(_, d) => super::pane::label(d, st.asking().map(|_| st.query.as_str())),
    }
}

/// A row's or an action's glyph (an app's own picture aside: `view::lead`).
pub(super) fn glyph(e: &Entry<'_>) -> Icon {
    match e {
        Entry::Key(..) => Icon::Keyboard,
        Entry::App(_) | Entry::AppAction(..) | Entry::Window(_) | Entry::AppNew(_) => {
            Icon::AppWindow
        }
        Entry::WindowDo(w, d) => d.icon(w),
        Entry::Calc(_) => Icon::Calculator,
        Entry::Agent(_, None) => Icon::Claude,
        Entry::Agent(_, Some(_)) => Icon::RotateCcw,
        Entry::Dev(r) => match r {
            dev::Row::Ssh(_) => Icon::Server,
            dev::Row::Zed(_) | dev::Row::ProjectDo(_, dev::ProjectDo::Zed) => Icon::Code,
            dev::Row::Herdr(_) => Icon::LayoutGrid,
            dev::Row::Project(_) | dev::Row::ProjectDo(_, dev::ProjectDo::Start) => Icon::Folder,
            dev::Row::ProjectDo(_, dev::ProjectDo::Terminal) => Icon::Terminal,
            dev::Row::ProjectDo(_, dev::ProjectDo::Claude) => Icon::Claude,
        },
        Entry::Line(_) => Icon::ChevronRight,
        // A clip by what it is (`plumb`: a link, a place, a colour…), else text (Raycast's and
        // Maccy's type marks).
        Entry::Clip(c) if c.is_image() => Icon::Image,
        Entry::Clip(c) => plumb::read(&c.preview, plumb::Read::Whole)
            .first()
            .map_or(Icon::Type, |t| t.kind().icon()),
        Entry::Thing(t) => t.kind().icon(),
        Entry::ThingDo(_, v) => plumb::icon(*v),
        Entry::AppDo(_, AppDo::ShowInFiles) => Icon::Folder,
        Entry::AppDo(_, AppDo::Hide(false)) => Icon::Ban,
        Entry::AppDo(_, AppDo::Hide(true)) => Icon::Plus,
        Entry::Snippet(..) | Entry::Stack(_) => Icon::Clipboard,
        Entry::Transform(crate::paste::Transform::Json, _) => Icon::Code,
        Entry::Transform(..) => Icon::Type,
        Entry::ClipDo(_, d) => d.icon(),
        Entry::Port(_) => Icon::Globe,
        Entry::PortDo(_, d) => d.icon(),
        Entry::Container(_) => Icon::Container,
        Entry::ContainerDo(_, d) => d.icon(),
        Entry::Emoji(..) => Icon::Smile,
        Entry::EmojiCopy(_) | Entry::FileDo(_, FileDo::CopyPath) => Icon::Copy,
        Entry::FileDo(_, FileDo::Reveal) => Icon::Folder,
        Entry::OpenWith(..) => Icon::AppWindow,
        Entry::SendTo(..) => Icon::Claude,
        Entry::Quicklink(..) | Entry::Web(_) => Icon::Globe,
        Entry::Files(_) => Icon::Search,
        Entry::File(path, dir) => Icon::file(&path.to_string_lossy(), *dir, None),
        Entry::Process(..) => Icon::Activity,
        Entry::ProcessEnds(_) => Icon::Bell,
        Entry::Failed(_) => Icon::Ban,
        Entry::Run(_) => Icon::Terminal,
        Entry::Setting(p) => p.icon(),
        Entry::Switch(w) => w.icon(),
        Entry::Clock(a) => {
            use crate::clocks::{Ask, Which};
            crate::panels::desk::clock_icon(match a {
                Ask::Timer(_) => Which::Timer,
                Ask::Alarm(..) | Ask::CancelAlarm(_) => Which::Alarm,
                Ask::Focus(_) => Which::Focus,
                Ask::Stopwatch | Ask::Lap => Which::Stopwatch,
                Ask::Pause(w) | Ask::Resume(w) | Ask::Cancel(w) => *w,
            })
        }
        Entry::Command(c) => c.icon(),
        Entry::Verb(v) => v.icon,
        Entry::Back(_) => Icon::ArrowLeft,
        Entry::Selection(_) => Icon::Type,
        Entry::Many(b) => b.icon(),
        Entry::Pane(_, d) => super::pane::glyph(d),
    }
}

/// The keys that run the menu's `i`th action `e`: Enter the first; else the table's chord for
/// it; else the user's own Hyprland shortcut for it (Super+Q for a window's Close); else Alt and its
/// number (`Key::Nth`, as in the list).
pub(super) fn keys<'b>(i: usize, e: &Entry<'_>, binds: &'b [crate::keymap::Bind]) -> Vec<&'b str> {
    const DIGITS: [&str; 9] = ["1", "2", "3", "4", "5", "6", "7", "8", "9"];
    match (i, chord(e)) {
        (0, _) => vec!["\u{21b5}"],
        (_, Some(c)) => c.keys().to_vec(),
        _ => match super::shortcuts::of(e, binds) {
            Some(k) => k.iter().map(String::as_str).collect(),
            None if i < DIGITS.len() => vec!["Alt", DIGITS[i]],
            None => Vec::new(),
        },
    }
}
