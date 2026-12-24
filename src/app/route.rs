//! The shell's side of its surfaces (docs/BUILD-SPLIT-2026-12-15.md): a panel's messages
//! routed to its `update` with what it may see, its opening and closing, the actions it asks
//! for carried out (`perform`), its view and height as the shell measures it. The surfaces
//! themselves (`crate::panels`) never see `App`.

use super::{App, Message as AppMessage};
use crate::panels::action::Action;
use crate::panels::*;
use crate::services::tray as tray_service;
use kestrel_runtime::{Subscription, Task};

/// A surface's view, drawn on kestrel's own core.
pub(crate) fn core_view(app: &App, kind: PanelKind) -> crate::ui::core::View {
    let (p, cx) = super::cx::of(app);
    match kind {
        PanelKind::Power => power::core_view(&app.panels.power, app.scheme),
        PanelKind::Tray => tray::core_view(p, &cx),
        PanelKind::OpenWith => open_with::core_view(p, &cx),
        PanelKind::Capture => capture::core_view(p, &cx),
        PanelKind::Wallpaper => wallpaper::core_view(p, &cx),
        PanelKind::Command => command::core_view(p, &cx),
        PanelKind::Files => files::core_view(p, &cx),
        PanelKind::Desk => desk::core_view(&super::cx::desk(app)),
        PanelKind::Auth => auth::core_view(&app.panels.auth, app.scheme),
        PanelKind::Overview => overview::core_view(p, &cx),
        PanelKind::Picker => picker::core_view(p, &cx),
        PanelKind::Share => share::core_view(p, &cx),
        PanelKind::Markup => markup::core_view(p, &cx),
        PanelKind::Menu => menu::core_view(p, &cx),
    }
}

/// Settings opened: it reads its pages.
pub(crate) fn open_settings(app: &mut App) -> Task<AppMessage> {
    let (p, cx) = super::cx::split(app);
    let a = settings::open(&mut p.settings, &cx);
    // The icons of the apps that have sent notifications (Settings › Notifications lists them)
    // prepared off the UI thread now: decoded while the page was drawn, opening it took 42 ms.
    let notifiers: Vec<String> = crate::state::get(|s| s.notifiers.iter().cloned().collect());
    let warm = Task::future(async move {
        let _ = tokio::task::spawn_blocking(move || {
            for app in &notifiers {
                crate::ui::core::warm_app_icon(app, settings::NOTIFIER_ICON);
            }
        })
        .await;
    })
    .discard();
    Task::batch([
        perform(app, a, |m| AppMessage::Panel(Message::Settings(m))),
        warm,
    ])
}

/// A panel asked for but still waiting for its content does not open after all (closed, or
/// another panel opened meanwhile).
pub(crate) fn cancel(app: &mut App) {
    command::running::cancel(&mut app.panels.command);
    desk::system::cancel(&mut app.panels.desk);
}

/// A panel was just opened: reset its transient state and load what it needs.
pub(crate) fn opened(app: &mut App, kind: PanelKind) -> Task<AppMessage> {
    // Another panel opened (by any route), or Command by another: Command still reading what
    // runs does not open over it.
    cancel(app);
    match kind {
        PanelKind::Power => {
            app.panels.power = power::State::opened();
            return power::read_choices().map(|m| AppMessage::Panel(Message::Power(m)));
        }
        PanelKind::Desk => {
            app.panels.desk = desk::opening(&mut app.panels.desk);
            app.panels.notifications.opened();
            app.panels.calendar = Default::default();
            app.brightness = crate::services::power::brightness();
            // The Desk's Now shows where the song is: read as it opens.
            app.panels.media.position = None;
            return Task::done(AppMessage::Panel(Message::Media(media::Message::Poll)));
        }
        PanelKind::Command => {
            let a = command::open(
                &mut app.panels.command,
                &app.hypr.windows,
                &app.hypr.window_address,
                &app.coding.sessions,
                app.config.agents.projects(),
            );
            return perform(app, a, |m| AppMessage::Panel(Message::Command(m)));
        }
        PanelKind::Wallpaper => {
            let (p, cx) = super::cx::split(app);
            let a = wallpaper::open(&mut p.wallpaper, &cx);
            return perform(app, a, |m| AppMessage::Panel(Message::Wallpaper(m)));
        }
        PanelKind::Overview => {
            let a = overview::open(&mut app.panels.overview);
            return perform(app, a, |m| AppMessage::Panel(Message::Overview(m)));
        }
        PanelKind::Tray
        | PanelKind::Files
        | PanelKind::OpenWith
        | PanelKind::Auth
        | PanelKind::Capture
        | PanelKind::Picker
        | PanelKind::Share
        | PanelKind::Markup
        | PanelKind::Menu => {}
    }
    Task::none()
}

pub(crate) fn update(app: &mut App, msg: Message) -> Task<AppMessage> {
    match msg {
        // What a surface asks of the shell is the shell's own message by then
        // (`app::dispatch::panels::from_surface`).
        Message::Open(..)
        | Message::Close
        | Message::Run(_)
        | Message::Dispatch(_)
        | Message::Change(_)
        | Message::Batch(_)
        | Message::TrayMenu(..)
        | Message::VolumeStep(_)
        | Message::WorkspaceScroll(_)
        | Message::IslandHover(_)
        | Message::CardHover(_)
        | Message::FocusAgent(_)
        | Message::Break(_)
        | Message::StopRecording
        | Message::CancelDictation
        | Message::SleepTold
        | Message::DigestRead
        | Message::LuaClick(_)
        | Message::Clock(_)
        | Message::TellWhen(_)
        | Message::CopyColour(..)
        | Message::JoinCode(_)
        | Message::Ipc(_)
        | Message::ExpandOsd
        | Message::Undo => {
            unreachable!("a surface's request is the shell's message (app::dispatch::panels)")
        }
        Message::Calendar(m) => {
            app.panels.calendar.update(m);
            Task::none()
        }
        Message::Power(m) => {
            let a = power::update(&mut app.panels.power, m);
            perform(app, a, |m| AppMessage::Panel(Message::Power(m)))
        }
        Message::Markup(m) => app.markup_message(m),
        Message::Capture(m) => app.capture_message(m),
        Message::Desk(m) => {
            // A page the Desk took in, shown (gone to, opened on, or come back to): what its
            // panel did as it opened.
            let back = matches!(m, desk::Message::Back);
            let moves = back || matches!(m, desk::Message::Page(_) | desk::Message::Show(_));
            let was = app.panels.desk.page();
            let (p, cx) = super::cx::split(app);
            let a = desk::update(&mut p.desk, m, &cx);
            // Back from a menu leaves its page as it was.
            let page = Some(app.panels.desk.page()).filter(|p| moves && !(back && *p == was));
            let done = perform(app, a, |m| AppMessage::Panel(Message::Desk(m)));
            match page {
                // The list read: nothing unseen, the banners go (it shows them), and what it
                // shows is read (`history::needs_him`: it becomes history after its time).
                Some(desk::DeskPage::Notifications) => {
                    app.panels.notifications.opened();
                    crate::history::read_now(&app.notes.list);
                    app.notes.unread = false;
                    app.notes.unseen = 0;
                    app.toasts.clear();
                    app.settle_toasts();
                    done
                }
                // Where the song is, read as the page shows it.
                Some(desk::DeskPage::Now) => {
                    app.panels.media.position = None;
                    Task::batch([
                        done,
                        Task::done(AppMessage::Panel(Message::Media(media::Message::Poll))),
                    ])
                }
                Some(desk::DeskPage::Calendar) => {
                    app.panels.calendar = Default::default();
                    done
                }
                _ => done,
            }
        }
        Message::Media(m) => {
            let (p, cx) = super::cx::split(app);
            let a = media::update(&mut p.media, m, &cx);
            perform(app, a, |m| AppMessage::Panel(Message::Media(m)))
        }
        Message::Notifications(m) => {
            let a = notifications::update(&mut app.panels.notifications, m);
            perform(app, a, |m| AppMessage::Panel(Message::Notifications(m)))
        }
        Message::Tray(m) => {
            let a = tray::update(&mut app.panels.tray, m);
            perform(app, a, |m| AppMessage::Panel(Message::Tray(m)))
        }
        Message::Command(m) => {
            // The commands as the shell is now (devices, outputs, networks).
            let live = command::Live::of(&super::cx::of(app).1);
            let a = command::update(&mut app.panels.command, m, &live);
            perform(app, a, |m| AppMessage::Panel(Message::Command(m)))
        }
        Message::Wallpaper(m) => {
            let (p, cx) = super::cx::split(app);
            let a = wallpaper::update(&mut p.wallpaper, m, &cx);
            perform(app, a, |m| AppMessage::Panel(Message::Wallpaper(m)))
        }
        // A thing to share chosen: the portal hears it and the dialog goes; part of the screen
        // is drawn next, over the live screen.
        Message::Share(share::Message::Choose(choice)) => {
            let Some(a) = app.panels.share.asking.take() else {
                return app.close();
            };
            match share::answer(&a, &choice) {
                Some(text) => {
                    crate::ipc::answer(a.id, text);
                    app.close()
                }
                None => {
                    let close = app.close();
                    Task::batch([close, app.share_region(a.id, a.token, a.monitor)])
                }
            }
        }
        Message::Overview(m) => {
            let (p, cx) = super::cx::split(app);
            let a = overview::update(&mut p.overview, m, &cx);
            perform(app, a, |m| AppMessage::Panel(Message::Overview(m)))
        }
        Message::Settings(m) => {
            let (p, cx) = super::cx::split(app);
            let a = settings::own_window(settings::update(&mut p.settings, m, &cx));
            perform(app, a, |m| AppMessage::Panel(Message::Settings(m)))
        }
        Message::Files(m) => {
            let a = files::update(&mut app.panels.files, m);
            perform(app, a, |m| AppMessage::Panel(Message::Files(m)))
        }
        Message::OpenWith(m) => {
            let a = open_with::update(&mut app.panels.open_with, m);
            perform(app, a, |m| AppMessage::Panel(Message::OpenWith(m)))
        }
        Message::Auth(m) => match app.panels.auth.update(m) {
            auth::Outcome::Close => Task::done(AppMessage::Close),
            auth::Outcome::Stay => Task::none(),
        },
        // Only the prompt process draws the approval card; the shell never sees its buttons.
        Message::Approve(_) => Task::none(),
        // Ctrl+Z on any kestrel surface, Settings' window too: the last thing done put back,
        // the shell's one undo (`app::undo`). The file picker takes it only while no name is
        // being typed there (`files::key`); the markup editor's marks are its own.
        Message::Key(w, Key::Ctrl('z'))
            if in_settings(app, w)
                || app.panel.as_ref().filter(|p| p.open).map(|p| p.kind)
                    != Some(PanelKind::Files) =>
        {
            app.undo()
        }
        // The switcher: what was typed narrows it to the windows whose app or title has it (a
        // number with nothing typed goes to that card).
        Message::Find(w, typed) if !in_settings(app, w) => {
            if !app
                .panel
                .as_ref()
                .is_some_and(|p| p.open && p.kind == PanelKind::Overview)
            {
                return Task::none();
            }
            let a = overview::find(&mut app.panels.overview, &typed, &app.hypr);
            perform(app, a, |m| AppMessage::Panel(Message::Overview(m)))
        }
        Message::Find(..) => Task::none(),
        // Typed in Settings' window: its own (a panel opened with the mouse leaves the keyboard
        // with the app in front; Space in Settings' search played or paused the music panel,
        // the arrows changed its track).
        Message::Key(w, _) if in_settings(app, w) => Task::none(),
        // One level back on the open surface's stack, else it closes (DESIGN-v2 §4: back one
        // level, then close).
        Message::Escape => back(app).unwrap_or_else(|| app.close()),
        // Shift+↑/↓ marks rows only in Command; every other surface takes the arrow as it was.
        Message::Key(w, Key::Mark(d))
            if app.panel.as_ref().filter(|p| p.open).map(|p| p.kind)
                != Some(PanelKind::Command) =>
        {
            update(
                app,
                Message::Key(w, if d < 0 { Key::Up } else { Key::Down }),
            )
        }
        // Shift+←/→ moves things only in the switcher; every other surface takes the arrow as
        // it was.
        Message::Key(w, Key::Move(d))
            if app.panel.as_ref().filter(|p| p.open).map(|p| p.kind)
                != Some(PanelKind::Overview) =>
        {
            update(
                app,
                Message::Key(w, if d < 0 { Key::Left } else { Key::Right }),
            )
        }
        Message::Key(_, k) => match app.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            // The Desk's ← key (with nowhere further left to go in the view) and Backspace on
            // its empty search: one page back, through the one back handler (`Message::Back`).
            Some(PanelKind::Desk)
                if k == Key::Left
                    || (k == Key::Backspace
                        && app.panels.desk.page() == desk::DeskPage::Notifications
                        && app.panels.notifications.query().is_empty()) =>
            {
                back(app).unwrap_or_else(Task::none)
            }
            // Command's Backspace on the empty field: one level back (the menu, the scope, the
            // project chip…), never closed.
            Some(PanelKind::Command)
                if k == Key::Backspace && app.panels.command.query.is_empty() =>
            {
                back(app).unwrap_or_else(Task::none)
            }
            Some(PanelKind::Command) => {
                let live = command::Live::of(&super::cx::of(app).1);
                let a = command::key(&mut app.panels.command, k, &live);
                perform(app, a, |m| AppMessage::Panel(Message::Command(m)))
            }
            Some(PanelKind::Overview) => {
                let (p, cx) = super::cx::split(app);
                let a = overview::key(&mut p.overview, k, &cx);
                perform(app, a, |m| AppMessage::Panel(Message::Overview(m)))
            }
            // An open menu on the Notifications page while its search has the keyboard: the
            // arrows move in the menu, Enter does the action there.
            Some(PanelKind::Desk)
                if app.panels.desk.page() == desk::DeskPage::Notifications
                    && app.panels.desk.menu().is_some()
                    && matches!(k, Key::Up | Key::Down | Key::Enter) =>
            {
                let key = app.panels.desk.menu().unwrap_or_default().to_string();
                let acts = desk::column::page_menu_acts(&super::cx::desk(app), &key);
                let at = app.panels.desk.menu_at().min(acts.len().saturating_sub(1));
                match k {
                    Key::Up => app.panels.desk.menu_to(at.saturating_sub(1)),
                    Key::Down => {
                        app.panels
                            .desk
                            .menu_to((at + 1).min(acts.len().saturating_sub(1)));
                    }
                    // As a click on it: one that can't be undone asks first.
                    _ => {
                        if let Some(a) = acts.get(at) {
                            let press = desk::column::press_of(&app.panels.desk, &key, a);
                            return Task::batch(
                                press.into_iter().map(|m| Task::done(AppMessage::Panel(m))),
                            );
                        }
                        app.panels.desk.set_menu(None);
                    }
                }
                Task::none()
            }
            // Ctrl+K typed in the Notifications' search: the menu of the card the keyboard is
            // on (as on any Desk row).
            Some(PanelKind::Desk)
                if app.panels.desk.page() == desk::DeskPage::Notifications && k == Key::Actions =>
            {
                let at = app.panels.notifications.selected_key(&app.notes.list);
                app.panels.desk.set_menu(at.map(|k| format!("p-{k}")));
                Task::none()
            }
            // The Desk's Notifications, typed in its search: the arrows move along what is
            // found, Tab to the next kind (People, Agents and dev, System, Apps), Enter opens one.
            Some(PanelKind::Desk) if app.panels.desk.page() == desk::DeskPage::Notifications => {
                let a = notifications::key(&mut app.panels.notifications, k, &app.notes.list);
                perform(app, a, |m| AppMessage::Panel(Message::Notifications(m)))
            }
            // The Desk's Now: Space plays or pauses, the arrows go to the previous or next
            // track (what the view does not take itself).
            Some(PanelKind::Desk)
                if app.panels.desk.page() == desk::DeskPage::Now
                    && matches!(k, Key::Space | Key::Right | Key::Enter) =>
            {
                let (p, cx) = super::cx::split(app);
                let a = media::key(&mut p.media, k, &cx);
                perform(app, a, |m| AppMessage::Panel(Message::Media(m)))
            }
            // The Desk's Calendar: months back and forth, Home for this one.
            Some(PanelKind::Desk)
                if app.panels.desk.page() == desk::DeskPage::Calendar
                    && matches!(k, Key::PageUp | Key::PageDown | Key::Home) =>
            {
                app.panels.calendar.update(match k {
                    Key::PageUp => desk::column::today::MonthMessage::Shift(-1),
                    Key::PageDown => desk::column::today::MonthMessage::Shift(1),
                    _ => desk::column::today::MonthMessage::Today,
                });
                Task::none()
            }
            Some(PanelKind::Capture) => {
                let a = capture::key(&mut app.panels.capture, k);
                perform(app, a, |m| AppMessage::Panel(Message::Capture(m)))
            }
            Some(PanelKind::Files) => {
                let a = files::key(&mut app.panels.files, k, kestrel_runtime::modifiers());
                perform(app, a, |m| AppMessage::Panel(Message::Files(m)))
            }
            Some(PanelKind::Wallpaper) => {
                let (p, cx) = super::cx::split(app);
                let a = wallpaper::key(&mut p.wallpaper, k, &cx);
                perform(app, a, |m| AppMessage::Panel(Message::Wallpaper(m)))
            }
            // Every other panel moves its own keyboard place in its view (`render::ui_input`).
            _ => Task::none(),
        },
        Message::TrayActivate(item) => {
            Task::future(tray_service::activate(item.bus, item.path, false)).discard()
        }
        // Recorded only when typed in Settings: Shift+A typed into the launcher while a
        // shortcut waited for its keys rebound the user's shortcut to it.
        Message::Combo(w, k) if in_settings(app, w) => {
            update(app, Message::Settings(settings::Message::Recorded(k)))
        }
        Message::Combo(..) => Task::none(),
    }
}

/// One level back on the open surface's back stack (`ui::nav::Stack`, its `registry::Spec::back`):
/// the one back handler for Esc, the head's ←, the ← key and Backspace on an empty query. None
/// at its root (Esc then closes it) or on a surface with no levels.
pub(crate) fn back(app: &mut App) -> Option<Task<AppMessage>> {
    let kind = app.panel.as_ref().filter(|p| p.open)?.kind;
    let back = kind.spec().back?;
    let (p, cx) = super::cx::split(app);
    match back(p, &cx)? {
        registry::Backed::Done => Some(Task::none()),
        registry::Backed::Then(m) => Some(update(app, *m)),
    }
}

/// Whether window `w` is Settings' (its keys are its own, never the open panel's).
pub(crate) fn in_settings(app: &App, w: kestrel_runtime::SurfaceId) -> bool {
    app.settings_window.is_some_and(|id| id == w)
}

pub(crate) fn subscription(app: &App) -> Subscription<Message> {
    let open = app.panel.as_ref().filter(|p| p.open).map(|p| p.kind);
    let mut subs = Vec::new();
    // The machine read every 1.5 s while Command shows what runs (its processes' shares, the
    // detail's readings), the process it was opened on kept in them.
    if open == Some(PanelKind::Command)
        && command::scope_now(&app.panels.command) == command::Scope::Running
    {
        subs.push(
            kestrel_runtime::Subscription::run_with(
                command::running::kept(&app.panels.command),
                |keep| {
                    let keep = *keep;
                    crate::services::stream::forever("machine", move || {
                        crate::services::system::detail(keep)
                    })
                },
            )
            .map(|d| Message::Command(command::Message::Machine(d))),
        );
    }
    // The machine read every 1.5 s while the Desk shows its System page (its readings, disks,
    // traffic and apps), nothing otherwise.
    if open == Some(PanelKind::Desk) && app.panels.desk.page() == desk::DeskPage::System {
        subs.push(
            kestrel_runtime::Subscription::run(|| {
                crate::services::stream::forever("machine", || {
                    crate::services::system::detail(None)
                })
            })
            .map(|d| Message::Desk(desk::Message::Machine(d))),
        );
    }
    // A package transaction starting or ending while the power menu is open (read once as it
    // opens: `power::State::opened`).
    if open == Some(PanelKind::Power) {
        subs.push(
            kestrel_runtime::Subscription::run(|| {
                crate::services::stream::forever(
                    "transaction",
                    crate::services::upgrade::transaction,
                )
            })
            .map(|on| Message::Power(power::Message::Installing(on))),
        );
    }
    // The display settings' "keep?" countdown moves while it runs.
    if settings::display_countdown(&app.panels.settings).is_some() {
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_secs(1))
                .map(|_| Message::Settings(settings::Message::DisplayTick)),
        );
    }
    // The Desk's Bluetooth page open (the one home of the devices since Settings' page went):
    // searching for devices nearby, and this computer visible to them, as GNOME's and macOS's
    // Bluetooth settings do while open (a phone pairing from its side needs to see it); both
    // stop when the page closes, however it closes.
    if app.bt.powered
        && open == Some(PanelKind::Desk)
        && app.panels.desk.page() == desk::DeskPage::Bluetooth
    {
        subs.push(
            crate::subs::bt_search()
                .map(|why| Message::Settings(settings::Message::Failed("Not searching", why))),
        );
        subs.push(
            crate::subs::bt_visible()
                .map(|why| Message::Settings(settings::Message::Failed("Not visible", why))),
        );
    }
    // The tailnet live while its page shows and tailscaled runs: tailscaled's bus says when
    // to read it again (`vpn::tailnet`), for state, settings and peers alike.
    if open == Some(PanelKind::Desk)
        && app.panels.desk.page() == desk::DeskPage::Tailscale
        && app.vpn.tailscale == Some(true)
    {
        subs.push(crate::subs::tailnet().map(|t| Message::Desk(desk::Message::Tailnet(t))));
    }
    // WARP followed while its page shows and its service runs: warp-cli is read again every
    // two seconds (`vpn::warp_live`), so "Connecting" turns to "Connected" on its own.
    if open == Some(PanelKind::Desk)
        && app.panels.desk.page() == desk::DeskPage::Warp
        && app.vpn.warp == Some(true)
    {
        subs.push(crate::subs::warp().map(|w| Message::Desk(desk::Message::WarpInfo(w))));
    }
    // The switcher's pictures move with their windows while it is open (a playing video
    // plays): the compositor hands over a new picture each time a window changes.
    if open == Some(PanelKind::Overview) {
        subs.push(
            Subscription::run_with(overview::live_jobs(&app.panels.overview, &app.hypr), |j| {
                let j = j.clone();
                crate::services::stream::forever("previews", move || {
                    crate::services::previews::live(j.clone())
                })
            })
            .map(|f| Message::Overview(overview::Message::Live(f))),
        );
    }
    // The file picker's folder kept current while it shows (GTK's chooser follows its folder
    // with a GFileMonitor; Finder's panels too): a download finishing, a file made by
    // another app.
    if open == Some(PanelKind::Files)
        && let Some(dir) = files::watching(&app.panels.files)
    {
        subs.push(crate::subs::folder(dir).map(|()| Message::Files(files::Message::Changed)));
        // Drives plugged in or pulled out: the sidebar's drives read again.
        subs.push(crate::subs::drives().map(|()| Message::Files(files::Message::Drives)));
    }
    // Media position is not signalled: read it while the Desk shows the song's place (its
    // column's Now, or the Now page), every 2 s, and drawn again each second: one rate (its
    // times are to the second, and a lyric line comes within it; the media panel's ten a
    // second for "smooth progress" was motion's leftover: CRITIQUE A24).
    let playing = media::current(&app.panels.media, &app.media).is_some_and(|p| p.playing);
    if playing
        && open == Some(PanelKind::Desk)
        && matches!(
            app.panels.desk.page(),
            desk::DeskPage::Main | desk::DeskPage::Now
        )
    {
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_secs(2))
                .map(|_| Message::Media(media::Message::Poll)),
        );
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_secs(1))
                .map(|_| Message::Media(media::Message::Tick)),
        );
        // The next lyric line, drawn when it starts (the page's own lyrics only: the main
        // page shows none).
        if app.panels.desk.page() == desk::DeskPage::Now
            && let Some(p) = media::current(&app.panels.media, &app.media)
            && let Some((song, line, wait)) = media::next_line(&app.panels.media, p)
        {
            subs.push(
                kestrel_runtime::time::once_at((song, line), std::time::Instant::now() + wait)
                    .map(|_| Message::Media(media::Message::Tick)),
            );
        }
    }
    Subscription::batch(subs)
}

/// A panel closed (or another took its place) without its question answered: the app or
/// service waiting on it hears "cancelled". The one place this happens, for every panel that
/// holds a question (the file picker, "Open with", the password prompt).
pub(crate) fn closed(app: &mut App, kind: PanelKind) {
    match kind {
        PanelKind::Files => files::closed(&mut app.panels.files),
        PanelKind::OpenWith => open_with::closed(&mut app.panels.open_with),
        PanelKind::Auth => app.panels.auth.closed(),
        PanelKind::Desk => {
            desk::closed(&mut app.panels.desk);
            // The machine read for this opening is not kept for the next (stale by then).
            desk::system::left(&mut app.panels.desk);
            media::closed(&mut app.panels.media);
            app.panels.notifications.searching = false;
            // An answer half typed goes with it, as a search does (its field and the keyboard
            // were the Desk's).
            app.panels.notifications.replying = None;
        }
        // Its pictures in GPU memory go: two full-size buffers a window, not kept closed.
        PanelKind::Overview => overview::closed(&mut app.panels.overview),
        // The choice goes with it (and a colour picker's frozen screen); a share asked for
        // and not chosen is answered "cancelled" (the app waiting hears it at once).
        // A script's question closed unanswered: it hears "cancelled" at once.
        PanelKind::Command => {
            if let Some((id, _, _)) = app.panels.command.dmenu.take() {
                crate::ipc::answer(id, String::new());
            }
            // The selection it was opened with goes with it (A24).
            command::closed(&mut app.panels.command);
        }
        // Asked and not answered (Esc, another panel): the app hears "cancelled" at once.
        PanelKind::Share => {
            if let Some(a) = app.panels.share.asking.take() {
                crate::ipc::answer(a.id, String::new());
            }
        }
        // The picture and its marks go with it (megabytes).
        PanelKind::Markup => app.panels.markup = markup::State::default(),
        PanelKind::Picker => {
            if let Some(p) = app.panels.picker.area()
                && let picker::Purpose::Share { id, .. } = p.purpose
            {
                crate::ipc::answer(id, String::new());
            }
            if let Some(id) = app.panels.picker.asked() {
                crate::services::screenshot_portal::answer(
                    id,
                    crate::services::screenshot_portal::Answer::Cancel,
                );
            }
            // The choice ends; the part last chosen stays for R.
            app.panels.picker.choosing = None;
        }
        _ => {}
    }
}

/// Closes the open panel, then sends `then` once the compositor shows its surface gone
/// (`App::after_close`).
pub(crate) fn close_then(app: &mut crate::app::App, then: AppMessage) -> Task<AppMessage> {
    app.after_close = Some(then);
    // Read again once closed: the layer list shows when the surface is gone (and the
    // `closelayer` event reads it again if this read was too early).
    Task::done(AppMessage::Close).chain(Task::perform(crate::services::hyprland::snapshot(), |s| {
        match s {
            Some(s) => AppMessage::HyprRead(s),
            None => AppMessage::Batch(Vec::new()),
        }
    }))
}

/// Carries out a panel's action. `wrap` turns the panel's own messages into the shell's.
/// A result as the shell's message: nothing on success, else `what` failed and why, said on
/// the island.
pub(crate) fn failed(what: &str, r: Result<(), String>) -> AppMessage {
    match r {
        Ok(()) => AppMessage::Batch(Vec::new()),
        Err(why) => AppMessage::Failed(what.to_string(), why),
    }
}

pub(crate) fn perform<M: Send + 'static>(
    app: &mut crate::app::App,
    action: Action<M>,
    wrap: fn(M) -> AppMessage,
) -> Task<AppMessage> {
    match action {
        Action::None => Task::none(),
        Action::Run(t) => t.map(wrap),
        Action::Close => Task::done(AppMessage::Close),
        Action::Answer(id, text) => {
            crate::ipc::answer(id, text);
            Task::none()
        }
        Action::Dispatch(a) => Task::done(AppMessage::Dispatch(a)),
        Action::CloseThen(a) => close_then(app, AppMessage::Dispatch(a)),
        Action::CloseThenDo(c) => close_then(app, AppMessage::Command(c)),
        Action::Change(c) => app.change(c),
        Action::ChangeThen(c, m) => app.change(c).chain(Task::done(wrap(m))),
        Action::Do(c) => app.command(c),
        Action::Chosen(p) => match app.file_answer.take() {
            Some(reply) => Task::done(reply(p)),
            None => Task::none(),
        },
        Action::Ask(r) => Task::done(AppMessage::FileRequest(r)),
        Action::Open { kind, output, at } => app.open_panel(kind, output, at),
        Action::Settings(page) => Task::done(AppMessage::Command(crate::api::Command::Settings(
            Some(page),
        ))),
        Action::WindowRule(class) => Task::done(AppMessage::RuleFor(class)),
        Action::ReadHyprland => Task::perform(crate::services::hyprland::snapshot(), |s| match s {
            Some(s) => AppMessage::HyprRead(s),
            None => AppMessage::Batch(Vec::new()),
        }),
        Action::Type(text) => {
            let (address, class) = (
                app.hypr.window_address.clone(),
                app.hypr.window_class.clone(),
            );
            Task::perform(
                crate::panels::clipboard::type_into(text, address, class),
                |r| failed("Not pasted", r),
            )
        }
        Action::PasteClip { key, paste } => {
            let (address, class) = (
                app.hypr.window_address.clone(),
                app.hypr.window_class.clone(),
            );
            Task::perform(
                async move {
                    crate::panels::clipboard::clip_copy(key).await?;
                    if paste && !class.is_empty() {
                        crate::panels::clipboard::paste_into(&address, &class).await?;
                    }
                    Ok(())
                },
                move |r| failed(if paste { "Not pasted" } else { "Not copied" }, r),
            )
        }
        Action::SetWallpaper(p) => {
            let s = p.to_string_lossy().into_owned();
            // Saved by the disk writer, in order with the other changes to config.toml.
            let keep = s.clone();
            crate::disk::write(move || crate::config::set_wallpaper(&keep));
            app.config.wallpaper = Some(s);
            Task::done(AppMessage::ReloadWallpaper)
        }
        Action::WallpaperFolder(p) => {
            let h = std::env::var("HOME").unwrap_or_default();
            let shown = match p.strip_prefix(&h) {
                Ok(rest) => format!("~/{}", rest.display()),
                Err(_) => p.display().to_string(),
            };
            let keep = shown.clone();
            crate::disk::write(move || {
                crate::config::set(&[], "wallpaper_dir", toml_edit::value(keep));
            });
            app.config.wallpaper_dir = Some(shown);
            Task::done(AppMessage::Command(crate::api::Command::toggle(
                crate::panels::PanelKind::Wallpaper,
            )))
        }
        Action::AskFile { request, reply } => {
            app.file_answer = Some(Box::new(move |p| wrap(reply(p))));
            Task::done(AppMessage::Close).chain(Task::done(AppMessage::FileRequest(request)))
        }
        Action::Notice(icon, title) => {
            app.say(crate::app::Said::Reply {
                icon,
                title,
                sub: String::new(),
            });
            Task::none()
        }
        Action::HideNotice => {
            app.hide_osd();
            Task::none()
        }
        Action::Note(n) => app.note(n),
        Action::TellWhen(ask) => app.tell_when(ask),
        Action::Undoable(u) => app.undoable(u),
        Action::Undo => app.undo(),
        Action::Try(what, t) => t.map(move |r| failed(what, r)),
        Action::Failed(what, why) => Task::done(AppMessage::Failed(what, why)),
        Action::Many(v) => Task::batch(v.into_iter().map(|a| perform(app, a, wrap))),
    }
}

/// Surface `kind`'s height now: its own (`Sizes::height`), else its view's, measured once per
/// update (`App::core_height`) and here before that (laid out at its final size from the first
/// frame: docs/design/FUNCTIONS.md, "declared sizes").
pub(crate) fn height(app: &App, kind: PanelKind) -> Option<f32> {
    let spec = registry::of(kind);
    if let Some(own) = spec.size.height {
        let (p, cx) = super::cx::of(app);
        return own(p, &cx);
    }
    Some(match app.core_height {
        Some((k, h)) if k == kind => h,
        _ => kestrel_ui::measure(&core_view(app, kind), spec.width()),
    })
}
