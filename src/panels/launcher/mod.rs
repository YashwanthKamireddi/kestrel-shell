//! Launcher: type to find an app, an open window, an app's action or a file used lately.
//! Prefixes switch mode: `=` maths, `>` run a command,
//! `:` clipboard history, `.` emoji, `?` web search, `/` files, `!` running processes, `;`
//! saved texts (`[[snippets]]`, pasted into the app in front).
//! `/` lists the home folder's files once (`services::search::list`) and every keystroke
//! narrows and ranks that list in memory: every word in the name, best first (`rank_files`).
//! Space on a file shows it in Quick Look (`super::quicklook`) in the results' place, as a
//! file browser's Space does; Space or Esc takes it away, and typing on goes on with the
//! query, the space kept (so a second word still narrows).

mod calc;
mod convert;
mod search;
mod update;
mod view;
pub use calc::*;
pub use convert::Answer;
pub use search::*;
pub use update::*;
pub use view::*;

use super::clipboard::{Clip, clip_copy, clip_list};
use super::cx::Cx;
use crate::services::compositor::Action;
use crate::services::{apps, icons};
use crate::theme::tok;
use crate::theme::{self, text};
use crate::ui::{self, Icon};
use kestrel_runtime::Task;
use std::collections::HashMap;
use std::path::PathBuf;

const MAX_RESULTS: usize = 8;
/// A result row and the gap under it.
const STEP: f32 = 50.0;
/// Quick Look's card: as wide as the results, as tall as a full list of them.
const LOOK_W: f32 = tok::PANEL_L - 2.0 * tok::L;
const LOOK_H: f32 = MAX_RESULTS as f32 * STEP - tok::XXS;

#[derive(Default)]
pub struct State {
    pub query: String,
    pub selected: usize,
    /// The arrows have been used since opening: until then (and while nothing is typed) no
    /// row is highlighted.
    touched: bool,
    /// The pointer chose the selection (so leaving the rows hides it again).
    by_pointer: bool,
    apps: Vec<apps::App>,
    /// Launch counts, for ordering.
    counts: HashMap<String, u32>,
    /// Clipboard history, loaded when `:` is typed.
    clips: Option<Vec<Clip>>,
    /// File search results for the query they were found for.
    files: (String, Vec<PathBuf>),
    /// The home folder's files, listed once when `/` is first typed after opening.
    listed: Option<std::sync::Arc<Vec<crate::services::search::Listed>>>,
    /// The listing is on its way.
    listing: bool,
    /// The query when Space opened Quick Look: typing on means the space was a space.
    spaced: Option<String>,
    /// A script's choice (`kestrel dmenu`): its question number, its lines and what it asks.
    pub dmenu: Option<(u64, Vec<String>, String)>,
    /// Files used lately (the desktop's recently-used list), newest first: read off the UI
    /// thread each time the launcher opens.
    recent: Vec<PathBuf>,
    /// This user's processes (pid, name, KiB) for a `!` query, read off the UI thread, and
    /// the name they were read for.
    procs: (String, Vec<(u32, String, u64)>),
    /// The query's first word is a program on PATH (offered as a command to run).
    exe: bool,
    /// The programs on PATH, by name: read off the UI thread with the apps (a keystroke
    /// looked in every PATH folder for its first word).
    programs: std::sync::Arc<std::collections::HashSet<String>>,
    /// A process asked to end once (the next press on it ends it, as the monitor asks).
    armed: Option<u32>,
    /// A command asked once ("Restart?"): the next press on it does it.
    armed_command: Option<Command>,
    /// A window's actions shown instead of the results (Ctrl+K or a right click on its row,
    /// as Raycast's action panel): its address, and the query and row to go back to. What is
    /// typed meanwhile narrows the actions.
    actions: Option<(String, String, usize)>,
    /// A window action asked once ("Force quit Firefox?"): the next press on it does it.
    armed_do: Option<super::window_menu::Do>,
    /// The time zones conversions know (read off the UI thread when the launcher first opens).
    zones: convert::Zones,
    /// The exchange rates kept (from disk, then the bank at most daily).
    rates: Option<crate::services::rates::Rates>,
    /// Why no rates could be read (shown only while none are kept).
    rates_error: Option<String>,
    /// The bank was asked since the launcher opened (asked once per opening at most).
    rates_asked: bool,
    /// Quick Look on the selected file.
    look: super::quicklook::Look,
}

const EMOJI: &str = include_str!("../../../assets/emoji.txt");
const SEARCH_URL: &str = "https://duckduckgo.com/?q=";

#[derive(Clone, Debug)]
pub enum Message {
    /// The pointer left the rows.
    LeaveRows,
    /// The pointer came onto a row: it becomes the selection.
    Hover(usize),
    /// A window row's actions (a right click on row `i`; None: the selected row).
    Actions(Option<usize>),
    Query(String),
    Move(i32),
    Submit,
    Launch(usize),
    Clips(Vec<Clip>),
    /// The home folder's files, listed off the UI thread.
    Listed(std::sync::Arc<Vec<crate::services::search::Listed>>),
    /// Files used lately, read in the background.
    Recent(Vec<PathBuf>),
    /// Processes found for a name (see `State::procs`).
    Procs(String, Vec<(u32, String, u64)>),
    /// The installed apps, read in the background.
    Apps(Vec<apps::App>),
    /// The programs on PATH, read in the background.
    Programs(std::sync::Arc<std::collections::HashSet<String>>),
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
    /// Esc with Quick Look shown: away.
    LookAway,
    /// A Quick Look preview is ready.
    Looked(std::sync::Arc<super::quicklook::Preview>),
}

/// Reads the installed apps (every .desktop file: ~30 ms) and the programs on PATH off the
/// UI thread.
pub fn reload() -> Task<Message> {
    Task::batch([
        Task::perform(
            async {
                tokio::task::spawn_blocking(apps::load)
                    .await
                    .unwrap_or_default()
            },
            Message::Apps,
        ),
        Task::perform(
            async {
                tokio::task::spawn_blocking(programs)
                    .await
                    .unwrap_or_default()
            },
            |p| Message::Programs(std::sync::Arc::new(p)),
        ),
    ])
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
    /// A clipboard history entry.
    Clip(&'a Clip),
    Emoji(&'a str, &'a str),
    Web(String),
    File(PathBuf),
    Process(u32, String, u64),
    /// A Settings page.
    Setting(crate::panels::settings::Page),
    /// A system switch to flip (Wi-Fi, Do not disturb, night light…).
    Switch(Switch),
    /// Something to do in the system (open a panel, lock, connect a device…).
    Command(Command),
    /// A timer, the stopwatch or an alarm to start ("timer 25m", "stopwatch", "alarm 7:30").
    Clock(crate::clocks::Ask),
    /// A saved text (`;`), pasted into the app in front.
    Snippet(&'a crate::config::Snippet),
    /// One of a script's lines (`kestrel dmenu`): Enter answers with it.
    Line(&'a str),
}

/// What the launcher asks of the shell (`Action` here is the compositor's).
type Act = super::action::Action<Message>;

fn load_counts() -> HashMap<String, u32> {
    crate::state::get(|s| {
        s.launcher
            .launches
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect()
    })
}

fn save_counts(c: &HashMap<String, u32>) {
    crate::state::update(|s| {
        s.launcher.launches = c.iter().map(|(k, v)| (k.clone(), *v)).collect()
    });
}

/// The launcher opens; `windows` are the classes of the windows open now (their icons are
/// prepared for the window rows).
pub fn open(st: &mut State, windows: Vec<String>) -> Act {
    st.query.clear();
    st.selected = 0;
    st.touched = false;
    // The list it has shows at once; it is read again in the background (an app installed
    // since appears a moment later). Reading it here cost ~30 ms before the first frame.
    st.counts = load_counts();
    st.clips = None;
    st.files = (String::new(), Vec::new());
    // Listed again on the first `/` of this opening, so new files are found.
    st.listed = None;
    st.listing = false;
    st.spaced = None;
    st.rates_asked = false;
    st.actions = None;
    st.armed_do = None;
    st.look.close();
    let mut tasks = Vec::new();
    // What conversions need, read once: the time zones' places and the rates kept on disk.
    if st.zones.places.is_empty() {
        tasks.push(Task::perform(
            async {
                tokio::task::spawn_blocking(|| {
                    (
                        std::sync::Arc::new(convert::read_places()),
                        jiff::tz::TimeZone::try_system().ok(),
                    )
                })
                .await
                .unwrap_or_default()
            },
            |(p, local)| Message::Places(p, local),
        ));
    }
    if st.rates.is_none() {
        tasks.push(Task::perform(
            async {
                tokio::task::spawn_blocking(crate::services::rates::cached)
                    .await
                    .ok()
                    .flatten()
            },
            Message::KeptRates,
        ));
    }
    // The files used lately are read again too (the list shown meanwhile is the last one).
    let recent = Task::perform(
        async {
            tokio::task::spawn_blocking(crate::services::recent::files)
                .await
                .unwrap_or_default()
        },
        Message::Recent,
    );
    let icons = warm(windows, true).discard();
    tasks.extend([reload(), recent, icons]);
    Act::Run(Task::batch(tasks))
}

// --- Web, files, processes -------------------------------------------------------------------

// --- Calculator ---------------------------------------------------------------------------

/// `path` found with `/`, the arrows on it and in Quick Look (the screen pictures).
#[cfg(test)]
pub(crate) fn looking_at(st: &mut State, path: PathBuf) {
    let q = format!(
        "/{}",
        path.file_name().unwrap_or_default().to_string_lossy()
    );
    st.query = q.clone();
    st.files = (q, vec![path.clone()]);
    st.selected = 0;
    st.touched = true;
    st.look.now(path, LOOK_W, LOOK_H);
}

#[cfg(test)]
mod tests {
    use super::calc;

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

    /// A quick switch's row says whether it is on, and with what only while on.
    #[test]
    fn switch_status() {
        use super::status_text;
        assert_eq!(status_text(false, Some("Home")), "Off");
        assert_eq!(status_text(true, None), "On");
        assert_eq!(status_text(true, Some("")), "On");
        assert_eq!(status_text(true, Some("Home")), "On \u{b7} Home");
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

    fn names(st: &State) -> Vec<String> {
        entries(st, &Live::default())
            .iter()
            .map(|e| match e {
                Entry::App(a) => format!("app:{}", a.name),
                Entry::Window(w) => format!("window:{}", w.title),
                Entry::WindowDo(w, d) => format!("do:{}", d.title(w)),
                Entry::AppAction(a, act) => format!("action:{}:{}", a.name, act.name),
                Entry::Calc(v) => format!("calc:{}", v.text),
                Entry::Run(c) => format!("run:{c}"),
                Entry::Web(t) => format!("web:{t}"),
                Entry::Clip(c) => format!("clip:{}", c.preview),
                Entry::Emoji(e, _) => format!("emoji:{e}"),
                Entry::Snippet(sn) => format!("snippet:{}", sn.name),
                Entry::Line(l) => format!("line:{l}"),
                Entry::File(p) => format!("file:{}", p.display()),
                Entry::Process(_, n, _) => format!("process:{n}"),
                Entry::Setting(p) => format!("setting:{}", p.name()),
                Entry::Switch(w) => format!("switch:{}", w.name()),
                Entry::Command(c) => format!("command:{}", c.title()),
                Entry::Clock(a) => format!("clock:{a:?}"),
            })
            .collect()
    }

    #[test]
    fn nothing_typed_lists_the_most_used_apps_first() {
        let mut st = with_apps();
        st.counts.insert("kitty.desktop".into(), 9);
        st.counts.insert("code.desktop".into(), 3);
        let n = names(&st);
        assert_eq!(n[0], "app:kitty");
        assert_eq!(n[1], "app:Visual Studio Code");
        assert!(n.len() <= MAX_RESULTS);
        assert!(
            !n.iter().any(|e| e.starts_with("web:")),
            "no web search for nothing"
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
        match update(&mut st, Message::Submit, &Live::default()) {
            Act::Many(v) => assert!(matches!(
                v.as_slice(),
                [Act::Close, Act::Command(c)] if c == "timer 1h30"
            )),
            _ => panic!("not started"),
        }
    }

    #[test]
    fn emoji_words_match_without_their_last_letter() {
        let mut st = State::default();
        query(&mut st, ".smile");
        let n = names(&st);
        assert!(!n.is_empty());
        assert!(n.contains(&"emoji:🙂".to_string()), "{n:?}");
        assert!(n.len() <= MAX_RESULTS);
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
        assert_eq!(names(&st).len(), MAX_RESULTS);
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
        let live = Live {
            snippets: vec![
                crate::config::Snippet {
                    name: "addr".into(),
                    text: "221B Baker Street".into(),
                },
                crate::config::Snippet {
                    name: "sig".into(),
                    text: "Thanks, {date}".into(),
                },
            ],
            ..Live::default()
        };
        let st = State {
            query: ";baker".into(),
            ..State::default()
        };
        let found: Vec<String> = entries(&st, &live)
            .iter()
            .filter_map(|e| match e {
                Entry::Snippet(sn) => Some(sn.name.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(found, ["addr"]);
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();
        assert_eq!(live.snippets[1].expanded(), format!("Thanks, {today}"));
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
        let mut st = with_apps();
        let _ = update(&mut st, Message::Move(1), &Live::default());
        assert_eq!(st.selected, 0, "down: the top");
        let mut st = with_apps();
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
    fn urls_encode_everything_but_the_safe_letters() {
        assert_eq!(encode("a b"), "a+b");
        assert_eq!(encode("Az09-_.~"), "Az09-_.~");
        assert_eq!(encode("é/?"), "%C3%A9%2F%3F");
    }
}

#[cfg(test)]
mod path_tests {
    use super::pasted_path;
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
        assert!(pasted_path("/no/such/thing/here").is_none());
        assert!(pasted_path("firefox").is_none());
        assert_eq!(percent_decode("/a%20b/c%25"), "/a b/c%");
    }
}
