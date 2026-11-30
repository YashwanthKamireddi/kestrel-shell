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
        // The update loop pings systemd's watchdog: a freeze stops the pings and systemd
        // restarts the shell.
        match crate::watchdog::interval() {
            Some(every) => kestrel_runtime::time::every(every).map(|_| Message::Alive),
            None => Subscription::none(),
        },
        if app.config.clock.seconds {
            crate::subs::seconds().map(|()| Message::Second)
        } else {
            Subscription::none()
        },
        panels::subscription(app).map(Message::Panel),
        crate::ipc::subscription().map(Message::Ipc),
        // Always on: volume pop-ups, power mode on the charger, notifications.
        crate::subs::audio().map(Message::Audio),
        crate::subs::power().map(Message::Power),
        crate::subs::keyboard_light().map(|(level, top)| Message::KeyboardLight(level, top)),
        crate::subs::notifications().map(Message::Notification),
        // What gets copied (screenshots too) shows in the island.
        crate::subs::copied().map(Message::Copied),
        // Apps asking for a file get kestrel's picker.
        crate::subs::portal().map(|e| match e {
            services::portal::Event::File(services::filechooser::Event::Ask(r)) => {
                Message::FileRequest(r)
            }
            services::portal::Event::File(services::filechooser::Event::Gone(id)) => {
                Message::FileGone(id)
            }
            services::portal::Event::OpenWith(e) => Message::OpenWith(e),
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
    // The Wi-Fi bars lighting up: one wake as each next bar lights (`tok::WIFI_STEP` apart),
    // at that moment, not a 30 ms timer that rebuilt the bar three times per step and drew
    // the step up to 30 ms late.
    if let Some(next) = app.wifi_lit.map(wifi_step_after) {
        subs.push(crate::subs::at(next).map(|_| Message::WifiLight));
    }
    // The wallpaper's fade, a frame at a time while it plays (`App::wallpaper_fade_frame`).
    if app.wallpaper_fade.is_some() {
        subs.push(
            kestrel_runtime::time::every(std::time::Duration::from_millis(8))
                .map(|_| Message::WallpaperFade),
        );
    }
    // The live wallpaper: its threads' news (a channel, idle while nothing is sent); the lock
    // state and the shader's file only while they matter; one wake when its decoder is due to
    // be freed.
    subs.push(crate::subs::live_events().map(Message::Live));
    if let Some((path, kind)) = &app.live.current {
        if app.config.live.pauses_for("locked") {
            subs.push(crate::subs::locked().map(|l| Message::Live(live::Msg::Locked(l))));
        }
        if *kind == live::Kind::Shader {
            subs.push(
                crate::subs::shader_saved(path.clone())
                    .map(|()| Message::Live(live::Msg::ShaderSaved)),
            );
        }
    }
    if let Some(at) = app.live_deadline() {
        subs.push(crate::subs::at(at).map(|_| Message::Live(live::Msg::Tick)));
    }
    // System health notices (Settings › Notifications), only while they are wanted.
    if app.config.notifications.health {
        subs.push(crate::subs::low_space().map(Message::LowSpace));
        subs.push(crate::subs::failed_units().map(Message::FailedUnits));
    }
    // The rest only while a configured module uses them.
    let needs = crate::modules::needs(&app.config.bar);
    let when = |on: bool, sub: Subscription<Message>| if on { sub } else { Subscription::none() };
    subs.push(when(
        needs.network,
        crate::subs::network().map(|s| Message::Net(Box::new(s))),
    ));
    subs.push(when(needs.network, crate::subs::vpn().map(Message::Vpn)));
    subs.push(when(needs.media, crate::subs::mpris().map(Message::Media)));
    subs.push(when(
        needs.camera,
        crate::subs::camera().map(Message::Camera),
    ));
    // The ports module's readings, only while it is on the bar.
    subs.push(when(needs.ports, crate::subs::ports().map(Message::Ports)));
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
    subs.push(when(
        needs.containers,
        crate::subs::containers().map(Message::Containers),
    ));
    // A drive plugged in: its pop-up (Settings › Notifications › Pop-ups › Devices).
    subs.push(when(
        app.pop_up_on(PopUp::Devices),
        crate::subs::plugged().map(Message::Plugged),
    ));
    // Who has the screen: the privacy indicator, and banners held while it is shared.
    subs.push(when(
        needs.camera || app.config.notifications.quiet_while_sharing,
        crate::subs::screen_shared().map(Message::ScreenShared),
    ));
    subs.push(when(needs.tray, crate::subs::tray().map(Message::Tray)));
    // AirPods: their own channel, only while a pair is connected.
    if needs.airpods
        && let Some(d) = crate::panels::pods::device(&app.bt)
    {
        // Apple's channel takes one listener only: a test copy (KESTREL_NO_AIRPODS, set by the
        // rig) leaves it to the real shell.
        if std::env::var_os("KESTREL_NO_AIRPODS").is_none() {
            subs.push(crate::subs::airpods(&d.path).map(Message::Pods));
        }
    }
    subs.push(when(
        needs.system,
        crate::subs::system().map(Message::System),
    ));
    subs.push(when(
        needs.updates,
        crate::subs::updates().map(Message::Updates),
    ));
    subs.push(when(
        needs.weather,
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
        .map(|t| t.until)
        // Held under the pointer: the island's pop-up and flash wait (`App::hold_island`).
        .chain(
            app.osd
                .as_ref()
                .filter(|_| !app.island_held())
                .map(|o| o.until),
        )
        .chain(
            app.flash
                .as_ref()
                .filter(|_| !app.island_held())
                .map(|f| f.until),
        )
        .chain(app.expand_grace)
        .chain(app.privacy_hold)
        .min();
    if let Some(next) = next {
        subs.push(crate::subs::at(next).map(Message::Expire));
    }
    // Something in progress breathes (charging, Wi-Fi connecting): 20 frames a second, only
    // while it lasts, never in game mode.
    // The visualiser listens only while its bars are on screen (`App::vis_shown`). Its bars
    // move on the bars' render threads, woken by each reading (`render::Visualiser`): nothing
    // on this thread ticks for them (a 33 ms timer here stepped them, and 120 ms while silent).
    if app.vis_shown() {
        subs.push(crate::subs::level().map(Message::Level));
    }
    // Live levels, only while the Sound page is open: the output, the microphone and every
    // app stream playing (each measured on the output it plays on).
    let mixer_shown = (app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Control)
        && app.panels.control.page == panels::control::Page::Output)
        || (app.settings_window.is_some() && panels::settings::on_sound(&app.panels.settings));
    if mixer_shown {
        let default = app.audio.default_sink.clone();
        let streams: Vec<(u32, String)> = app
            .audio
            .apps
            .iter()
            .flat_map(|a| {
                let sink = if a.sink.is_empty() {
                    default.clone()
                } else {
                    a.sink.clone()
                };
                a.streams.iter().map(move |i| (*i, sink.clone()))
            })
            .collect();
        subs.push(crate::subs::meters(streams).map(Message::Meters));
    }
    // A timer's end or an alarm: one wake at the wall-clock time (right after a sleep too).
    if let Some(at) = app.clocks.next_due() {
        subs.push(crate::subs::wall_at(at).map(|()| Message::ClocksDue));
    }
    // A running timer or stopwatch counts in the island once a second, as each second passes,
    // only while someone can see it (nothing wakes for a paused one, an alarm, or a hidden one).
    if app.clocks_shown()
        && let Some(phase) = app.clocks.ticking()
    {
        subs.push(crate::subs::ticks(phase).map(|()| Message::Breathe));
    }
    if app.hypr.screencast && app.hypr.recording.is_some() {
        // The recording timer: once a second.
        subs.push(kestrel_runtime::time::every(Duration::from_secs(1)).map(|_| Message::Breathe));
    }
    Subscription::batch(subs)
}

/// When the next of the Wi-Fi bars lights, for bars that started lighting at `lit`
/// (`modules::network::lit` steps at whole `tok::WIFI_STEP`s from it): the step boundary after
/// now (a millisecond past it, so the view's own arithmetic is surely on the new step).
pub(crate) fn wifi_step_after(lit: Instant) -> Instant {
    let step = crate::motion::secs(tok::WIFI_STEP).max(0.001);
    let done = (lit.elapsed().as_secs_f32() / step).floor() + 1.0;
    lit + Duration::from_secs_f32(done * step) + Duration::from_millis(1)
}

/// The system prompts run as their own process (`kestrel prompt`), set by kestrel.service.
pub(crate) fn separate_prompts() -> bool {
    std::env::var_os("KESTREL_SEPARATE_PROMPTS").is_some_and(|v| v == "1")
}
