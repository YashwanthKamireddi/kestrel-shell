//! The shell's own state, without a screen: panels opening, switching and closing, and
//! notifications coming, going and showing as banners. (DMS's rule: test services and state,
//! never layout. How things look is the screen checks' job, `screens.rs`.)

use super::*;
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
        bar_keyboard: false,
        surfaces: Vec::new(),
        reserves: Vec::new(),
        plan: None,
        island_w: 0.0,
        island_rest: 0.0,
    }
}

/// The shell as started (the defaults: tests never read the user's config), on two screens, with
/// nothing in the notification list and alert sounds off (a test never plays one).
fn app() -> App {
    let (mut app, _) = boot();
    app.config = Config::default();
    app.config.notifications.sound = false;
    app.config.sound.screenshot = false;
    app.dnd = false;
    app.notifications.clear();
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
    }
}

fn add(app: &mut App, n: Notification) {
    let _ = app.notify(Event::Added(Box::new(n)));
}

fn ids(app: &App) -> Vec<u32> {
    app.notifications.iter().map(|n| n.id).collect()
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
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Calendar, screen(1))));
}

#[test]
fn the_same_toggle_again_closes_it() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    assert!(app.panel.is_none());
}

#[test]
fn another_panel_replaces_the_open_one() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    let _ = app.toggle(PanelKind::Power, screen(1), button(1800.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Power, screen(1))));
}

#[test]
fn the_same_panel_from_another_screen_moves_there() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    let _ = app.toggle(PanelKind::Calendar, screen(2), button(900.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Calendar, screen(2))));
}

#[test]
fn a_screen_kestrel_does_not_know_opens_nothing() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Calendar, screen(9), button(900.0));
    assert!(app.panel.is_none());
}

#[test]
fn a_question_on_screen_is_answered_when_another_panel_takes_its_place() {
    let mut app = app();
    crate::panels::open_with::begin(&mut app.panels.open_with, ask(7));
    let _ = app.open_panel(PanelKind::OpenWith, screen(1), button(900.0));
    assert!(app.panels.open_with.ask.is_some());
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    assert!(
        app.panels.open_with.ask.is_none(),
        "the app that asked hears \"cancelled\""
    );
    assert_eq!(open_kind(&app), Some((PanelKind::Calendar, screen(1))));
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
fn no_notifications_says_so_in_the_island_instead_of_an_empty_list() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Notifications, screen(1), button(1800.0));
    assert!(app.panel.is_none());
    let osd = app.osd.as_ref().expect("the island says it");
    assert_eq!(osd.text.as_deref(), Some("No notifications"));
    assert_eq!(osd.sub, None, "no empty second line");
}

#[test]
fn opening_the_list_marks_everything_read_and_takes_the_banners() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    add(&mut app, note(2, "Mail"));
    assert!(app.unread);
    assert_eq!(app.unseen, 2);
    assert_eq!(app.toasts.len(), 2);
    let _ = app.toggle(PanelKind::Notifications, screen(1), button(1800.0));
    assert_eq!(open_kind(&app), Some((PanelKind::Notifications, screen(1))));
    assert!(!app.unread);
    assert_eq!(app.unseen, 0);
    assert!(app.toasts.is_empty());
    // And the same button closes it again.
    let _ = app.toggle(PanelKind::Notifications, screen(1), button(1800.0));
    assert!(app.panel.is_none());
}

#[test]
fn the_list_closes_with_its_last_notification() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    add(&mut app, note(2, "Chat"));
    let _ = app.toggle(PanelKind::Notifications, screen(1), button(1800.0));
    let _ = app.note(Note::Dismiss(1));
    assert!(open_kind(&app).is_some(), "one is left");
    // Through the shell's update, as the panel's ✕ arrives: the empty list is closed there,
    // for every way the last notification can go (an app closing it too).
    let _ = super::update(
        &mut app,
        Message::Panel(crate::panels::Message::Notifications(
            crate::panels::notifications::Message::Dismiss(2),
        )),
    );
    assert!(
        app.panel.is_none(),
        "closed in the same update, never drawn empty"
    );
}

#[test]
fn a_panel_waiting_for_its_reading_does_not_open_yet() {
    let mut app = app();
    let _ = app.toggle(PanelKind::Monitor, screen(1), button(900.0));
    assert!(app.panel.is_none(), "it opens when its first reading is in");
}

#[test]
fn panels_hang_under_their_button_but_never_off_the_screen() {
    let (w, screen_w, edge) = (400.0, 1920.0, 4.0);
    assert_eq!(place(960.0, w, screen_w, edge), 760.0, "centred");
    assert_eq!(
        place(10.0, w, screen_w, edge),
        edge,
        "held at the left edge"
    );
    assert_eq!(
        place(1910.0, w, screen_w, edge),
        screen_w - edge - w,
        "held at the right edge"
    );
    // Close to an edge (not over it) it joins the edge too: no sliver of wallpaper.
    let near = edge + tok::JOIN + 24.0 + w / 2.0 - 1.0;
    assert_eq!(place(near, w, screen_w, edge), edge);
}

#[test]
fn level_popups_stay_away_while_a_panel_is_open() {
    let mut app = app();
    app.show_osd(PopUp::Levels, Icon::Volume2, 0.5);
    assert!(app.osd.is_some());
    app.hide_osd();
    let _ = app.toggle(PanelKind::Calendar, screen(1), button(900.0));
    app.show_osd(PopUp::Levels, Icon::Volume2, 0.5);
    assert!(app.osd.is_none(), "the open panel shows the level itself");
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
    assert_eq!(app.notifications[0].body, "80%");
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
    assert_eq!(app.notifications.len(), 50);
    assert_eq!(app.notifications[0].id, 6);
    assert_eq!(app.notifications[49].id, 55);
    assert_eq!(app.toasts.len(), 3, "three banners at most");
    assert_eq!(toast_ids(&app), [53, 54, 55]);
}

#[test]
fn a_muted_app_is_dropped() {
    let mut app = app();
    app.config.notifications.muted = vec!["Spam".into()];
    add(&mut app, note(1, "Spam"));
    assert!(app.notifications.is_empty());
    assert!(app.toasts.is_empty());
    assert!(!app.unread);
}

#[test]
fn a_quiet_app_is_listed_without_a_banner() {
    let mut app = app();
    app.config.notifications.quiet = vec!["Steam".into()];
    add(&mut app, note(1, "Steam"));
    assert_eq!(ids(&app), [1]);
    assert!(app.toasts.is_empty());
    assert!(app.unread);
    // Unless it is urgent.
    let mut n = note(2, "Steam");
    n.urgency = 2;
    add(&mut app, n);
    assert_eq!(toast_ids(&app), [2]);
}

#[test]
fn do_not_disturb_holds_banners_but_lets_urgent_ones_through() {
    let mut app = app();
    app.dnd = true;
    add(&mut app, note(1, "Mail"));
    assert_eq!(ids(&app), [1]);
    assert!(app.toasts.is_empty());
    let mut call = note(2, "Phone");
    call.urgency = 2;
    add(&mut app, call.clone());
    assert_eq!(toast_ids(&app), [2]);
    // Unless the user said urgent ones wait too.
    app.toasts.clear();
    app.config.notifications.urgent_in_dnd = false;
    call.id = 3;
    add(&mut app, call);
    assert!(app.toasts.is_empty());
}

#[test]
fn a_fullscreen_app_is_not_interrupted() {
    let mut app = app();
    app.hypr.fullscreen = vec!["DP-1".into()];
    add(&mut app, note(1, "Mail"));
    assert!(app.toasts.is_empty());
    assert!(app.unread, "it waits in the list");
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
    let _ = super::update(&mut app, Message::Breathe);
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
    assert!(app.notifications.is_empty());
    let _ = app.failed_units(vec![unit("syncthing.service"), unit("tumblerd.service")]);
    assert_eq!(app.notifications.len(), 1);
    assert_eq!(
        app.notifications[0].summary,
        "syncthing.service service failed"
    );
    assert_eq!(
        app.notifications[0].actions[0].0,
        "kestrel-log:syncthing.service"
    );
    // The same list again: nothing new.
    let _ = app.failed_units(vec![unit("syncthing.service"), unit("tumblerd.service")]);
    assert_eq!(app.notifications.len(), 1);
    // Restarted: its notice goes.
    let _ = app.failed_units(vec![unit("tumblerd.service")]);
    assert!(app.notifications.is_empty());
}

#[test]
fn with_the_list_open_nothing_is_unread() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    let _ = app.toggle(PanelKind::Notifications, screen(1), button(1800.0));
    add(&mut app, note(2, "Mail"));
    assert_eq!(ids(&app), [1, 2]);
    assert!(!app.unread);
    assert_eq!(app.unseen, 0);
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
    let _ = app.notify(Event::Closed(1));
    assert_eq!(ids(&app), [2]);
    assert_eq!(toast_ids(&app), [2]);
    // An id that is not there: nothing.
    let _ = app.notify(Event::Closed(77));
    assert_eq!(ids(&app), [2]);
}

#[test]
fn dismissing_by_one_by_app_and_all() {
    let mut app = app();
    for (id, a) in [(1, "Mail"), (2, "Chat"), (3, "Mail"), (4, "Chat")] {
        add(&mut app, note(id, a));
    }
    let _ = app.note(Note::Dismiss(2));
    assert_eq!(ids(&app), [1, 3, 4]);
    let _ = app.note(Note::DismissApp("Mail".into()));
    assert_eq!(ids(&app), [4]);
    assert_eq!(toast_ids(&app), [4], "their banners go too");
    let _ = app.note(Note::ClearAll);
    assert!(app.notifications.is_empty());
    assert!(app.toasts.is_empty());
}

#[test]
fn pressing_a_notifications_button_takes_it_away() {
    let mut app = app();
    add(&mut app, note(1, "Mail"));
    let _ = app.note(Note::Invoke(1, "default".into()));
    assert!(app.notifications.is_empty());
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

#[test]
fn kestrels_own_entries_are_listed_quietly_with_their_own_ids() {
    let mut app = app();
    app.remember(
        "camera",
        "Screenshot".into(),
        String::new(),
        None,
        Vec::new(),
    );
    app.remember(
        "camera",
        "Recording".into(),
        String::new(),
        None,
        Vec::new(),
    );
    assert_eq!(app.notifications.len(), 2);
    assert!(!app.unread);
    assert!(app.toasts.is_empty());
    let (a, b) = (app.notifications[0].id, app.notifications[1].id);
    assert_ne!(a, b);
    assert!(
        a > 0x4000_0000 && b > 0x4000_0000,
        "clear of the apps' and restored ids"
    );
    for _ in 0..60 {
        app.remember("camera", "Shot".into(), String::new(), None, Vec::new());
    }
    assert_eq!(app.notifications.len(), 50);
}

#[test]
fn copying_says_so_in_the_island() {
    use crate::services::clipboard::Copied;
    let mut app = app();
    app.copied(Copied::Text("secret".into()));
    let f = app.flash.as_ref().unwrap();
    assert_eq!(f.title, "Copied");
    assert!(f.detail.is_empty(), "the text itself is never shown");
    let image = |w, h| Copied::Image {
        width: w,
        height: h,
        thumb: (0, 0, Vec::new()),
        file: None,
    };
    app.copied(image(SCREEN_W as u32, SCREEN_H as u32));
    assert_eq!(app.flash.as_ref().unwrap().title, "Screenshot copied");
    app.copied(image(300, 200));
    assert_eq!(app.flash.as_ref().unwrap().title, "Image copied");
    // Gone when its time is up.
    app.expire(Instant::now() + Duration::from_secs(60));
    assert!(app.flash.is_none());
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

#[test]
fn a_low_battery_is_warned_once_then_critical_replaces_it() {
    let mut app = app();
    power_now(&mut app, battery(true, 1, 40.0));
    assert!(app.notifications.is_empty());
    power_now(&mut app, battery(true, 3, 10.0));
    assert_eq!(app.notifications.len(), 1);
    assert_eq!(app.notifications[0].summary, "Battery low");
    assert!(app.notifications[0].body.starts_with("10% left"));
    // Still low a minute later: not again.
    power_now(&mut app, battery(true, 3, 9.0));
    assert_eq!(app.notifications.len(), 1);
    power_now(&mut app, battery(true, 4, 4.0));
    assert_eq!(
        app.notifications.len(),
        1,
        "the critical one replaces the low one"
    );
    assert_eq!(app.notifications[0].summary, "Battery almost empty");
    assert_eq!(app.notifications[0].urgency, 2);
}

#[test]
fn the_charger_takes_the_warning_away() {
    let mut app = app();
    power_now(&mut app, battery(true, 1, 20.0));
    power_now(&mut app, battery(true, 3, 10.0));
    assert_eq!(app.notifications.len(), 1);
    power_now(&mut app, battery(false, 1, 10.0));
    assert!(app.notifications.is_empty());
    assert_eq!(app.battery_note, None);
    // Unplugged again while low: warned again.
    power_now(&mut app, battery(true, 3, 10.0));
    assert_eq!(app.notifications.len(), 1);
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
    assert!(app.notifications.is_empty());
}

#[test]
fn bluetooth_device_icons() {
    assert!(matches!(device_icon("audio-headphones"), Icon::Headphones));
    assert!(matches!(device_icon("input-keyboard"), Icon::Keyboard));
    assert!(matches!(device_icon("smartwatch"), Icon::Watch));
    assert!(matches!(device_icon("something-new"), Icon::Bluetooth));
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
        &crate::shell::core_bar::view(&a, &o, SCREEN_W, 44.0),
        SCREEN_W,
        44.0,
    );
    // The same state again: nothing to send.
    let same = ui.commit(
        &crate::shell::core_bar::view(&a, &o, SCREEN_W, 44.0),
        SCREEN_W,
        44.0,
    );
    assert!(same.is_empty(), "an unchanged bar sends nothing");
    a.now += chrono::Duration::minutes(1);
    let ops = ui
        .commit(
            &crate::shell::core_bar::view(&a, &o, SCREEN_W, 44.0),
            SCREEN_W,
            44.0,
        )
        .into_ops();
    assert!(
        matches!(ops.as_slice(), [Op::Content(_, Content::Text(t))] if t.text.contains("22")),
        "a minute later only the clock's text changes: {ops:?}"
    );
}

/// Keyboard-first (design call 2026-11-17): the control centre's sliders are reached with Tab and
/// stepped with the keys, as GTK's and WAI-ARIA's are. (The test's state has no microphone or
/// backlight, so the volume is the one shown.)
#[test]
fn the_control_centres_sliders_are_reached_and_stepped_from_the_keyboard() {
    let a = app();
    let view = crate::panels::core_view(&a, crate::panels::PanelKind::Control);
    let mut ui = kestrel_ui::Ui::<crate::ui::core::Outbox>::new();
    let _ = ui.commit(&view, crate::panels::PanelKind::Control.width(), 900.0);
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
    let _ = crate::panels::update(
        &mut a,
        crate::panels::Message::Settings(settings::Message::Page(settings::Page::Bar)),
    );
    let view = {
        let (p, cx) = crate::panels::cx::of(&a);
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
                if let Message::Panel(crate::panels::Message::Settings(
                    settings::Message::BarPick(Some(id)),
                )) = m
                {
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
    assert!(app.notifications.is_empty());
    net_now(&mut app, "Hotel", "/ac/1", Portal);
    assert_eq!(app.notifications.len(), 1);
    let n = &app.notifications[0];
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
    assert_eq!(app.notifications.len(), 1);
    // Through to the internet: it goes, and is not offered again on that connection.
    net_now(&mut app, "Hotel", "/ac/1", Full);
    assert!(app.notifications.is_empty());
    net_now(&mut app, "Hotel", "/ac/1", Portal);
    assert!(app.notifications.is_empty());
    // A new connection (joined again) asks again; leaving it takes the note away.
    net_now(&mut app, "Hotel", "/ac/2", Portal);
    assert_eq!(app.notifications.len(), 1);
    net_now(&mut app, "", "", network::Connectivity::None);
    assert!(app.notifications.is_empty());
}

#[test]
fn wifi_bars_light_up_one_by_one_on_connecting() {
    let mut app = app();
    app.born = Instant::now() - Duration::from_secs(10);
    let off = network::State {
        available: true,
        ..network::State::default()
    };
    let _ = super::update(&mut app, Message::Net(Box::new(off.clone())));
    assert!(app.wifi_lit.is_none());
    let on = network::State {
        link: network::Link::Wifi,
        strength: 90,
        ..off
    };
    let _ = super::update(&mut app, Message::Net(Box::new(on)));
    let t = app.wifi_lit.expect("lighting up");
    // Rewound a little past one step: the first bar is lit, not yet the signal it has.
    let step = crate::motion::secs(crate::theme::tok::WIFI_STEP);
    app.wifi_lit = Some(t - Duration::from_secs_f32(step * 1.5));
    assert_eq!(
        crate::modules::network::lit(&app),
        Some(crate::ui::Icon::Wifi1)
    );
    app.wifi_lit = Some(t - Duration::from_secs_f32(step * 10.0));
    assert_eq!(crate::modules::network::lit(&app), None);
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
    // The system's load read again, unchanged: nothing; changed: the bars.
    let s = app.system;
    turn(&mut app, vec![Message::System(s)]);
    assert_eq!(commits(&app), after);
    let busier = crate::services::system::State {
        cpu: s.cpu.wrapping_add(7),
        ..s
    };
    turn(&mut app, vec![Message::System(busier)]);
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
