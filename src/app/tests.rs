//! The shell's own state, without a screen: panels opening, switching and closing, and
//! notifications coming, going and showing as banners. (DMS's rule: test services and state,
//! never layout. How things look is the screen checks' job, `screens.rs`.)

use super::*;
use crate::panels::PanelSpec;
use crate::panels::action::Note;
use crate::services::notifications::{Event, Notification};

const SCREEN_W: f32 = 1920.0;
const SCREEN_H: f32 = 1080.0;

/// A screen kestrel was told about, as the compositor would tell it.
pub(crate) fn output(n: u32, name: &str) -> Output {
    let id = OutputId::for_tests(n);
    Output {
        id,
        info: kestrel_runtime::OutputInfo {
            id,
            name: name.into(),
            description: None,
            scale_factor: 1,
            logical_size: Some((SCREEN_W as i32, SCREEN_H as i32)),
            make: String::new(),
            model: String::new(),
        },
        name: name.into(),
        size: Size::new(SCREEN_W, SCREEN_H),
        overlay: SurfaceId::unique(),
        bar: SurfaceId::unique(),
        bar_plan: None,
        surfaces: Vec::new(),
        reserves: Vec::new(),
        plan: None,
        under: false,
        island_w: 0.0,
        island_rest: 0.0,
    }
}

/// The shell as started (the defaults: tests never read the user's config), on two screens, with
/// nothing in the notification list and alert sounds off (a test never plays one).
pub(crate) fn app() -> App {
    let (mut app, _) = boot();
    app.config = Config::default();
    app.config.notifications.sound = false;
    app.config.sound.screenshot = false;
    app.switches.dnd = false;
    app.notes.list.clear();
    app.outputs = vec![output(1, "DP-1"), output(2, "DP-2")];
    app.hypr.focused_monitor = "DP-1".into();
    app
}

fn screen(n: u32) -> OutputId {
    OutputId::for_tests(n)
}

/// A bar button's place at `x`.
fn button(x: f32) -> Rectangle {
    Rectangle {
        x,
        y: 0.0,
        width: 30.0,
        height: tok::BAR,
    }
}

fn open_kind(app: &App) -> Option<(PanelKind, OutputId)> {
    app.panel
        .as_ref()
        .filter(|p| p.open)
        .map(|p| (p.kind, p.output))
}

fn note(id: u32, app_name: &str) -> Notification {
    Notification {
        desktop: String::new(),
        id,
        app: app_name.into(),
        app_icon: String::new(),
        summary: format!("Message {id}"),
        body: String::new(),
        actions: Vec::new(),
        image: None,
        urgency: 1,
        timeout: -1,
        time: std::time::SystemTime::now(),
        sound: Default::default(),
        replaced: false,
        resident: false,
        progress: false,
        transient: false,
        category: String::new(),
        own: crate::services::notifications::Own::None,
        sender: String::new(),
        reply: None,
    }
}

fn add(app: &mut App, n: Notification) {
    app.notify(Event::Added(Box::new(n)));
}

fn ids(app: &App) -> Vec<u32> {
    app.notes.list.iter().map(|n| n.id).collect()
}

fn toast_ids(app: &App) -> Vec<u32> {
    app.toasts.iter().map(|t| t.id).collect()
}

/// An "Open with" question, as the portal asks it.
fn ask(id: u64) -> crate::services::appchooser::Ask {
    crate::services::appchooser::Ask {
        id,
        app_id: String::new(),
        choices: vec!["org.gnome.Loupe".into()],
        last: None,
        what: "a.png".into(),
        content_type: "image/png".into(),
    }
}

// --- panels ------------------------------------------------------------------------------------

#[test]
fn a_toggle_opens_the_panel_under_its_button() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Power, screen(1), button(900.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Power, screen(1))));
}

/// The Desk on one of its pages: `toggle notifications` (Super+N) opens it there, the same
/// again closes it, another page's name moves it there (it stays open).
fn desk_at(app: &mut App, page: crate::panels::desk::DeskPage) {
    let _ = super::dispatch::panels::control_at(app, page, screen(1), button(1800.0));
}

#[test]
fn the_same_toggle_again_closes_it() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Power, screen(1), button(900.0));
    let _ = app.toggle(PanelKind::Power, screen(1), button(900.0));
    assert!(app.panel.is_none());
}

#[test]
fn another_panel_replaces_the_open_one() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Desk, screen(1), button(900.0));
    let _ = app.toggle(PanelKind::Power, screen(1), button(1800.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Power, screen(1))));
}

#[test]
fn the_same_panel_from_another_screen_moves_there() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Power, screen(1), button(900.0));
    let _ = app.toggle(PanelKind::Power, screen(2), button(900.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Power, screen(2))));
}

#[test]
fn a_screen_kestrel_does_not_know_opens_nothing() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Power, screen(9), button(900.0));
    assert!(app.panel.is_none());
}

#[test]
fn a_question_on_screen_is_answered_when_another_panel_takes_its_place() {
    let mut app = app();
    crate::panels::open_with::begin(&mut app.panels.open_with, ask(7));
    let _ = app.open_panel(PanelKind::OpenWith, screen(1), button(900.0));
    assert!(app.panels.open_with.ask.is_some());
    let _ = app.toggle(PanelKind::Power, screen(1), button(900.0));
    assert!(
        app.panels.open_with.ask.is_none(),
        "the app that asked hears \"cancelled\""
    );
    assert_eq!(open_kind(&app), Some((PanelKind::Power, screen(1))));
}

#[test]
fn closing_answers_the_question_too() {
    let mut app = app();
    crate::panels::open_with::begin(&mut app.panels.open_with, ask(8));
    let _ = app.open_panel(PanelKind::OpenWith, screen(1), button(900.0));
    let _ = app.close();
    assert!(app.panels.open_with.ask.is_none());
    assert!(app.panel.is_none());
}

#[test]
fn a_question_is_kept_while_its_own_panel_moves_screens() {
    let mut app = app();
    crate::panels::open_with::begin(&mut app.panels.open_with, ask(9));
    let _ = app.open_panel(PanelKind::OpenWith, screen(1), button(900.0));
    let _ = app.open_panel(PanelKind::OpenWith, screen(2), button(900.0));
    assert!(app.panels.open_with.ask.is_some());
}

#[test]
fn opening_the_list_marks_everything_read_and_takes_the_banners() {
    use crate::panels::desk::DeskPage;
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    add(&mut app, note(2, "Mail"));
    assert!(app.notes.unread);
    assert_eq!(app.notes.unseen, 2);
    assert_eq!(app.toasts.len(), 2);
    desk_at(&mut app, DeskPage::Notifications);
    assert_eq!(open_kind(&app), Some((PanelKind::Desk, screen(1))));
    assert!(app.desk_on(DeskPage::Notifications));
    assert!(!app.notes.unread);
    assert_eq!(app.notes.unseen, 0);
    assert!(app.toasts.is_empty());
    // Another page's key moves the Desk there; the same key again closes it.
    desk_at(&mut app, DeskPage::Now);
    assert!(app.desk_on(DeskPage::Now));
    desk_at(&mut app, DeskPage::Now);
    assert!(app.panel.is_none());
}

/// Every panel the Desk took in still answers to its name: `toggle notifications` (the user's
/// Super+N), `media` (Super+M), `calendar`, `weather`, `agents`, `airpods`, and the island's
/// dashboard (`island`, `dashboard`) open the Desk on their page.
#[test]
fn the_folded_panels_names_open_the_desk_on_their_page() {
    use crate::panels::desk::DeskPage;
    for (name, page) in [
        ("notifications", DeskPage::Notifications),
        ("media", DeskPage::Now),
        ("calendar", DeskPage::Calendar),
        ("weather", DeskPage::Weather),
        ("island", DeskPage::Calendar),
        ("dashboard", DeskPage::Calendar),
        ("agents", DeskPage::Agents),
        ("airpods", DeskPage::AirPods),
        ("privacy", DeskPage::Privacy),
    ] {
        assert_eq!(
            crate::panels::registry::named(name),
            Some(crate::api::Route::Desk(page)),
            "{name}"
        );
    }
}

#[test]
fn the_list_stays_with_its_last_notification_gone() {
    use crate::panels::desk::DeskPage;
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    desk_at(&mut app, DeskPage::Notifications);
    let _ = super::update(
        &mut app,
        Message::Panel(crate::panels::Message::Notifications(
            crate::panels::notifications::Message::Dismiss(1),
        )),
    );
    assert!(app.notes.list.is_empty());
    assert!(
        app.desk_on(DeskPage::Notifications),
        "the page shows its empty state; the Desk holds more than the list"
    );
}

#[test]
fn level_popups_stay_away_while_their_home_is_open() {
    let mut app = app();
    app.say(Said::Volume);
    assert!(app.osd.is_some());
    app.hide_osd();
    // Another panel hangs under the band: the island's level still shows.
    let _ = app.toggle(PanelKind::Power, screen(1), button(900.0));
    app.say(Said::Volume);
    assert!(app.osd.is_some());
    app.hide_osd();
    let _ = app.toggle(PanelKind::Desk, screen(1), button(900.0));
    app.say(Said::Volume);
    assert!(app.osd.is_none(), "the Desk shows the level itself");
}

// --- notifications -----------------------------------------------------------------------------

#[test]
fn a_new_notification_goes_on_top_with_a_banner() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    add(&mut app, note(2, "Chat"));
    assert_eq!(ids(&app), [1, 2], "oldest first: the newest is the last");
    assert_eq!(toast_ids(&app), [1, 2]);
    assert_eq!(app.toast_last, Some(2));
}

#[test]
fn an_update_changes_a_notification_where_it_is() {
    let mut app = app();
    add(&mut app, note(1, "Downloads"));
    add(&mut app, note(2, "Mail"));
    let mut n = note(1, "Downloads");
    n.body = "80%".into();
    n.replaced = true;
    add(&mut app, n);
    assert_eq!(ids(&app), [1, 2], "kept in its place");
    assert_eq!(app.notes.list[0].body, "80%");
}

#[test]
fn the_same_id_sent_again_as_new_moves_to_the_top() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    add(&mut app, note(2, "Mail"));
    add(&mut app, note(1, "Mail"));
    assert_eq!(ids(&app), [2, 1]);
    assert_eq!(toast_ids(&app), [2, 1], "one banner per notification");
}

#[test]
fn the_list_keeps_the_newest_fifty() {
    let mut app = app();
    for i in 1..=55 {
        add(&mut app, note(i, "Spam"));
    }
    assert_eq!(app.notes.list.len(), 50);
    assert_eq!(app.notes.list[0].id, 6);
    assert_eq!(app.notes.list[49].id, 55);
    assert_eq!(app.toasts.len(), 3, "three banners at most");
    assert_eq!(toast_ids(&app), [53, 54, 55]);
}

#[test]
fn a_muted_app_is_dropped() {
    let mut app = app();
    app.config.notifications.muted = vec!["Spam".into()];
    add(&mut app, note(1, "Spam"));
    assert!(app.notes.list.is_empty());
    assert!(app.toasts.is_empty());
    assert!(!app.notes.unread);
}

/// The spec's `transient` hint: it shows as a banner, but is never kept in the list (nor in the
/// history, which saves the list), and goes with its banner.
#[test]
fn a_transient_notification_is_shown_but_never_kept() {
    let mut app = app();
    let mut n = note(1, "Volume");
    n.transient = true;
    add(&mut app, n);
    assert!(app.notes.list.is_empty(), "never in the list");
    assert_eq!(toast_ids(&app), [1], "its banner shows");
    assert!(app.shown_note(1).is_some(), "the banner has its card");
    assert!(!app.notes.unread, "nothing new left in the list");
    let dismiss = crate::panels::notifications::Message::Dismiss(1);
    let _ = super::update(
        &mut app,
        Message::Panel(crate::panels::Message::Notifications(dismiss)),
    );
    assert!(app.notes.passing.is_empty(), "gone with its banner");
    assert!(app.shown_note(1).is_none());
}

/// The same words again within two seconds of the same one still shown: one card, its banner
/// kept (no second one), and the newest id, which its app knows.
#[test]
fn an_identical_burst_is_folded_into_one() {
    let mut app = app();
    let same = |id: u32| {
        let mut n = note(id, "Chat");
        n.summary = "Ana".into();
        n.body = "hi".into();
        n
    };
    add(&mut app, same(1));
    add(&mut app, same(2));
    assert_eq!(ids(&app), [2], "one card");
    assert_eq!(toast_ids(&app), [2], "no second banner");
    assert_eq!(app.notes.unseen, 1, "counted once");
    // Other words, or the same ones later than two seconds, are their own.
    let mut other = same(3);
    other.body = "there?".into();
    add(&mut app, other);
    let mut later = same(4);
    later.time += std::time::Duration::from_secs(3);
    add(&mut app, later);
    assert_eq!(ids(&app), [2, 3, 4]);
}

/// "Mute for 1 hour": the app is dropped until its time, then heard again by itself; any other
/// choice on the card ends it.
#[test]
fn a_timed_mute_drops_until_it_lapses() {
    let mut app = app();
    let _ = app.note(Note::AppRule("Timed".into(), 3));
    add(&mut app, note(1, "Timed"));
    assert!(app.notes.list.is_empty(), "muted for now");
    let now = crate::clocks::unix_now();
    crate::state::update(|s| {
        s.muted_until.insert("Lapsed".into(), now - 1);
    });
    app.lapse_mutes();
    assert!(crate::state::get(|s| !s.muted_until.contains_key("Lapsed")));
    assert!(crate::state::get(|s| s.muted_until.contains_key("Timed")));
    add(&mut app, note(2, "Lapsed"));
    assert_eq!(ids(&app), [2], "heard again");
    let _ = app.note(Note::AppRule("Timed".into(), 0));
    add(&mut app, note(3, "Timed"));
    assert_eq!(ids(&app), [2, 3]);
}

#[test]
fn a_quiet_app_is_listed_without_a_banner() {
    let mut app = app();
    app.config.notifications.quiet = vec!["Steam".into()];
    add(&mut app, note(1, "Steam"));
    assert_eq!(ids(&app), [1]);
    assert!(app.toasts.is_empty());
    assert!(app.notes.unread);
    // Unless it is urgent.
    let mut n = note(2, "Steam");
    n.urgency = 2;
    add(&mut app, n);
    assert_eq!(toast_ids(&app), [2]);
}

/// Do not disturb holds banners whatever the sender says: an app marking its message urgent
/// waits in the list (chat apps mark everything urgent); kestrel's own urgent ones and the apps
/// let through by name come through (POWER-USERS U5).
#[test]
fn do_not_disturb_lets_through_only_what_kestrel_decides() {
    let mut app = app();
    app.switches.dnd = true;
    add(&mut app, note(1, "Mail"));
    assert_eq!(ids(&app), [1]);
    assert!(app.toasts.is_empty());
    let mut chat = note(2, "Chat");
    chat.urgency = 2;
    add(&mut app, chat);
    assert!(
        app.toasts.is_empty(),
        "the sender's urgency does not decide"
    );
    let mut battery = note(3, "kestrel");
    battery.urgency = 2;
    add(&mut app, battery);
    assert_eq!(toast_ids(&app), [3], "kestrel's own urgent one comes");
    app.config.notifications.through = vec!["Phone".into()];
    add(&mut app, note(4, "Phone"));
    assert_eq!(toast_ids(&app), [3, 4], "an app let through by name comes");
}

/// A focus session holds banners as Do not disturb does, but lets an agent's "needs you"
/// through; Do not disturb itself is never touched, so it is as it was after the session.
#[test]
fn a_focus_session_holds_banners_but_not_an_agent_that_needs_you() {
    use crate::clocks::{Ask, Which};
    let mut app = app();
    app.clock(&Ask::Focus(50 * 60_000));
    assert!(app.focusing());
    add(&mut app, note(1, "Mail"));
    assert_eq!(ids(&app), [1]);
    assert!(app.toasts.is_empty());
    let mut agent = note(2, "kestrel");
    agent.actions = vec![("kestrel-agent:s1".into(), "Show".into())];
    agent.own = crate::services::notifications::Own::AgentWaiting;
    // A finished or failed turn's notice, its button the same, stays held.
    let mut done = note(4, "kestrel");
    done.actions = agent.actions.clone();
    done.own = crate::services::notifications::Own::AgentDone;
    add(&mut app, done);
    assert!(
        app.toasts.is_empty(),
        "a finished turn waits like any other"
    );
    add(&mut app, agent);
    assert_eq!(toast_ids(&app), [2], "needs you comes through");
    assert!(!app.switches.dnd, "Do not disturb is left as it was");
    app.clock(&Ask::Cancel(Which::Focus));
    assert!(!app.focusing());
    add(&mut app, note(3, "Mail"));
    assert_eq!(toast_ids(&app), [2, 3]);
    // Its end: the break card, saying what it came after.
    app.clock(&Ask::Focus(1_000));
    app.clocks.focus.as_mut().unwrap().end = 0;
    app.clocks_due();
    assert!(!app.focusing());
    let f = app.flash.as_ref().expect("the break card");
    assert_eq!(f.detail, "1\u{202f}s of focus");
}

#[test]
fn a_fullscreen_app_is_not_interrupted() {
    let mut app = app();
    app.hypr.fullscreen = vec!["DP-1".into()];
    add(&mut app, note(1, "Mail"));
    assert!(app.toasts.is_empty());
    assert!(app.notes.unread, "it waits in the list");
    let mut n = note(2, "Phone");
    n.urgency = 2;
    add(&mut app, n);
    assert_eq!(toast_ids(&app), [2]);
}

#[test]
fn a_shared_screen_holds_banners_but_not_urgent_ones() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    assert_eq!(toast_ids(&app), [1]);
    // Sharing starts (an app gets the screen): the banner already out goes back into the list.
    let _ = super::update(&mut app, Message::ScreenShared(vec!["Brave".into()]));
    assert!(app.toasts.is_empty());
    add(&mut app, note(2, "Mail"));
    assert!(app.toasts.is_empty(), "it waits in the list");
    assert_eq!(ids(&app), [1, 2]);
    let mut n = note(3, "Phone");
    n.urgency = 2;
    add(&mut app, n);
    let _ = super::update(&mut app, Message::Tick);
    assert_eq!(toast_ids(&app), [3]);
    // A mirror counts too; the switch off lets banners out again.
    let _ = super::update(&mut app, Message::ScreenShared(Vec::new()));
    app.hypr.mirrored = true;
    add(&mut app, note(4, "Mail"));
    assert_eq!(toast_ids(&app), [3]);
    app.config.notifications.quiet_while_sharing = false;
    add(&mut app, note(5, "Mail"));
    assert_eq!(toast_ids(&app), [3, 5]);
}

#[test]
fn only_units_failing_after_start_are_told_and_go_when_fixed() {
    use crate::services::housekeeping::Failed;
    let unit = |u: &str| Failed {
        unit: u.into(),
        description: format!("{u} service"),
    };
    let mut app = app();
    // Failed before the shell started: remembered, never told.
    let _ = app.failed_units(vec![unit("tumblerd.service")]);
    assert!(app.notes.list.is_empty());
    let _ = app.failed_units(vec![unit("syncthing.service"), unit("tumblerd.service")]);
    assert_eq!(app.notes.list.len(), 1);
    assert_eq!(
        app.notes.list[0].summary,
        "syncthing.service service failed"
    );
    assert_eq!(
        app.notes.list[0].actions[0].0,
        "kestrel-log:syncthing.service"
    );
    // The same list again: nothing new.
    let _ = app.failed_units(vec![unit("syncthing.service"), unit("tumblerd.service")]);
    assert_eq!(app.notes.list.len(), 1);
    // Restarted: its notice goes.
    let _ = app.failed_units(vec![unit("tumblerd.service")]);
    assert!(app.notes.list.is_empty());
}

#[test]
fn a_replaced_kernel_is_told_once_a_boot_and_its_restart_only_asks() {
    use crate::services::upgrade::Kernel;
    let k = Kernel {
        running: "7.3.6-3-cachyos".into(),
        package: Some("linux-cachyos".into()),
        installed: Some("7.3.7-1-cachyos".into()),
    };
    let mut first = app();
    let _ = first.restart_needed(None);
    assert!(first.notes.list.is_empty());
    let _ = first.restart_needed(Some(&k));
    assert_eq!(first.notes.list.len(), 1);
    let n = &first.notes.list[0];
    assert_eq!(n.summary, "Restart to finish the update");
    assert!(
        n.body
            .starts_with("linux-cachyos was updated to 7.3.7-1-cachyos.")
    );
    assert_eq!(n.actions[0].0, "kestrel-restart");
    // A shell restarted in the same boot: not told again.
    let mut again = app();
    let _ = again.restart_needed(Some(&k));
    assert!(again.notes.list.is_empty());
    // The restart button arms the power menu's Restart; it does not restart.
    let mut st = crate::panels::power::State::default();
    let _ = crate::panels::power::update(
        &mut st,
        crate::panels::power::Message::Arm(crate::panels::power::Action::Restart),
    );
    assert!(st.armed.is(&crate::panels::power::Action::Restart));
    // The kernel back: the notice goes.
    let _ = first.restart_needed(None);
    assert!(first.notes.list.is_empty());
}

#[test]
fn with_the_list_open_nothing_is_unread() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    desk_at(&mut app, crate::panels::desk::DeskPage::Notifications);
    add(&mut app, note(2, "Mail"));
    assert_eq!(ids(&app), [1, 2]);
    assert!(!app.notes.unread);
    assert_eq!(app.notes.unseen, 0);
    assert!(app.toasts.is_empty(), "the list shows it, not a banner");
}

#[test]
fn banners_last_as_the_app_asks_within_limits() {
    let mut app = app();
    let secs = |app: &App, id| {
        app.toasts
            .iter()
            .find(|t| t.id == id)
            .map(|t| t.secs.as_secs())
    };
    let mut n = note(1, "A");
    n.timeout = 10_000;
    add(&mut app, n);
    let mut n = note(2, "A");
    n.timeout = 500;
    add(&mut app, n);
    let mut n = note(3, "A");
    n.timeout = 600_000;
    add(&mut app, n);
    assert_eq!(secs(&app, 1), Some(10));
    assert_eq!(secs(&app, 2), Some(2), "never too short to read");
    assert_eq!(secs(&app, 3), Some(30), "never stays for good");
    app.toasts.clear();
    app.config.notifications.banner = 7;
    add(&mut app, note(4, "A"));
    assert_eq!(
        secs(&app, 4),
        Some(7),
        "the app did not say: the user's setting"
    );
    app.config.notifications.banner = 0;
    add(&mut app, note(5, "A"));
    assert_eq!(secs(&app, 5), Some(2));
    let mut n = note(6, "A");
    n.urgency = 2;
    add(&mut app, n);
    assert_eq!(secs(&app, 6), Some(3600), "urgent stays until dealt with");
}

#[test]
fn a_notification_closed_by_its_app_goes_with_its_banner() {
    let mut app = app();
    add(&mut app, note(1, "A"));
    add(&mut app, note(2, "A"));
    app.notify(Event::Closed(1));
    assert_eq!(ids(&app), [2]);
    assert_eq!(toast_ids(&app), [2]);
    // An id that is not there: nothing.
    app.notify(Event::Closed(77));
    assert_eq!(ids(&app), [2]);
}

#[test]
fn dismissing_one_a_group_and_all() {
    let mut app = app();
    for (id, a) in [(1, "Mail"), (2, "Chat"), (3, "Mail"), (4, "Chat")] {
        add(&mut app, note(id, a));
    }
    let _ = app.note(Note::Dismiss(2));
    assert_eq!(ids(&app), [1, 3, 4]);
    let _ = app.note(Note::DismissMany(vec![1, 3]));
    assert_eq!(ids(&app), [4]);
    assert_eq!(toast_ids(&app), [4], "their banners go too");
    let _ = app.note(Note::ClearAll);
    assert!(app.notes.list.is_empty());
    assert!(app.toasts.is_empty());
}

#[test]
fn pressing_a_notifications_button_takes_it_away() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    let _ = app.note(Note::Invoke(1, "default".into()));
    assert!(app.notes.list.is_empty());
    assert!(app.toasts.is_empty());
}

#[test]
fn hiding_a_banner_keeps_the_notification() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    let _ = app.note(Note::HideBanner(1));
    assert_eq!(ids(&app), [1]);
    assert!(app.toasts.is_empty());
}

/// `kestrel notification act|dismiss|restore`: the newest banner (or one just gone), never an
/// older notification; restore brings the newest one off the screen back.
#[test]
fn notification_commands_take_the_banner_and_never_an_unseen_one() {
    use crate::api::Notify;
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    let mut n = note(2, "Chat");
    n.time += Duration::from_secs(1);
    add(&mut app, n);
    // Dismiss: the newest banner off the screen, the notification kept.
    let _ = app.notification_command(Notify::Dismiss);
    assert_eq!(toast_ids(&app), [1]);
    assert_eq!(ids(&app), [1, 2]);
    let _ = app.notification_command(Notify::Dismiss);
    assert!(app.toasts.is_empty());
    // Restore: the newest one off the screen, again as a banner.
    let _ = app.notification_command(Notify::Restore);
    assert_eq!(toast_ids(&app), [2]);
    let _ = app.notification_command(Notify::Restore);
    assert_eq!(toast_ids(&app), [2, 1]);
    // Act: the newest banner, as a press on it (its default action takes it away).
    app.notes.list[0].actions = vec![("default".into(), "Open".into())];
    let _ = app.notification_command(Notify::Act);
    assert_eq!(ids(&app), [2]);
    // No banner (and none just gone): neither deletes nor acts on one the user may not have seen;
    // the island says "No banner" (CRITIQUE A6).
    app.toasts.clear();
    app.toast_last = None;
    let _ = app.notification_command(Notify::Dismiss);
    assert_eq!(ids(&app), [2]);
    let _ = app.notification_command(Notify::Act);
    assert_eq!(ids(&app), [2]);
    assert!(app.flash.is_some() || app.osd.is_some());
}

/// The paste stack: entries queued in order, `paste next` takes them one by one with the
/// island saying where it stands, and is empty after the last.
#[test]
fn the_paste_stack_is_pasted_in_order_and_said_on_the_island() {
    use crate::api::Paste;
    let mut app = app();
    let _ = app.paste(Paste::Queue(Some(7)));
    let _ = app.paste(Paste::Queue(Some(9)));
    let said = |app: &App| app.osd.as_ref().and_then(|o| o.words(&app.audio));
    assert_eq!(said(&app).as_deref(), Some("Queued 2 to paste"));
    // Said when its copy lands, in "Copied"'s place.
    let copied = crate::services::clipboard::Copied::Text("x".into());
    let _ = app.paste(Paste::Next);
    app.copied(copied.clone());
    let _ = app.paste_done(Ok(()));
    assert_eq!(said(&app).as_deref(), Some("Pasted 1 of 2"));
    let _ = app.paste(Paste::Next);
    app.copied(copied);
    let _ = app.paste_done(Ok(()));
    assert_eq!(said(&app).as_deref(), Some("Pasted 2 of 2"));
    let _ = app.paste(Paste::Next);
    assert_eq!(said(&app).as_deref(), Some("Nothing queued to paste"));
    // Queued again: taken off.
    let _ = app.paste(Paste::Queue(Some(7)));
    let _ = app.paste(Paste::Queue(Some(7)));
    assert_eq!(app.paste.stack.left(), 0);
}

/// Critique A22: one paste at a time (a second `paste next` while one is made pastes nothing
/// and takes nothing off), and the stack's entry is counted only once its paste worked: a
/// failed one is still next, and the island says why.
#[test]
fn a_stack_paste_is_counted_when_it_worked_and_one_is_made_at_a_time() {
    use crate::api::Paste;
    let mut app = app();
    let _ = app.paste(Paste::Queue(Some(7)));
    let _ = app.paste(Paste::Queue(Some(9)));
    let said = |app: &App| app.osd.as_ref().and_then(|o| o.words(&app.audio));
    let _ = app.paste(Paste::Next);
    assert_eq!(
        app.paste.stack.next(),
        Some((7, 1, 2)),
        "left on until it worked"
    );
    let _ = app.paste(Paste::Next);
    assert_eq!(said(&app).as_deref(), Some("Still pasting the one before"));
    let _ = app.paste(Paste::As(crate::paste::Transform::Plain, None));
    assert_eq!(app.paste.stack.next(), Some((7, 1, 2)));
    // It failed: still next, and another may be made.
    let _ = app.paste_done(Err("the clipboard did not take it".into()));
    assert_eq!(app.paste.stack.next(), Some((7, 1, 2)));
    assert!(app.paste.making.is_none());
    let _ = app.paste(Paste::Next);
    let _ = app.paste_done(Ok(()));
    assert_eq!(app.paste.stack.next(), Some((9, 2, 2)));
    // Its entry gone from the history: it can never paste, so it is taken off, not left next.
    let _ = app.paste(Paste::Next);
    let _ = app.paste_done(Err(crate::paste::NotPasted {
        why: "the entry is no longer in the clipboard history".into(),
        gone: true,
    }));
    assert_eq!(app.paste.stack.next(), None);
}

#[test]
fn banners_expire_but_not_under_the_pointer() {
    let mut app = app();
    add(&mut app, note(1, "A"));
    add(&mut app, note(2, "A"));
    let _ = app.note(Note::HoldBanner(1, true));
    let later = Instant::now() + Duration::from_secs(60);
    app.expire(later);
    assert_eq!(toast_ids(&app), [1], "the held one stays");
    assert_eq!(ids(&app), [1, 2], "expiring takes only banners");
    // Let go: its time starts again in full.
    let _ = app.note(Note::HoldBanner(1, false));
    assert_eq!(app.toast_hover, None);
    let t = &app.toasts[0];
    assert!(t.until > Instant::now() + t.secs - Duration::from_secs(1));
    app.expire(Instant::now() + Duration::from_secs(1));
    assert_eq!(toast_ids(&app), [1]);
    app.expire(later + Duration::from_secs(60));
    assert!(app.toasts.is_empty());
}

#[test]
fn letting_go_of_another_banner_keeps_the_held_one_held() {
    let mut app = app();
    add(&mut app, note(1, "A"));
    add(&mut app, note(2, "A"));
    let _ = app.note(Note::HoldBanner(1, true));
    let _ = app.note(Note::HoldBanner(2, false));
    assert_eq!(app.toast_hover, Some(1));
}

fn battery(on_battery: bool, warning: u32, percent: f32) -> power::State {
    power::State {
        has_battery: true,
        on_battery,
        percent,
        warning,
        ..power::State::default()
    }
}

/// UPower says `s`: the shell warns (or not), then keeps it as the state.
fn power_now(app: &mut App, s: power::State) {
    app.battery_warning(&s);
    app.power = s;
}

/// Low is the bar's battery and the island's (no banner, POPUPS-2026-12-16 rank 4); almost
/// empty is one banner, not again while it stays so.
#[test]
fn only_an_almost_empty_battery_is_a_banner_once() {
    let mut app = app();
    power_now(&mut app, battery(true, 1, 40.0));
    assert!(app.notes.list.is_empty());
    power_now(&mut app, battery(true, 3, 10.0));
    assert!(app.notes.list.is_empty(), "low: no banner");
    power_now(&mut app, battery(true, 4, 4.0));
    assert_eq!(app.notes.list.len(), 1);
    assert_eq!(app.notes.list[0].summary, "Battery almost empty");
    power_now(&mut app, battery(true, 4, 3.0));
    assert_eq!(app.notes.list.len(), 1, "not again");
}

#[test]
fn the_charger_takes_the_warning_away() {
    let mut app = app();
    power_now(&mut app, battery(true, 1, 20.0));
    power_now(&mut app, battery(true, 4, 4.0));
    assert_eq!(app.notes.list.len(), 1);
    power_now(&mut app, battery(false, 1, 4.0));
    assert!(app.notes.list.is_empty());
    assert_eq!(app.battery_note, None);
    // Unplugged again while almost empty: warned again.
    power_now(&mut app, battery(true, 4, 4.0));
    assert_eq!(app.notes.list.len(), 1);
}

#[test]
fn no_battery_no_warning() {
    let mut app = app();
    let s = power::State {
        has_battery: false,
        on_battery: true,
        warning: 4,
        ..power::State::default()
    };
    power_now(&mut app, s);
    assert!(app.notes.list.is_empty());
}

/// Phase 5's check (docs/ROADMAP-v3.md): an update does work in proportion to what changed. The
/// bar committed again after the clock moved on a minute changes the clock's text and nothing
/// else: the time has tabular digits, so its width stays and nothing beside it moves.
#[test]
fn a_clock_tick_changes_only_the_clock() {
    use kestrel_scene::{Content, Op};
    let mut a = app();
    a.config.clock.date = false;
    // 10:21 -> 10:22 (no change in the number of digits).
    a.now = chrono::Local::now()
        .date_naive()
        .and_hms_opt(10, 21, 0)
        .and_then(|t| t.and_local_timezone(chrono::Local).single())
        .expect("a local time");
    let o = output(9, "CLOCK-1");
    let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
    let _ = ui.commit(
        &a.bar_view(&o, SCREEN_W, 44.0, &mut Default::default()),
        SCREEN_W,
        44.0,
    );
    // The same state again: nothing to send.
    let same = ui.commit(
        &a.bar_view(&o, SCREEN_W, 44.0, &mut Default::default()),
        SCREEN_W,
        44.0,
    );
    assert!(same.is_empty(), "an unchanged bar sends nothing");
    a.now += chrono::Duration::minutes(1);
    let ops = ui
        .commit(
            &a.bar_view(&o, SCREEN_W, 44.0, &mut Default::default()),
            SCREEN_W,
            44.0,
        )
        .into_ops();
    assert!(
        matches!(ops.as_slice(), [Op::Content(_, Content::Text(t))] if t.text.contains("22")),
        "a minute later only the clock's text changes: {ops:?}"
    );
}

/// Keyboard-first (design call 2026-11-17): the Desk's levels are reached with Tab and
/// stepped with the keys, as GTK's and WAI-ARIA's are.
#[test]
fn the_desks_levels_are_reached_and_stepped_from_the_keyboard() {
    let a = app();
    let view = crate::app::route::core_view(&a, crate::panels::PanelKind::Desk);
    let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
    let _ = ui.commit(&view, crate::panels::PanelKind::Desk.spec().width(), 900.0);
    let mut stepped = 0;
    let mut seen = std::collections::HashSet::new();
    let mut moved = ui.focus_first();
    while moved {
        let Some(at) = ui.focused() else {
            break;
        };
        if !seen.insert(at) {
            break;
        }
        if let Some(h) = ui.adjust() {
            let mut out = crate::ui::core::Outbox::default();
            h(&mut out, 0.05);
            assert!(!out.messages.is_empty(), "a step changes something");
            stepped += 1;
        }
        moved = ui.focus_step(true);
    }
    assert!(stepped >= 1, "the volume slider is reached and stepped");
}

/// Keyboard-first: in Settings › Bar every module can be moved without the pointer: Tab reaches
/// its grip, Enter opens its Side and Order row (the drag stays the pointer's way).
#[test]
fn every_bar_module_can_be_moved_from_the_keyboard() {
    use crate::panels::settings;
    let mut a = app();
    let _ = a.open_settings();
    for m in [
        settings::Message::Page(settings::Page::Bar),
        settings::Message::Arrived(settings::Page::Bar),
    ] {
        let _ = crate::app::route::update(&mut a, crate::panels::Message::Settings(m));
    }
    let view = {
        let (p, cx) = crate::app::cx::of(&a);
        settings::core_window(&p.settings, &cx, 1100.0, 900.0)
    };
    let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
    let _ = ui.commit(&view, 1100.0, 900.0);
    let mut picked = std::collections::HashSet::new();
    let mut seen = std::collections::HashSet::new();
    let mut moved = ui.focus_first();
    while moved {
        let Some(at) = ui.focused() else {
            break;
        };
        if !seen.insert(at) {
            break;
        }
        if let Some((h, _)) = ui.activate() {
            let mut out = crate::ui::core::Outbox::default();
            h(&mut out);
            for m in out.messages {
                if let crate::panels::Message::Settings(settings::Message::BarPick(Some(id))) = m {
                    picked.insert(id);
                }
            }
        }
        moved = ui.focus_step(true);
    }
    for id in a
        .config
        .bar
        .left
        .iter()
        .chain(&a.config.bar.center)
        .chain(&a.config.bar.right)
    {
        assert!(
            picked.contains(id),
            "{id} cannot be picked from the keyboard: {picked:?}"
        );
    }
}

/// A player that goes is forgotten: what it reported and what was shown of its artwork. A
/// browser's player is named by its process, so each one started added a name for good.
#[test]
fn a_player_gone_leaves_nothing_behind() {
    use crate::services::mpris;
    let mut app = app();
    let player = |bus: &str| mpris::Player {
        bus: bus.into(),
        title: "Song".into(),
        ..Default::default()
    };
    let media = |buses: &[&str]| {
        Message::Media(mpris::State {
            players: buses.iter().map(|b| player(b)).collect(),
        })
    };
    let names = |m: &HashMap<String, Option<String>>| {
        let mut v: Vec<String> = m.keys().cloned().collect();
        v.sort();
        v
    };
    for pid in 0..20 {
        let browser = format!("org.mpris.MediaPlayer2.chromium.instance{pid}");
        let _ = super::update(&mut app, media(&["org.mpris.MediaPlayer2.mpv", &browser]));
    }
    let _ = super::update(&mut app, media(&["org.mpris.MediaPlayer2.mpv"]));
    assert_eq!(names(&app.reported_art), ["org.mpris.MediaPlayer2.mpv"]);
    assert_eq!(names(&app.settled_art), ["org.mpris.MediaPlayer2.mpv"]);
}

/// The network as NetworkManager says it: on Wi-Fi `ssid`, connection `primary`, reaching
/// `reach`.
fn net_now(app: &mut App, ssid: &str, primary: &str, reach: network::Connectivity) {
    app.net = network::State {
        available: true,
        link: network::Link::Wifi,
        ssid: (!ssid.is_empty()).then(|| ssid.to_string()),
        connectivity: reach,
        primary: primary.into(),
        check_uri: Some("http://ping.archlinux.org/nm-check.txt".into()),
        ..network::State::default()
    };
    app.captive_portal();
}

#[test]
fn a_sign_in_page_is_offered_once_per_connection_and_goes_once_online() {
    use network::Connectivity::{Full, Limited, Portal};
    let mut app = app();
    net_now(&mut app, "Hotel", "/ac/1", Limited);
    assert!(app.notes.list.is_empty());
    net_now(&mut app, "Hotel", "/ac/1", Portal);
    assert_eq!(app.notes.list.len(), 1);
    let n = &app.notes.list[0];
    assert_eq!(n.summary, "Sign in to Hotel");
    assert_eq!(
        n.actions,
        [(
            "kestrel-portal:http://ping.archlinux.org/nm-check.txt".to_string(),
            "Sign in".to_string()
        )]
    );
    // Asked again by NetworkManager on the same connection: still one.
    net_now(&mut app, "Hotel", "/ac/1", Limited);
    net_now(&mut app, "Hotel", "/ac/1", Portal);
    assert_eq!(app.notes.list.len(), 1);
    // Through to the internet: it goes, and is not offered again on that connection.
    net_now(&mut app, "Hotel", "/ac/1", Full);
    assert!(app.notes.list.is_empty());
    net_now(&mut app, "Hotel", "/ac/1", Portal);
    assert!(app.notes.list.is_empty());
    // A new connection (joined again) asks again; leaving it takes the note away.
    net_now(&mut app, "Hotel", "/ac/2", Portal);
    assert_eq!(app.notes.list.len(), 1);
    net_now(&mut app, "", "", network::Connectivity::None);
    assert!(app.notes.list.is_empty());
}

// --- one sync per turn, only what changed (finding 1 of docs/research/AUDIT-2026-11-30.md) ---

/// One turn of the runtime's loop: every message handled, what each asks for at once handled
/// after it, then one sync; again while the sync queued more (as `kestrel_runtime`'s loop).
fn turn(app: &mut App, msgs: Vec<Message>) {
    let mut queue: std::collections::VecDeque<Message> = msgs.into();
    for _ in 0..16 {
        while let Some(m) = queue.pop_front() {
            queue.extend(super::update(app, m).ready());
        }
        queue.extend(super::sync(app).ready());
        if queue.is_empty() {
            return;
        }
    }
}

/// The pointer moved to (`x`, `y`) on surface `id`.
fn moved(id: SurfaceId, x: f32, y: f32) -> Message {
    let at = kestrel_runtime::Point::new(x, y);
    Message::CoreInput(
        id,
        kestrel_runtime::Event::Mouse(kestrel_runtime::mouse::Event::CursorMoved { position: at }),
        Some(at),
    )
}

/// The shell on two screens with both bars and Settings drawn headlessly, every view committed
/// once.
fn drawn() -> (App, tokio::runtime::Runtime) {
    let rt = tokio::runtime::Runtime::new().expect("tokio");
    let mut app = app();
    {
        let _in = rt.enter();
        let _ = app.open_settings();
        let size = (SCREEN_W as u32, super::BAR_SURFACE as u32);
        let bars: Vec<_> = app.outputs.iter().map(|o| (o.bar, o.id)).collect();
        for (bar, out) in bars {
            app.bar_host.headless(bar, out, size);
        }
        let settings = app.settings_window.expect("Settings asked for");
        app.windows.headless(settings, (980, 660));
        turn(&mut app, Vec::new());
    }
    (app, rt)
}

/// The views committed so far: the bars', Settings'.
fn commits(app: &App) -> (u64, u64) {
    (app.bar_host.commits(), app.windows.commits())
}

/// Two neighbouring places across the middle of the first bar where the pointer lands on
/// different things (what it is over changes between them), each 2 px wide at least.
fn bar_spots(app: &App) -> ((f32, f32), (f32, f32)) {
    let bar = app.outputs[0].bar;
    let y = tok::BAR / 2.0;
    let hit = |x: f32| app.bar_host.hit(bar, x, y);
    let x = (0..SCREEN_W as i32 - 8)
        .map(|x| x as f32)
        .find(|&x| {
            let (a, b, c, d) = (hit(x), hit(x + 2.0), hit(x + 6.0), hit(x + 8.0));
            a == b && b != c && c == d
        })
        .expect("two different things side by side on the bar");
    ((x, y), (x + 7.0, y))
}

#[test]
fn a_hundred_pointer_moves_that_change_no_hover_rebuild_nothing() {
    let (mut app, rt) = drawn();
    let _in = rt.enter();
    let bar = app.outputs[0].bar;
    let (here, there) = bar_spots(&app);
    // The pointer arrives (whatever that shows).
    turn(&mut app, vec![moved(bar, here.0, here.1)]);
    let before = commits(&app);
    let syncs = app.syncs;
    // 100 moves over the same thing, each its own turn (the worst case: never coalesced).
    for i in 0..100 {
        turn(
            &mut app,
            vec![moved(bar, here.0 + (i % 3) as f32, here.1 + (i % 2) as f32)],
        );
    }
    assert_eq!(
        commits(&app),
        before,
        "the hover never changed: nothing built"
    );
    assert_eq!(app.syncs, syncs, "and no sync had work");
    // Onto the next thing: that bar again (its hover look); the other bar not.
    turn(&mut app, vec![moved(bar, there.0, there.1)]);
    let after = commits(&app);
    assert!(after.0 > before.0, "the new hover is shown");
    // Moving within it: nothing again.
    for i in 0..100 {
        turn(
            &mut app,
            vec![moved(bar, there.0 + (i % 2) as f32, there.1)],
        );
    }
    assert_eq!(commits(&app), after);
}

#[test]
fn a_hundred_messages_in_one_turn_are_one_sync() {
    let (mut app, rt) = drawn();
    let _in = rt.enter();
    let before = commits(&app);
    let syncs = app.syncs;
    // A burst read in one turn (`Ports` is not narrowed: every view): each message handled,
    // the views built once.
    turn(
        &mut app,
        (0..100).map(|_| Message::Ports(Vec::new())).collect(),
    );
    let after = commits(&app);
    assert_eq!(app.syncs - syncs, 1, "one sync for the turn");
    assert_eq!(after.0 - before.0, 2, "each bar once");
    assert_eq!(after.1 - before.1, 1, "Settings once");
}

#[test]
fn ticks_rebuild_only_what_shows_them() {
    let (mut app, rt) = drawn();
    let _in = rt.enter();
    let before = commits(&app);
    // A second (the clock shows seconds): the bars, never Settings (it was, every second).
    for _ in 0..10 {
        turn(&mut app, vec![Message::Second]);
    }
    let after = commits(&app);
    assert_eq!(after.0 - before.0, 20, "both bars, each second");
    assert_eq!(after.1, before.1, "Settings not once");
    // The system's load read again, unchanged or only busier: nothing (the bar shows no load);
    // something stalling: the bars.
    let s = app.system.clone();
    turn(&mut app, vec![Message::System(s.clone())]);
    let busier = crate::services::system::State {
        cpu: s.cpu.wrapping_add(7),
        ..s.clone()
    };
    turn(&mut app, vec![Message::System(busier.clone())]);
    assert_eq!(commits(&app), after);
    let stalled = crate::services::system::State {
        stall: Some(crate::services::system::Stall {
            pid: 42,
            name: "sh".into(),
            why: crate::services::system::Why::Holds(60),
        }),
        ..busier
    };
    turn(&mut app, vec![Message::System(stalled)]);
    assert_eq!(commits(&app).0 - after.0, 2);
    assert_eq!(commits(&app).1, after.1);
}

#[test]
fn a_window_retitled_in_the_background_leaves_the_bars_alone() {
    let (mut app, rt) = drawn();
    let _in = rt.enter();
    let window = |title: &str| hyprland::Window {
        address: "0x1".into(),
        class: "kitty".into(),
        title: title.into(),
        workspace: 1,
        ..Default::default()
    };
    let mut s = app.hypr.clone();
    s.windows = vec![window("make")];
    turn(&mut app, vec![Message::Hypr(s.clone())]);
    let before = commits(&app);
    // A terminal's title changes with every command it runs.
    for i in 0..50 {
        s.windows = vec![window(&format!("make {i}"))];
        turn(&mut app, vec![Message::Hypr(s.clone())]);
    }
    let after = commits(&app);
    assert_eq!(after.0, before.0, "the bars show no window titles");
    assert_eq!(after.1 - before.1, 50, "Settings › Windows lists them");
    // The same state again: nothing at all.
    turn(&mut app, vec![Message::Hypr(s.clone())]);
    assert_eq!(commits(&app), after);
    // The workspace changes: everything that shows it.
    s.active = vec![("DP-1".into(), 2)];
    turn(&mut app, vec![Message::Hypr(s)]);
    assert_eq!(commits(&app).0 - after.0, 2);
}

/// Critique A24: a plan-limit notice told once is not told again after a restart (the user restarts
/// kestrel with every install): what was told is kept in state.toml, not in the app's memory.
#[test]
fn a_limit_notice_is_not_told_again_after_a_restart() {
    let account = ".claude-limits-restart-test";
    let in_an_hour = std::time::SystemTime::now() + std::time::Duration::from_secs(3600);
    let with_limit = |used: f32| {
        let mut app = app();
        app.coding.sessions = crate::panels::desk::column::for_shots();
        app.coding.details.insert(
            app.coding.sessions[0].id.clone(),
            services::agents::Detail {
                account: account.into(),
                limits: Some(services::agents::Limits {
                    account: account.into(),
                    five_hour: Some(services::agents::Window {
                        used,
                        resets_at: in_an_hour,
                    }),
                    seven_day: None,
                }),
                ..Default::default()
            },
        );
        app.limits_changed();
        app.notes.list.len()
    };
    // 80 %: the Desk's meter says it, no banner (POPUPS-2026-12-16 rank 1).
    assert_eq!(with_limit(85.0), 0, "nothing at 80 %");
    // Past 95 % in that window: told, once, and not again after a restart.
    assert_eq!(with_limit(96.0), 1);
    assert_eq!(with_limit(97.0), 0, "not told again after a restart");
}

/// Every read gives its fields as the registry lists them (`api::query`), in its order and of
/// its types: what `kestrel --api-info` and the saved levels promise scripts.
#[test]
fn every_read_has_the_registrys_fields_in_order_and_of_their_types() {
    use crate::api::query::QUERIES;
    let mut app = app();
    app.hypr.windows = vec![
        hyprland::Window {
            address: "0xa".into(),
            class: "kitty".into(),
            workspace: 1,
            ..Default::default()
        },
        hyprland::Window {
            address: "0xb".into(),
            special: "special:scratch".into(),
            ..Default::default()
        },
    ];
    app.hypr.workspaces = vec![hyprland::Workspace {
        id: 1,
        ..Default::default()
    }];
    app.media.players = vec![mpris::Player::default()];
    app.bt.devices = vec![
        bluetooth::Device {
            battery: Some(80),
            ..Default::default()
        },
        bluetooth::Device::default(),
    ];
    add(&mut app, note(1, "Mail"));
    app.coding.sessions = crate::panels::desk::column::for_shots();
    let w = services::agents::Window {
        used: 81.7,
        resets_at: std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_796_200_000),
    };
    app.coding.details.insert(
        app.coding.sessions[0].id.clone(),
        services::agents::Detail {
            agent: "claude".into(),
            summary: "Tests pass; the PR is open.".into(),
            account: ".claude".into(),
            context: Some(42.6),
            limits: Some(services::agents::Limits {
                account: ".claude".into(),
                five_hour: Some(w),
                seven_day: None,
            }),
        },
    );
    assert!(!app.rows(crate::api::Query::Agents, None).is_empty());
    for q in QUERIES {
        for row in app.rows(q, None) {
            let names: Vec<&str> = row.iter().map(|(k, _)| *k).collect();
            let fields: Vec<&str> = q.fields().iter().map(|f| f.name).collect();
            assert_eq!(names, fields, "{}", q.name());
            for ((name, v), f) in row.iter().zip(q.fields()) {
                assert!(
                    f.ty.holds(v),
                    "{}.{name}: {v} is no {}",
                    q.name(),
                    f.ty.name()
                );
            }
        }
    }
}

#[test]
fn agents_are_refused_while_locked_or_shared_and_private_reads_need_config() {
    use super::query::No;
    use crate::api::Query;
    use crate::api::query::rows_text;
    let mut app = app();
    app.hypr.windows = vec![hyprland::Window {
        address: "0xa".into(),
        class: "kitty".into(),
        title: "shell".into(),
        workspace: 1,
        pid: 42,
        ..Default::default()
    }];
    app.hypr.window_address = "0xa".into();
    add(&mut app, note(1, "Mail"));
    assert!(app.agents_refused().is_none());
    let rows = app.read(Query::Windows, None).unwrap();
    assert_eq!(rows_text(&rows, false), "0xa\tkitty\tshell\t1\ttrue\t42");
    // Private reads stay private until config.toml allows them.
    assert!(matches!(
        app.read(Query::Notifications, None),
        Err(No::Denied(_))
    ));
    assert!(matches!(
        app.read(Query::Clipboard, None),
        Err(No::Denied(_))
    ));
    app.config.agents.allow_notifications = true;
    let notes = app.read(Query::Notifications, Some(5)).unwrap();
    assert_eq!(notes.len(), 1);
    assert!(rows_text(&notes, false).ends_with("\tMail\tMessage 1"));
    let passwords = serde_json::json!({ "what": "passwords" });
    assert!(matches!(app.agent_do("query", &passwords), Err(No::Bad(_))));
    // Tools: unknown ones and panels outside the list are refused, known windows focus.
    let none = serde_json::json!({});
    assert!(matches!(app.agent_do("shell", &none), Err(No::Bad(_))));
    let power = serde_json::json!({ "panel": "power" });
    assert!(matches!(
        app.agent_do("toggle_panel", &power),
        Err(No::Bad(_))
    ));
    let gone = serde_json::json!({ "address": "0xdead" });
    assert!(matches!(app.agent_do("window", &gone), Err(No::Bad(_))));
    let here = serde_json::json!({ "address": "0xa" });
    assert!(app.agent_do("window", &here).is_ok());
    // A query's rows also go back as JSON objects (MCP's structuredContent).
    let windows = serde_json::json!({ "what": "windows" });
    let Ok(done) = app.agent_do("query", &windows) else {
        panic!("query windows refused")
    };
    let rows = done.rows.unwrap();
    assert_eq!(rows[0]["class"], "kitty");
    assert_eq!(rows[0]["pid"], 42);
    // Shared or locked: nothing at all.
    app.hypr.screencast = true;
    assert_eq!(app.agents_refused(), Some("the screen is shared"));
    app.hypr.screencast = false;
    app.live.locked = true;
    assert_eq!(app.agents_refused(), Some("the session is locked"));
}

#[test]
fn pop_ups_show_over_a_fullscreen_window() {
    use crate::modules::island;
    let mut app = app();
    if !app.config.bar.contains("island") {
        app.config.bar.center.push("island".into());
    }
    app.hypr.focused_monitor = "DP-1".into();
    assert!(app.island_hosts_osd(), "full style");
    app.config.bar.style = crate::config::BarStyle::Bubbles;
    assert!(app.island_hosts_osd());
    // A fullscreen video on this screen: the island is under it, so its pop-up shows over
    // the window on the bar's surface, taking the pointer on the pill alone.
    app.hypr.fullscreen = vec!["DP-1".into()];
    let out = app
        .outputs
        .iter()
        .find(|o| o.name == "DP-1")
        .map(|o| o.id)
        .expect("DP-1");
    app.say(Said::Volume);
    assert!(app.osd.is_some(), "a volume key over a fullscreen video");
    assert!(app.pop_up_over_fullscreen().is_some());
    assert!(island::over_fullscreen_view(&crate::app::cx::bar(&app), SCREEN_W).is_some());
    app.sync_pop_up_over();
    assert!(app.pop_up_over);
    let (x, y, w, h) = app.chrome_pop_up(out).expect("the pill takes the pointer");
    assert!(x > 0 && y >= 0 && w > 0 && w < SCREEN_W as i32 && y + h <= tok::BAR as i32);
    // Brightness and the keyboard's keys show there too.
    app.hide_osd();
    app.say(Said::Brightness(0.7));
    assert!(app.pop_up_over_fullscreen().is_some(), "brightness");
    app.hide_osd();
    app.say(Said::Lock {
        name: "Caps Lock",
        on: true,
    });
    assert!(app.pop_up_over_fullscreen().is_some(), "Caps Lock");
    // Gone with its pop-up.
    app.hide_osd();
    app.island_hover = true;
    app.sync_pop_up_over();
    assert!(!app.pop_up_over && app.chrome_pop_up(out).is_none());
    assert!(!app.island_hover, "a pill that goes lets the island go");
    // Fullscreen on another screen: this screen's island shows every pop-up itself.
    app.hide_osd();
    app.hypr.fullscreen = vec!["HDMI-A-1".into()];
    app.say(Said::Volume);
    assert!(app.osd.is_some() && app.pop_up_over_fullscreen().is_none());
}

#[test]
fn a_bluetooth_device_is_warned_at_20_then_10_and_the_warning_goes_when_it_charges() {
    let mut app = app();
    let count = |app: &crate::app::App| {
        app.notes
            .list
            .iter()
            .filter(|n| n.summary.starts_with("Mouse:"))
            .count()
    };
    app.device_battery("Mouse", Some(50), false);
    assert_eq!(count(&app), 0);
    app.device_battery("Mouse", Some(19), false);
    assert_eq!(count(&app), 1);
    // The same stage again: no second warning.
    app.device_battery("Mouse", Some(15), false);
    assert_eq!(count(&app), 1);
    // Almost empty: it replaces the first.
    app.device_battery("Mouse", Some(9), false);
    assert_eq!(count(&app), 1);
    assert!(
        app.notes
            .list
            .iter()
            .any(|n| n.summary == "Mouse: battery almost empty")
    );
    // Charging: the warning goes.
    app.device_battery("Mouse", Some(9), true);
    assert_eq!(count(&app), 0);
}

/// A Forget asked once in a device's menu on the Desk's Bluetooth page ("Forget AirPods?") is
/// not still asked after the page is left: back on it, the first press asks again instead of
/// forgetting the device (every armed state resets when its page, menu or surface closes).
#[test]
fn a_desk_forget_asked_once_ends_with_its_page() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Desk, screen(1), button(900.0));
    let desk = |m: crate::panels::desk::Message| Message::Panel(crate::panels::Message::Desk(m));
    use crate::panels::desk::{DeskPage, Message as C};
    let asked = Some((
        "dev-/org/bluez/hci0/dev_X".to_string(),
        "Forget".to_string(),
    ));
    let _ = super::update(&mut app, desk(C::Page(DeskPage::Bluetooth)));
    let _ = super::update(&mut app, desk(C::Ask(asked.clone())));
    assert_eq!(app.panels.desk.asked.now(), asked.as_ref());
    let _ = super::update(&mut app, desk(C::Page(DeskPage::Main)));
    assert_eq!(app.panels.desk.asked.now(), None);
}

/// A timer or an alarm that rang waits in the island's slot until dismissed (no flash, no list
/// entry, no bell count: POPUPS-2026-12-16 rank 3), first before anything else; acting on the
/// slot dismisses it.
#[test]
fn a_ring_waits_in_the_slot_until_dismissed() {
    use crate::app::say::{Ring, Said};
    let mut app = app();
    app.say(Said::Rang(vec![Ring {
        icon: crate::ui::Icon::Hourglass,
        title: "Timer".into(),
        detail: "25 min".into(),
    }]));
    assert!(app.notes.list.is_empty(), "no list entry");
    assert_eq!(app.notes.unseen, 0, "no bell count");
    assert!(matches!(
        app.attention(),
        Some(crate::modules::island::moment::Attention::Rang(
            _,
            "Timer",
            "25 min",
            1
        ))
    ));
    let _ = app.attend();
    assert!(app.attention().is_none(), "dismissed");
}

/// A timer ringing during a fullscreen video is seen over it, not only heard (POPUPS-2026-12-16
/// 3.3.5); dismissed, it goes from there too.
#[test]
fn a_ring_shows_over_a_fullscreen_window() {
    use crate::app::say::{Ring, Said};
    use crate::modules::island;
    let mut app = app();
    if !app.config.bar.contains("island") {
        app.config.bar.center.push("island".into());
    }
    app.hypr.focused_monitor = "DP-1".into();
    app.hypr.fullscreen = vec!["DP-1".into()];
    let out = app
        .outputs
        .iter()
        .find(|o| o.name == "DP-1")
        .map(|o| o.id)
        .expect("DP-1");
    assert!(app.chrome_pop_up(out).is_none(), "nothing to show");
    app.say(Said::Rang(vec![Ring {
        icon: crate::ui::Icon::Alarm,
        title: "Alarm".into(),
        detail: "07:30".into(),
    }]));
    assert!(app.chrome_pop_up(out).is_some(), "the ring over the video");
    assert!(island::over_fullscreen_view(&crate::app::cx::bar(&app), SCREEN_W).is_some());
    let _ = app.attend();
    assert!(app.chrome_pop_up(out).is_none(), "dismissed");
}

/// Away (idle or locked), a banner's time stands still; back, it has its whole time again
/// (GNOME's tray waits for activity: POPUPS-2026-12-16 3.3.2).
#[test]
fn a_banner_waits_while_he_is_away() {
    let mut app = app();
    add(&mut app, note(1, "A"));
    assert_eq!(toast_ids(&app), [1]);
    let _ = app.away_changed(Some(true), None);
    app.expire(Instant::now() + Duration::from_secs(60));
    assert_eq!(toast_ids(&app), [1], "kept while away");
    let _ = app.away_changed(Some(false), None);
    let t = &app.toasts[0];
    assert!(
        t.until > Instant::now() + t.secs - Duration::from_secs(1),
        "its whole time again"
    );
    app.expire(Instant::now() + Duration::from_secs(60));
    assert!(toast_ids(&app).is_empty(), "then it goes");
}

/// A Settings page shows once its reads are in: the page asked for waits (the one shown stays
/// whole), then shows on `Arrived`; an arrival for another page changes nothing.
#[test]
fn a_settings_page_shows_whole_once_read() {
    use crate::panels::settings::{Message as S, Page};
    let mut a = app();
    let _ = a.open_settings();
    let go = |a: &mut App, m: S| {
        let _ = crate::app::route::update(a, crate::panels::Message::Settings(m));
    };
    go(&mut a, S::Show(Page::Bar));
    go(&mut a, S::Pick(Page::DateTime));
    assert_eq!(a.panels.settings.page(), Page::Bar, "still the page shown");
    go(&mut a, S::Arrived(Page::About));
    assert_eq!(a.panels.settings.page(), Page::Bar);
    go(&mut a, S::Arrived(Page::DateTime));
    assert_eq!(a.panels.settings.page(), Page::DateTime);
}

/// A fullscreen window has its screen to itself while nothing of kestrel's shows over it: the
/// bar and the overlay go under it (Hyprland's SC_OVERLAYS), back over it for a panel or the
/// island's pop-up there, and never move for a screen without one.
#[test]
fn the_bar_and_overlay_go_under_a_fullscreen_window_while_nothing_shows() {
    let mut app = app();
    let under = |app: &App, name: &str| app.outputs.iter().find(|o| o.name == name).unwrap().under;
    let _ = app.sync_layers();
    assert!(!under(&app, "DP-1") && !under(&app, "DP-2"));
    app.hypr.fullscreen = vec!["DP-1".into()];
    let _ = app.sync_layers();
    assert!(under(&app, "DP-1"), "a game alone on its screen");
    assert!(
        !under(&app, "DP-2"),
        "the other screen keeps its bar on top"
    );
    // The island's pop-up over the window: back on top for it, under again once it goes.
    app.say(Said::Volume);
    let _ = app.sync_layers();
    assert!(
        !under(&app, "DP-1"),
        "the volume pop-up shows over the game"
    );
    app.hide_osd();
    let _ = app.sync_layers();
    assert!(under(&app, "DP-1"));
    // A panel opened over it.
    let _ = app.toggle(PanelKind::Desk, screen(1), button(900.0));
    let _ = app.sync_layers();
    assert!(!under(&app, "DP-1"), "the Desk over the game");
    app.panel = None;
    app.hypr.fullscreen.clear();
    let _ = app.sync_layers();
    assert!(!under(&app, "DP-1"));
}

/// What is typed into the Wi-Fi page is never thrown away: an empty Enter keeps the password
/// field, the same network pressed again keeps its typing, a hidden network's Join with no
/// name keeps the password. A hidden network's page stays while it joins (the list never shows
/// it, so its progress and failure showed nowhere), and gives way to the list once joined.
#[test]
fn wifi_typing_is_kept_and_a_hidden_join_stays_on_its_page() {
    use crate::panels::desk::{DeskPage, Message as D};
    let mut app = app();
    let _ = app.toggle(PanelKind::Desk, screen(1), button(900.0));
    let desk = |app: &mut App, m: D| {
        let _ = crate::app::route::update(app, panels::Message::Desk(m));
    };
    let cafe = crate::services::network::Network {
        ssid: "Cafe".into(),
        secure: true,
        ..Default::default()
    };
    desk(&mut app, D::Page(DeskPage::Wifi));
    desk(&mut app, D::Join(cafe.clone()));
    desk(&mut app, D::SubmitPassword);
    assert!(
        app.panels.desk.password.is_some(),
        "an empty Enter keeps the field"
    );
    desk(&mut app, D::Password("hunter22".into()));
    desk(&mut app, D::Join(cafe));
    assert_eq!(
        app.panels.desk.password.as_ref().map(|p| p.2.as_str()),
        Some("hunter22"),
        "pressed again, the typing stays"
    );
    desk(&mut app, D::Page(DeskPage::OtherNetwork));
    desk(&mut app, D::HiddenPassword("secret".into()));
    desk(&mut app, D::JoinHidden);
    assert_eq!(
        app.panels.desk.hidden.1, "secret",
        "no name: the password stays"
    );
    desk(&mut app, D::HiddenName("Attic".into()));
    desk(&mut app, D::JoinHidden);
    assert_eq!(
        app.panels.desk.page(),
        DeskPage::OtherNetwork,
        "it stays while joining"
    );
    app.net.ssid = Some("Attic".into());
    app.panels.desk.lists_changed(&app.net, &app.bt);
    assert_eq!(app.panels.desk.page(), DeskPage::Wifi, "joined: the list");
    assert_eq!(
        app.panels.desk.hidden,
        Default::default(),
        "its password gone"
    );
}

/// An app starting on a muted microphone is told once, with Unmute; the notice goes when the
/// microphone is on again; muting during a call (the user's own doing) says nothing.
#[test]
fn an_app_starting_on_a_muted_microphone_is_told_with_unmute() {
    use crate::services::audio::{App as Recorder, Device, State};
    let mut app = app();
    let st = |muted: bool, recording: &[&str]| State {
        sources: vec![Device {
            name: "mic".into(),
            muted,
            ..Default::default()
        }],
        default_source: "mic".into(),
        recorders: recording
            .iter()
            .map(|n| Recorder {
                name: (*n).into(),
                sink: "mic".into(),
                ..Default::default()
            })
            .collect(),
        recording: recording.iter().map(|n| (*n).to_string()).collect(),
        ..Default::default()
    };
    let audio = |app: &mut App, s: State| {
        let seen = app.audio_seen;
        let _ = update(app, Message::AudioReady(seen, s));
    };
    let told = |app: &App| -> Vec<(String, bool)> {
        app.notes
            .list
            .iter()
            .filter(|n| n.summary == "Microphone is muted")
            .map(|n| {
                (
                    n.body.clone(),
                    n.actions.iter().any(|(k, _)| k == "kestrel-mic-on"),
                )
            })
            .collect()
    };
    // Already recording on a muted microphone when kestrel starts: only noted.
    audio(&mut app, st(true, &["Signal"]));
    assert!(told(&app).is_empty(), "the first picture is not news");
    audio(&mut app, st(true, &["Signal", "Zoom"]));
    assert_eq!(
        told(&app),
        [(
            "Signal and Zoom are using it and hear nothing.".to_string(),
            true
        )]
    );
    audio(&mut app, st(true, &["Zoom"]));
    assert_eq!(
        told(&app),
        [(
            "Signal and Zoom are using it and hear nothing.".to_string(),
            true
        )],
        "an app stopping changes nothing told"
    );
    // A second app: the one notice says both.
    audio(&mut app, st(true, &["Zoom", "OBS"]));
    assert_eq!(
        told(&app),
        [(
            "Zoom and OBS are using it and hear nothing.".to_string(),
            true
        )]
    );
    audio(&mut app, st(false, &["Zoom", "OBS"]));
    assert!(told(&app).is_empty(), "unmuted: the notice goes");
    audio(&mut app, st(true, &["Zoom", "OBS"]));
    assert!(told(&app).is_empty(), "muted in the call: the user's own doing");
}

/// Bluetooth switched off: BlueZ's reports on the way (a device disconnecting while the adapter
/// is still powered) do not flick the switch back on; once BlueZ says off, its reports are the
/// truth again (it turned on elsewhere shows). Wi-Fi alike, through NetworkManager's reports.
#[test]
fn a_radio_switched_here_holds_against_older_reports() {
    let mut app = app();
    let bt = |powered: bool| crate::services::bluetooth::State {
        adapter: "/org/bluez/hci0".into(),
        available: true,
        powered,
        ..Default::default()
    };
    let _ = update(&mut app, Message::Bt(bt(true)));
    let _ = app.change(Change::Bluetooth(false));
    let _ = update(&mut app, Message::Bt(bt(true)));
    assert!(!app.bt.powered, "an older report does not switch it back");
    let _ = update(&mut app, Message::Bt(bt(false)));
    let _ = update(&mut app, Message::Bt(bt(true)));
    assert!(app.bt.powered, "said off, BlueZ is the truth again");

    let net = |on: bool| {
        Box::new(crate::services::network::State {
            wifi_enabled: on,
            ..Default::default()
        })
    };
    let _ = update(&mut app, Message::Net(net(true)));
    let _ = app.change(Change::Wifi(false));
    let _ = update(&mut app, Message::Net(net(true)));
    assert!(!app.net.wifi_enabled);
    let _ = update(&mut app, Message::Net(net(false)));
    assert!(app.asked.wifi.is_none());
    // Refused: put back, and nothing held.
    let _ = app.change(Change::Wifi(true));
    app.put_back(change::Was::Wifi(false));
    let _ = update(&mut app, Message::Net(net(false)));
    assert!(!app.net.wifi_enabled);
}

/// A message answered in place: its Reply opens its field (from a banner, the Desk opens on
/// the messages), the Desk takes the keyboard meanwhile, an empty answer is not sent, and a
/// sent one takes the message from the list.
#[test]
fn a_message_is_answered_in_place() {
    use crate::panels::notifications::Message as N;
    let mut app = app();
    let mut n = note(7, "Telegram");
    n.reply = Some(crate::services::notifications::Reply {
        label: "Reply".into(),
        placeholder: "Message".into(),
    });
    n.sender = ":1.42".into();
    add(&mut app, n);
    let send = |app: &mut App, m: N| {
        let _ = update(
            app,
            Message::Panel(crate::panels::Message::Notifications(m)),
        );
    };
    send(&mut app, N::Reply(7));
    assert_eq!(app.panels.notifications.replying, Some((7, String::new())));
    let (st, cx) = crate::app::cx::of(&app);
    assert!(
        PanelKind::Desk.spec().private(st, &cx),
        "kept out of a share"
    );
    send(&mut app, N::ReplySend);
    assert_eq!(ids(&app), [7], "nothing typed: not sent");
    send(&mut app, N::ReplyTyped("on my way".into()));
    send(&mut app, N::ReplySend);
    assert!(ids(&app).is_empty(), "sent: gone from the list");
    assert!(app.panels.notifications.replying.is_none());
}

/// A window Alt+Tab chose counts as used the moment it has the focus: Alt+Tab to it and
/// straight back, and the next Alt+Tab goes to it again (with the dwell alone, a window left
/// within 750 ms kept its old place, and the third Alt+Tab went elsewhere: rig 2026-12-24).
#[test]
fn a_window_switched_to_counts_as_used_at_once() {
    let mut app = app();
    let win = |a: &str| hyprland::Window {
        address: a.into(),
        workspace: 1,
        ..Default::default()
    };
    app.hypr.windows = vec![win("a"), win("b"), win("c")];
    app.mru = vec!["c".into(), "b".into()];
    app.hypr.window_address = "a".into();
    let long_ago = std::time::Instant::now() - std::time::Duration::from_secs(5);
    app.focus_since = Some(("a".into(), long_ago));
    let switch_to = |app: &mut App, a: &str| {
        let _ = crate::app::update(app, Message::Switched(a.into()));
        app.hypr.window_address = a.into();
        app.note_focus();
    };
    switch_to(&mut app, "b");
    assert_eq!(app.hypr.recent, ["b", "a", "c"]);
    switch_to(&mut app, "a");
    assert_eq!(
        app.hypr.recent,
        ["a", "b", "c"],
        "b, left at once, still counted"
    );
}
