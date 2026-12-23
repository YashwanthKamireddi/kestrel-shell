//! What the shell listens to (services, timers, input), each only while it is needed.

use super::*;

pub(crate) fn subscription(app: &App) -> Subscription<Message> {
    let mut subs = vec![
        // The system agents (polkit passwords, Wi-Fi secrets, Bluetooth pairing): in the shell
        // only when no prompt process owns them (`kestrel prompt`, src/prompt.rs).
        if separate_prompts() {
            Subscription::none()
        } else {
            Subscription::batch([
                crate::subs::polkit().map(Message::Polkit),
                crate::subs::bt_agent().map(Message::BtAsk),
                crate::subs::wifi_agent().map(Message::WifiAsk),
                crate::subs::keyring().map(Message::KeyringAsk),
            ])
        },
        crate::subs::hyprland().map(Message::Hypr),
        crate::subs::clock().map(|()| Message::Minute),
        // The update loop pings systemd's watchdog: a freeze stops the pings, and so does a
        // stuck render thread (`watchdog::alive`); systemd restarts the shell.
        match crate::watchdog::checking_interval() {
            Some(every) => kestrel_runtime::time::every(every).map(|_| Message::Alive),
            None => Subscription::none(),
        },
        // The bars' first frames lit, until systemd is told the shell is ready (a channel:
        // nothing runs while nothing is sent).
        if app.first_light.is_some() {
            Subscription::run(crate::latency::first_lit).map(|(tag, at)| Message::FirstLit(tag, at))
        } else {
            Subscription::none()
        },
        if app.config.clock.seconds {
            crate::subs::seconds().map(|()| Message::Second)
        } else {
            Subscription::none()
        },
        crate::app::route::subscription(app).map(Message::Panel),
        crate::ipc::subscription().map(|i| match i {
            crate::ipc::Incoming::Do(c, None) => Message::Command(c),
            crate::ipc::Incoming::Do(c, Some(at)) => Message::Sent(at, c),
            crate::ipc::Incoming::Ask(id, q) => Message::Asked(id, q),
            crate::ipc::Incoming::Subscribe(s) => Message::Subscribe(s),
        }),
        // Always on: volume pop-ups, power mode on the charger, notifications.
        crate::subs::audio().map(Message::Audio),
        crate::subs::power().map(Message::Power),
        crate::subs::keyboard_light().map(|(level, top)| Message::KeyboardLight(level, top)),
        crate::subs::backlight().map(Message::Backlight),
        crate::subs::displays().map(|why| Message::Failed("Displays not set".into(), why)),
        crate::subs::notifications().map(Message::Notification),
        // What gets copied (screenshots too) shows in the island.
        crate::subs::copied().map(Message::Copied),
        // The histories (clipboard, notifications) are written only once this key came.
        crate::subs::history_key().map(Message::HistoryKey),
        // Apps asking for a file get kestrel's picker.
        crate::subs::portal().map(|e| match e {
            services::portal::Event::File(services::filechooser::Event::Ask(r)) => {
                Message::FileRequest(*r)
            }
            services::portal::Event::File(services::filechooser::Event::Gone(id)) => {
                Message::FileGone(id)
            }
            services::portal::Event::OpenWith(e) => Message::OpenWith(e),
            services::portal::Event::Shot(e) => Message::ScreenshotAsk(e),
        }),
        // Bluetooth too: devices connecting and leaving show an OSD.
        crate::subs::bluetooth().map(Message::Bt),
        // The user layer: live config and init.lua.
        crate::subs::config_files().map(Message::ConfigFile),
        crate::subs::lua().map(Message::Lua),
        // Apps installed, updated or removed: their names and icons drawn again.
        crate::subs::desktop_entries().map(|()| Message::Entries),
    ];
    // The live colour picker's pictures of the screen around the pointer.
    if let Some(c) = app.panels.picker.colour() {
        let size = (c.screen.0 as i32, c.screen.1 as i32);
        subs.push(
            Subscription::run_with((c.monitor.clone(), size), |(name, size)| {
                crate::services::screenshot::live(name.clone(), *size)
            })
            .map(Message::ColourSample),
        );
    }
    // The shortcuts on screen: their helper runs only while they are on (`services::keys`), and
    // the pill's time is checked only while one shows.
    if app.keys_on {
        subs.push(Subscription::run(crate::services::keys::stream).map(Message::Key));
    }
    if app.keys_shown.is_some() {
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_millis(250))
                .map(|_| Message::KeysTick),
        );
    }
    // The live wallpaper: its threads' news (a channel, idle while nothing is sent); the lock
    // state and the shader's file only while they matter; one wake when its decoder is due to
    // be freed.
    subs.push(crate::subs::live_events().map(Message::Live));
    // The lock state always: agents are refused while the session is locked (`app::query`),
    // whatever the wallpaper is.
    subs.push(crate::subs::locked().map(|l| Message::Live(live::Msg::Locked(l))));
    subs.push(crate::subs::session_changes().map(Message::Session));
    if let Some((path, live::Kind::Shader)) = &app.live.current {
        subs.push(
            crate::subs::shader_saved(path.clone()).map(|()| Message::Live(live::Msg::ShaderSaved)),
        );
    }
    if let Some(at) = app.live_deadline() {
        subs.push(crate::subs::at(at).map(|_| Message::Live(live::Msg::Tick)));
    }
    // System health notices (Settings › Notifications), only while they are wanted.
    if app.config.notifications.health {
        subs.push(crate::subs::low_space().map(Message::LowSpace));
        subs.push(crate::subs::failed_units().map(Message::FailedUnits));
        subs.push(crate::subs::apps_killed().map(Message::AppKilled));
        subs.push(crate::subs::apps_crashed().map(Message::AppCrashed));
        subs.push(crate::subs::restart_needed().map(Message::RestartNeeded));
    }
    // What more than the bar reads (`running`), whatever the bar shows; the rest only while a
    // configured module uses them (`modules::needs`).
    let running = running(app);
    let needs = crate::modules::needs(&app.config.bar);
    let when = |on: bool, sub: Subscription<Message>| if on { sub } else { Subscription::none() };
    subs.push(when(
        running.network,
        crate::subs::network().map(|s| Message::Net(Box::new(s))),
    ));
    subs.push(when(running.network, crate::subs::vpn().map(Message::Vpn)));
    // Always asked: the stream finds out off the UI thread whether it is installed, and says
    // nothing where it is not (the tile shows once it spoke: `App::effects_seen`).
    subs.push(crate::subs::effects().map(Message::Effects));
    subs.push(when(
        running.media,
        crate::subs::mpris().map(Message::Media),
    ));
    subs.push(when(
        running.camera,
        crate::subs::camera().map(Message::Camera),
    ));
    // Dictation's state: an inotify watch, nothing while voxtype is quiet or not there.
    subs.push(crate::subs::dictation().map(Message::Dictation));
    // The ports' readings (a 3 s scan), only while the ports module or panel shows them.
    subs.push(when(
        running.ports,
        crate::subs::ports().map(Message::Ports),
    ));
    subs.push(when(
        needs.netspeed,
        crate::subs::netspeed().map(Message::NetRate),
    ));
    // Memory short: caches let go (systemd's memory pressure protocol).
    subs.push(crate::subs::pressure().map(|()| Message::Pressure));
    // Screen time counts only while someone is there.
    subs.push(crate::subs::away().map(Message::Away));
    // Caffeine as the idle manager holds it, when that is kestrel idle.
    subs.push(crate::subs::idle_caffeine().map(Message::CaffeineHeld));
    // Tell me when…: only while something is asked for.
    subs.push(when(
        !app.watches.is_empty(),
        crate::subs::watches(app.watches.clone()).map(Message::Told),
    ));
    subs.push(when(
        running.containers,
        crate::subs::containers().map(Message::Containers),
    ));
    subs.push(when(
        running.agents,
        crate::subs::agents().map(Message::Agents),
    ));
    // The projects' checks on GitHub: asked only after a push (inotify on their refs), followed
    // while a run is under way. Always on: Desk › Agents and the island read them.
    subs.push(crate::subs::ci(app.config.agents.projects()).map(Message::Ci));
    // Who has the screen: the privacy indicator, banners held while it is shared, and agents
    // refused while it is (`App::agents_refused`).
    subs.push(when(
        running.screen_shared,
        crate::subs::screen_shared().map(Message::ScreenShared),
    ));
    subs.push(when(running.tray, crate::subs::tray().map(Message::Tray)));
    // AirPods: their own channel, only while a pair is connected (whatever the bar shows: the
    // Desk's AirPods page and Bluetooth row, and their low-battery warnings, read it).
    if let Some(d) = crate::panels::desk::column::pods::device(&app.bt) {
        // Apple's channel takes one listener only: a test copy (KESTREL_NO_AIRPODS, set by the
        // rig) leaves it to the real shell.
        if std::env::var_os("KESTREL_NO_AIRPODS").is_none() {
            subs.push(crate::subs::airpods(&d.path).map(Message::Pods));
        }
    }
    subs.push(when(
        running.system,
        crate::subs::system().map(Message::System),
    ));
    subs.push(when(
        needs.updates,
        crate::subs::updates().map(Message::Updates),
    ));
    subs.push(when(
        running.weather,
        crate::subs::weather(
            app.config.weather_city.as_deref(),
            app.config.weather_latitude,
            app.config.weather_longitude,
        )
        .map(Message::Weather),
    ));
    // Banners, the OSD and the island's flash leave at their own time: one wake at the
    // earliest (was a 200 ms poll, up to 200 ms late).
    let next = app
        .toasts
        .iter()
        // Waiting for the open surface over their lane: their time stands still.
        .filter(|_| !app.banner_waiting)
        .map(|t| t.until)
        // Held under the pointer: the island's pop-up and flash wait (`App::hold_island`).
        .chain(
            app.osd
                .as_ref()
                // Dictation's lasts while dictation does: no time of its own.
                .filter(|o| !app.island_held() && o.kind != crate::app::PopUp::Dictation)
                .map(|o| o.until),
        )
        .chain(
            app.flash
                .as_ref()
                .filter(|_| !app.island_held())
                .map(|f| f.until),
        )
        .chain(app.expand_grace)
        .chain(app.privacy.hold)
        .min();
    if let Some(next) = next {
        subs.push(crate::subs::at(next).map(Message::Expire));
    }
    // The visualiser listens only while its bars are on screen (`App::vis_shown`). Its bars
    // move on the bars' render threads, woken by each reading (`render::Visualiser`): nothing
    // on this thread ticks for them (a 33 ms timer here stepped them, and 120 ms while silent).
    if app.vis_shown() {
        subs.push(crate::subs::level().map(|()| Message::Level));
    }
    // Live levels, only while the Desk's Sound page is open: the output, the microphone and
    // every app stream playing (each measured on its own output, wherever it plays). Settings
    // shows no live levels (its Sound page is preferences: DESIGN-SYSTEM §9 rule 7).
    let mixer_shown = app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Desk)
        && app.panels.desk.page() == panels::desk::DeskPage::Sound;
    if mixer_shown {
        let streams: Vec<u32> = app
            .audio
            .apps
            .iter()
            .flat_map(|a| a.streams.iter().copied())
            .collect();
        subs.push(crate::subs::meters(streams).map(Message::Meters));
    }
    // A timer's end or an alarm: one wake at the wall-clock time (right after a sleep too).
    if let Some(at) = app.clocks.next_due() {
        subs.push(crate::subs::wall_at(at).map(|()| Message::ClocksDue));
    }
    // The agents' times count once a second while the Desk shows them (its column's Agents
    // or their page) with a session in it.
    if !app.coding.sessions.is_empty()
        && (app.desk_on(panels::desk::DeskPage::Agents)
            || app.desk_on(panels::desk::DeskPage::Main))
    {
        subs.push(crate::subs::ticks(0).map(|()| Message::Tick));
    }
    // The agents' bubble, all done, goes after a while: one wake then (the module's drawing
    // only; the sessions are tracked above whatever the bar shows).
    if app.config.bar.contains("agents")
        && let Some(at) =
            crate::modules::agents::done_until(&app.coding.sessions, std::time::SystemTime::now())
    {
        subs.push(crate::subs::wall_at(at).map(|()| Message::Tick));
    }
    // A running timer, stopwatch or focus session counts once a second, as each one's second
    // passes, while any shown surface shows one (the island at rest, the Desk's column or its
    // Now page: each says so from what it draws). Nothing wakes for a paused one, an alarm, or
    // a hidden one.
    let desk_open = app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Desk);
    if app.clocks_shown() || (desk_open && panels::desk::shows_clocks(&crate::app::cx::desk(app))) {
        for phase in app.clocks.ticking() {
            subs.push(crate::subs::ticks(phase).map(|()| Message::Tick));
        }
    }
    if app.hypr.screencast && app.hypr.recording.is_some() {
        // The recording timer: once a second.
        subs.push(kestrel_runtime::time::every(Duration::from_secs(1)).map(|_| Message::Tick));
    }
    Subscription::batch(subs)
}

/// The optional services that run whatever the bar shows, because something other than a bar
/// module reads them (DESIGN-v2 §11 rule 7: a module draws; it never switches a service on).
/// The bar-only ones are `modules::needs`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Running {
    /// The coding agents' sessions (`services::agents`): read by the "needs you" and plan-limit
    /// notices, `kestrel agent next`, `kestrel q agents`, MCP's `query`, subscribers, the
    /// Desk's Agents and the island, and fed by the agents' hooks (`kestrel agent event`,
    /// `agent status`) at any time. Always on: it only wakes for a change (inotify, a pidfd,
    /// an event, herdr's subscription), so it costs nothing while no agent runs.
    pub agents: bool,
    /// Wi-Fi, Ethernet and the VPNs (NetworkManager's signals): the Desk's Quick tiles and
    /// Network section, the Wi-Fi page, the lock-free reads. Always on (signals only).
    pub network: bool,
    /// The players (MPRIS signals): the Desk's Now, the island, `kestrel q media`, MCP. Always
    /// on (signals only).
    pub media: bool,
    /// The weather: the Desk's Today, the island, night light's sunset. Asked only with a
    /// place set (`subs::weather`), every 30 minutes.
    pub weather: bool,
    /// Who shares the screen (PipeWire): agents are refused while it is shared
    /// (`App::agents_refused`), and the privacy indicator and held banners read it.
    pub screen_shared: bool,
    /// The ports a dev server listens on (a 3 s scan): only while the bar shows what runs
    /// (`modules::running`; Command reads its own).
    pub ports: bool,
    /// Which apps use a camera (inotify on /dev/video* and PipeWire's picture, nothing
    /// polled): the privacy indicator, the Privacy sheet and Settings › Privacy's recent
    /// list. Always on (it was only with the privacy module, and the camera never showed in
    /// the sheet or the recent list without it).
    pub camera: bool,
    /// The tray's apps (StatusNotifier signals): the Tray sheet (Command's `tray`) as well as
    /// the module. Always on.
    pub tray: bool,
    /// CPU, memory and heat (a /proc read every few seconds): the "Running hot" and "Memory
    /// nearly full" warnings read it as well as the module. Always on.
    pub system: bool,
    /// The containers' count: only while the bar shows what runs (it asks the engine,
    /// which starts podman's socket).
    pub containers: bool,
}

pub(crate) fn running(app: &App) -> Running {
    let needs = crate::modules::needs(&app.config.bar);
    Running {
        agents: true,
        network: true,
        media: true,
        weather: true,
        screen_shared: true,
        ports: needs.running,
        camera: true,
        tray: true,
        system: true,
        containers: needs.running,
    }
}

/// The system prompts run as their own process (`kestrel prompt`), set by kestrel.service.
pub(crate) fn separate_prompts() -> bool {
    std::env::var_os("KESTREL_SEPARATE_PROMPTS").is_some_and(|v| v == "1")
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The default bar has no agents module, and the sessions are still tracked: the notices,
    /// `agent next`, `q agents`, MCP, subscribers and the Desk read them, and hooks post to
    /// them (critique A1: all of it was silently empty with the module off).
    #[test]
    fn agents_are_tracked_without_their_bar_module() {
        let (mut app, _) = boot();
        app.config = crate::config::Config::default();
        assert!(!app.config.bar.contains("agents"));
        assert!(running(&app).agents);
    }

    /// The same flaw elsewhere: what the Desk, the island, the reads and the agents' policy
    /// show runs on a bar with none of the modules that once switched it on.
    #[test]
    fn what_more_than_the_bar_reads_runs_whatever_the_bar_shows() {
        let (mut app, _) = boot();
        app.config = crate::config::Config::default();
        app.config.bar.left.clear();
        app.config.bar.center.clear();
        app.config.bar.right.clear();
        let r = running(&app);
        assert!(r.network && r.media && r.weather && r.screen_shared);
        assert!(r.camera && r.tray && r.system);
        assert!(!r.ports && !r.containers);
    }
}
