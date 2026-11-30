//! Readings from system services (sound, network, Bluetooth, power, media, Hyprland…).

use super::super::*;

#[allow(clippy::too_many_lines)]
pub(crate) fn handle(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::HyprRead(s) => {
            let s = s.with_events_of(&app.hypr);
            handle(app, Message::Hypr(s))
        }
        Message::Hypr(s) => {
            app.hypr_seen += 1;
            // An app the bar has not shown before: its icon prepared off the UI thread first,
            // then the state shown (the workspaces drew it from disk while drawing: 25 ms at
            // start, 2026-11-23). A newer state drops this one.
            let new: Vec<String> = s
                .workspaces
                .iter()
                .map(|w| w.app.clone())
                .filter(|a| !a.is_empty() && !app.icons_ready.contains(a))
                .collect();
            if new.is_empty() {
                return hypr_state(app, s);
            }
            // Known ready only once warmed (`HyprReady`): marked here, a second state arriving
            // while the first was still being warmed was shown at once, and the bar read the
            // icon itself (kitty's, at every start).
            let seen = app.hypr_seen;
            // Nothing is applied until the icons are warm (`HyprReady`).
            app.touched = Touched::NONE;
            Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        for class in &new {
                            crate::ui::core::warm_app_icon(class, crate::modules::workspaces::ICON);
                        }
                    })
                    .await;
                    s
                },
                move |s| Message::HyprReady(seen, s),
            )
        }
        Message::HyprReady(seen, s) => {
            // Its apps' icons are warm now, whether or not a newer state came meanwhile.
            app.icons_ready.extend(
                s.workspaces
                    .iter()
                    .filter(|w| !w.app.is_empty())
                    .map(|w| w.app.clone()),
            );
            if seen == app.hypr_seen {
                hypr_state(app, s)
            } else {
                // Dropped for a newer state: the icons are ready, nothing else changed.
                app.touched = Touched::NONE;
                Task::none()
            }
        }
        Message::Entries => {
            // An app's icon may now be another file: the ones the bar and the sound lists show
            // prepared again off the UI thread (as when they first came), then drawn.
            let classes: Vec<String> = app
                .hypr
                .workspaces
                .iter()
                .map(|w| w.app.clone())
                .filter(|a| !a.is_empty())
                .collect();
            let sounds: Vec<_> = app
                .audio
                .apps
                .iter()
                .chain(&app.audio.recorders)
                .cloned()
                .collect();
            let tray = app.tray.items.clone();
            Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        for class in &classes {
                            crate::ui::core::warm_app_icon(class, crate::modules::workspaces::ICON);
                        }
                        for a in &sounds {
                            if let Some(p) = a.icon_path() {
                                crate::ui::warm_picture(
                                    &p,
                                    crate::panels::settings::AUDIO_APP_ICON,
                                );
                                crate::ui::warm_picture(&p, crate::panels::control::AUDIO_APP_ICON);
                            }
                        }
                        for item in &tray {
                            crate::modules::tray::warm(item);
                        }
                    })
                    .await;
                },
                |()| Message::EntriesReady,
            )
        }
        // Every surface is drawn again after an update.
        Message::EntriesReady => Task::none(),
        Message::Audio(s) => {
            app.audio_seen += 1;
            // An app playing or recording that the sound lists have not shown: its icon
            // prepared off the UI thread first, at the sizes the lists draw it (Settings' 20,
            // the control centre's 24), then the state shown; a newer state drops this one
            // (the Sound page decoded it while drawing, the journal's UI-thread warning).
            let new: Vec<_> = s
                .apps
                .iter()
                .chain(&s.recorders)
                .filter(|a| !app.icons_ready.contains(&format!("audio:{}", a.icon)))
                .cloned()
                .collect();
            if new.is_empty() {
                app.audio_changed(s);
                return Task::none();
            }
            app.icons_ready
                .extend(new.iter().map(|a| format!("audio:{}", a.icon)));
            let seen = app.audio_seen;
            Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        for a in &new {
                            if let Some(p) = a.icon_path() {
                                crate::ui::warm_picture(
                                    &p,
                                    crate::panels::settings::AUDIO_APP_ICON,
                                );
                                crate::ui::warm_picture(&p, crate::panels::control::AUDIO_APP_ICON);
                            }
                        }
                    })
                    .await;
                    s
                },
                move |s| Message::AudioReady(seen, s),
            )
        }
        Message::AudioReady(seen, s) if seen == app.audio_seen => {
            app.audio_changed(s);
            Task::none()
        }
        Message::AudioReady(..) => Task::none(),
        Message::Net(s) => {
            let before = std::mem::replace(&mut app.net, *s);
            // Connected: the bar's Wi-Fi bars light up one by one (`modules::network`).
            if before.link != crate::services::network::Link::Wifi
                && app.net.link == crate::services::network::Link::Wifi
                && app.born.elapsed() > std::time::Duration::from_millis(1500)
                && crate::motion::secs(crate::theme::tok::WIFI_STEP) > 0.0
            {
                app.wifi_lit = Some(std::time::Instant::now());
            }
            app.panels.lists_changed(&app.net, &app.bt);
            app.captive_portal();
            // Settings' Network page reads its connection again when it moved (only while
            // its window is open).
            if app.settings_window.is_none() {
                return Task::none();
            }
            let a = panels::settings::network_changed(&app.panels.settings, &app.net, &before);
            panels::action::perform(app, a, |m| Message::Panel(panels::Message::Settings(m)))
        }
        Message::Bt(s) => {
            // A device connecting or leaving gets an OSD (not on the first snapshot, nor when
            // the adapter itself goes off and takes every device with it).
            if !app.bt.adapter.is_empty() && app.bt.powered && s.powered {
                for d in &s.devices {
                    let was = app
                        .bt
                        .devices
                        .iter()
                        .find(|o| o.path == d.path)
                        .is_some_and(|o| o.connected);
                    if was != d.connected {
                        log::info!(
                            "bluetooth: {} {}",
                            d.name,
                            if d.connected {
                                "connected"
                            } else {
                                "disconnected"
                            }
                        );
                        crate::lua::event(
                            "device",
                            vec![
                                ("name", crate::lua::Val::Str(d.name.clone())),
                                ("connected", crate::lua::Val::Bool(d.connected)),
                            ],
                        );
                        let mut sub = if d.connected {
                            "Connected"
                        } else {
                            "Disconnected"
                        }
                        .to_string();
                        if let (true, Some(b)) = (d.connected, d.battery) {
                            sub.push_str(&format!(" · {b}%"));
                        }
                        // AirPods report their charge a moment later, over their own channel.
                        if services::airpods::is_airpods(&d.modalias, &d.icon) {
                            app.pods_fresh = d.connected;
                        }
                        app.show_event(PopUp::Devices, device_icon(&d.icon), d.name.clone(), sub);
                    }
                }
            }
            app.bt = s;
            app.panels.lists_changed(&app.net, &app.bt);
            if crate::panels::pods::device(&app.bt).is_none() {
                app.pods = None;
                // Their panel goes with them.
                if app
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == PanelKind::Pods)
                {
                    return app.close();
                }
            }
            Task::none()
        }
        Message::Pods(p) => {
            if let Some(p) = &p
                && app.pods_fresh
                && (p.left.is_some() || p.right.is_some() || p.headset.is_some())
            {
                app.pods_fresh = false;
                log::info!("airpods: first reading");
                let name = crate::panels::pods::device(&app.bt)
                    .map_or_else(|| "AirPods".to_string(), |d| d.name.clone());
                let pct = |c: Option<services::airpods::Charge>| {
                    c.map_or_else(|| "–".to_string(), |c| format!("{}%", c.level))
                };
                let sub = match p.headset {
                    Some(h) => format!("Connected · {}%", h.level),
                    None => format!("L {}  ·  R {}", pct(p.left), pct(p.right)),
                };
                app.show_event(PopUp::Devices, Icon::Earbuds, name, sub);
                // A click opens their own panel (each bud, the case, noise control), not the
                // control centre.
                if let Some(o) = &mut app.osd {
                    o.action = Some(Message::Ipc("toggle airpods".into()));
                }
            }
            app.pods = p;
            Task::none()
        }
        Message::KeyboardLight(level, top) => {
            app.show_osd(
                PopUp::Keyboard,
                Icon::Keyboard,
                level as f32 / top.max(1) as f32,
            );
            Task::none()
        }
        Message::Power(s) => {
            // Only between two readings of the battery: one without it (UPower restarting, or
            // not answered yet) says nothing about the charger, and taken as "plugged in" it
            // showed "Charging" and switched the power mode with the charger out.
            let battery = app.power.has_battery && s.has_battery;
            let plugged_changed = battery && app.power.on_battery != s.on_battery;
            let on_battery = s.on_battery;
            if s.has_battery && app.power.percent.round() != s.percent.round() {
                crate::lua::event(
                    "battery",
                    vec![(
                        "percent",
                        crate::lua::Val::Num(f64::from(s.percent.round())),
                    )],
                );
            }
            if plugged_changed {
                crate::lua::event(
                    "power",
                    vec![
                        ("charging", crate::lua::Val::Bool(!s.on_battery)),
                        (
                            "percent",
                            crate::lua::Val::Num(f64::from(s.percent.round())),
                        ),
                    ],
                );
                let pct = format!("{:.0}%", s.percent);
                if on_battery {
                    app.show_event(PopUp::Power, Icon::Battery, "On battery".into(), pct);
                } else {
                    app.show_event(PopUp::Power, Icon::PlugZap, "Charging".into(), pct);
                }
            }
            app.battery_warning(&s);
            let before = std::mem::replace(&mut app.power, s);
            // Each source's power mode and brightness, and power saver at its charge
            // (`app::power_source`).
            app.power_by_source(&before)
        }
        Message::LowSpace(low) => app.low_space(&low),
        Message::FailedUnits(f) => app.failed_units(f),
        Message::Media(mut s) => {
            app.media_seen += 1;
            // A player's cover on the web (Spotify's, most streaming players'): fetched into the
            // cache off the UI thread, then shown as the state with its picture (it showed no
            // cover at all: only `file://` pictures were read).
            let remote: Vec<String> = s
                .players
                .iter()
                .filter(|p| p.art.is_none())
                .filter_map(|p| p.art_url.clone())
                .filter(|u| !app.art_failed.contains(u))
                .collect();
            if !remote.is_empty() {
                let seen = app.media_seen;
                return Task::perform(
                    async move {
                        for url in remote {
                            let got = services::mpris::remote_art(url.clone()).await;
                            for p in s
                                .players
                                .iter_mut()
                                .filter(|p| p.art_url.as_ref() == Some(&url))
                            {
                                p.art.clone_from(&got);
                            }
                        }
                        s
                    },
                    move |s| Message::MediaFetched(seen, s),
                );
            }
            // Its covers are decoded off the UI thread before it is shown: the bar draws a
            // cover the moment the state is applied, and its first frame has the picture.
            let cold: Vec<String> = s
                .players
                .iter()
                .filter_map(|p| p.art.clone())
                .filter(|a| !panels::media::art_ready(a))
                .collect();
            if !cold.is_empty() {
                let seen = app.media_seen;
                return Task::perform(
                    async move {
                        let _ = tokio::task::spawn_blocking(move || {
                            for a in &cold {
                                panels::media::warm_art(a);
                            }
                        })
                        .await;
                        s
                    },
                    move |s| Message::MediaReady(seen, s),
                );
            }
            media_state(app, s)
        }
        // Covers fetched: those that could not be had are not asked again (no retry loop on a
        // dead address); the state goes on as any other (its pictures warmed first).
        Message::MediaFetched(seen, s) if seen == app.media_seen => {
            for p in &s.players {
                if p.art.is_none()
                    && let Some(u) = &p.art_url
                {
                    // Bounded: a browser names every video's picture anew.
                    if app.art_failed.len() >= 256 {
                        app.art_failed.clear();
                    }
                    app.art_failed.insert(u.clone());
                }
            }
            handle(app, Message::Media(s))
        }
        Message::MediaFetched(..) => Task::none(),
        Message::MediaReady(seen, s) if seen == app.media_seen => media_state(app, s),
        Message::MediaReady(..) => Task::none(),
        Message::Camera(apps) => {
            app.camera_apps = apps;
            Task::none()
        }
        Message::ScreenShared(apps) => {
            app.screen_apps = apps;
            Task::none()
        }
        Message::Ddc(found) => {
            if !found.is_empty() {
                log::info!(
                    "brightness: DDC/CI on {:?}",
                    found.iter().map(|d| &d.connector).collect::<Vec<_>>()
                );
            }
            let reads = found.iter().map(|d| {
                let bus = d.bus;
                Task::perform(services::ddc::get(bus), move |v| Message::DdcLevel(bus, v))
            });
            let t = Task::batch(reads.collect::<Vec<_>>());
            app.ddc = found;
            t
        }
        Message::DdcLevel(bus, v) => {
            match v {
                Some(v) => {
                    app.ddc_level.insert(bus, v);
                }
                // Stopped answering: dimming takes over.
                None => app.ddc.retain(|d| d.bus != bus),
            }
            Task::none()
        }
        Message::ArtSettled(bus, art) => {
            // Adopted only if the player still points at it (it stayed put).
            if app.pending_art(&bus) == Some(art.clone()) {
                app.settled_art.insert(bus.clone(), art.clone());
                if let Some(p) = app.media.players.iter_mut().find(|p| p.bus == bus) {
                    p.art = art;
                }
            }
            Task::none()
        }
        Message::Tray(s) => {
            app.tray_seen += 1;
            // An item (or icon) the bar has not drawn: its picture prepared off the UI thread
            // first, then the state shown (read from disk while drawing: 20.9 ms at a start,
            // 2026-11-23). A newer state drops this one.
            let new: Vec<_> = s
                .items
                .iter()
                .filter(|i| !app.icons_ready.contains(&tray_key(i)))
                .cloned()
                .collect();
            if new.is_empty() {
                panels::tray::tray_changed(&mut app.panels.tray, &s.items);
                app.tray = s;
                return Task::none();
            }
            app.icons_ready.extend(new.iter().map(tray_key));
            let seen = app.tray_seen;
            Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        for item in &new {
                            crate::modules::tray::warm(item);
                        }
                    })
                    .await;
                    s
                },
                move |s| Message::TrayReady(seen, s),
            )
        }
        Message::TrayReady(seen, s) if seen == app.tray_seen => {
            panels::tray::tray_changed(&mut app.panels.tray, &s.items);
            app.tray = s;
            Task::none()
        }
        Message::TrayReady(..) => Task::none(),
        Message::Notification(e) => app.notification(e),
        Message::NotificationReady(n) => {
            if app.notes_pending.remove(&n.id) {
                app.notify(notifications::Event::Added(n))
            } else {
                Task::none()
            }
        }
        Message::PictureSaved(id, to) => {
            app.picture_saved(id, &to);
            Task::none()
        }
        Message::VolumeStep(lines) => {
            // 5 % a notch (a touchpad's small scrolls add up to one), up to Settings > Sound's
            // maximum like the volume keys, and heard again if muted as they do.
            let n = notches(&mut app.volume_scroll, lines);
            if n != 0 {
                app.step_volume(n as f32 * 5.0);
            }
            Task::none()
        }
        Message::Weather(w) => {
            let changed = app.weather.as_ref() != Some(&w);
            if changed {
                let kept = w.clone();
                crate::disk::write(move || services::web::keep_weather(&kept));
            }
            // Its icons drawn now, off the UI thread: the bar and the panel only look them up.
            let warm = changed.then(|| {
                let w = w.clone();
                Task::future(async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        crate::ui::warm_weather(
                            &w,
                            &[tok::WEATHER_BAR, tok::WEATHER_ICON, tok::WEATHER_HERO],
                        );
                    })
                    .await;
                })
                .discard()
            });
            app.weather = Some(w);
            warm.unwrap_or_else(Task::none)
        }
        // The level stream yields nothing now (its readings are read each frame).
        Message::Level(_) => {
            app.touched = Touched::NONE;
            Task::none()
        }
        Message::Meters(m) => {
            app.meters = m;
            // Read only by the Sound pages (the control centre's and Settings').
            app.touched = Touched::PANELS | Touched::WINDOWS;
            Task::none()
        }
        Message::Copied(c) => {
            app.copied(c);
            // The history recorded the copy before "Copied" arrived: read again in the
            // background, so Super+V opens on a list that is already there, never "Loading…".
            Task::perform(panels::clipboard::clip_list(), |c| {
                Message::Panel(panels::Message::Clipboard(
                    panels::clipboard::Message::Loaded(c),
                ))
            })
        }
        Message::Updates(s) => {
            app.updates = s;
            Task::none()
        }
        Message::System(s) => {
            // Read every 3 s, shown only in the bar (`modules::system`): an unchanged reading
            // touches nothing.
            app.touched = if app.system == s {
                Touched::NONE
            } else {
                Touched::BARS
            };
            app.system = s;
            Task::none()
        }
        Message::Locks(caps, num, is_caps) => {
            let (name, on) = if is_caps {
                ("Caps Lock", caps)
            } else {
                ("Num Lock", num)
            };
            app.show_osd(PopUp::Keyboard, Icon::Keyboard, 0.0);
            if let Some(o) = &mut app.osd {
                o.text = Some(format!("{name} {}", if on { "on" } else { "off" }));
            }
            Task::none()
        }
        Message::Vpn(s) => {
            app.vpn = s;
            Task::none()
        }
        _ => unreachable!("routed here by app::dispatch"),
    }
}

/// A player state, its covers decoded: shown, artwork settling as before.
fn media_state(app: &mut App, s: mpris::State) -> Task<Message> {
    let key = |m: &mpris::State| m.main().map(|p| (p.title.clone(), p.playing));
    if key(&s) != key(&app.media)
        && let Some(p) = s.main()
    {
        use crate::lua::Val;
        crate::lua::event(
            "media",
            vec![
                ("title", Val::Str(p.title.clone())),
                ("artist", Val::Str(p.artist.clone())),
                ("playing", Val::Bool(p.playing)),
            ],
        );
    }
    for p in &s.players {
        if let Some(old) = app.media.players.iter().find(|o| o.bus == p.bus)
            && old.title == p.title
            && p.length > old.length + 1_000_000
            && old.length > 0
        {
            app.length_unreliable.insert(p.bus.clone());
        }
    }
    // A new track starts with a clean slate.
    app.length_unreliable.retain(|b| {
        s.players.iter().any(|p| {
            &p.bus == b
                && app
                    .media
                    .players
                    .iter()
                    .any(|o| &o.bus == b && o.title == p.title)
        })
    });
    // Artwork settles before it is shown: a browser points at a placeholder (its own
    // logo) for a moment while the next video loads, which flashed in the bubble. A
    // player keeps its last settled cover until the new one has stayed for a moment.
    let mut s = s;
    let mut wait = Vec::new();
    for p in &mut s.players {
        let real = p.art.clone();
        app.reported_art.insert(p.bus.clone(), real.clone());
        match app.settled_art.get(&p.bus) {
            // First sight of this player: nothing to protect.
            None => {
                app.settled_art.insert(p.bus.clone(), real);
            }
            Some(shown) if *shown != real => {
                wait.push((p.bus.clone(), real));
                p.art = shown.clone();
            }
            Some(_) => {}
        }
    }
    // Players gone are forgotten in both: a browser's player is named by its process
    // (`…chromium.instance12345`), so each browser started added one for good.
    app.settled_art
        .retain(|b, _| s.players.iter().any(|p| &p.bus == b));
    app.reported_art
        .retain(|b, _| s.players.iter().any(|p| &p.bus == b));
    app.media = s;
    let mut tasks: Vec<Task<Message>> = wait
        .into_iter()
        .map(|(bus, art)| {
            Task::perform(
                async move {
                    tokio::time::sleep(std::time::Duration::from_millis(900)).await;
                    (bus, art)
                },
                |(bus, art)| Message::ArtSettled(bus, art),
            )
        })
        .collect();
    // A pause, a play or a new track while the media panel shows: its position is read
    // again at once (it kept the one read on opening, 0:00 on a video at 1:58).
    if app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Media)
    {
        tasks.push(Task::done(Message::Panel(panels::Message::Media(
            panels::media::Message::Poll,
        ))));
    }
    Task::batch(tasks)
}

/// A Hyprland state, its workspaces' app icons ready: shown.
fn hypr_state(app: &mut App, s: hyprland::State) -> Task<Message> {
    // Choosing a part of the screen: what can be picked follows the screen (a workspace
    // switched under the picker).
    if let Some(p) = app.panels.picker.area_mut() {
        p.follow(&s);
    }
    // A recording starting or ending says so at once in the island (where it is
    // saved, when it ends).
    // Started: the recorder is running and Hyprland says the screen is being captured.
    // Ended: the recorder process is gone (Hyprland's screencast flag flickers during a
    // recording, which announced "saved" again on every flicker), once per file.
    let started = match &s.recording {
        Some(f) if s.screencast && app.started_recording.as_deref() != Some(f.as_str()) => {
            app.started_recording = Some(f.clone());
            true
        }
        _ => false,
    };
    let ended = match (&app.hypr.recording, &s.recording) {
        (Some(f), None) if app.saved_recording.as_deref() != Some(f.as_str()) => Some(f.clone()),
        _ => None,
    };
    if started && app.pop_up_on(PopUp::Recording) {
        app.new_moment();
        app.flash = Some(Flash {
            icon: Icon::ScreenShare,
            title: "Recording".into(),
            detail: String::new(),
            until: Instant::now() + tok::HOLD_FLASH,
            // Its card shows its time and Stop (a click or the pointer grows it).
            action: s.recording_pid.map(|_| Message::ExpandOsd),
            card: s.recording_pid.map(|_| crate::app::FlashCard::Recording),
        });
    } else if let Some(file) = &ended {
        app.saved_recording = Some(file.clone());
        let name = std::path::Path::new(file)
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into_owned());
        let folder = std::path::Path::new(file)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Saved: a card out of the island with what can be done with it (Open, Copy, Show in
        // folder), not the one-line flash.
        let note = app.remember(
            "media-record",
            "Recording saved".into(),
            name,
            None,
            vec![
                (format!("kestrel-open:{file}"), "Open".into()),
                (format!("kestrel-copy:{file}"), "Copy".into()),
                (format!("kestrel-open:{folder}"), "Folder".into()),
            ],
        );
        if app.pop_up_on(PopUp::Recording) {
            let secs = Duration::from_secs(app.config.notifications.banner.clamp(2, 30));
            app.show_banner(note, secs);
        }
    }
    // Scripts hear about a new workspace or a new focused app.
    use crate::lua::{Val, event};
    let ws = |h: &hyprland::State| h.active_on(&h.focused_monitor);
    if ws(&s) != ws(&app.hypr)
        && let Some(id) = ws(&s)
    {
        event("workspace", vec![("id", Val::Num(f64::from(id)))]);
    }
    if s.window_class != app.hypr.window_class || s.window_title != app.hypr.window_title {
        event(
            "window",
            vec![
                ("class", Val::Str(s.window_class.clone())),
                ("title", Val::Str(s.window_title.clone())),
            ],
        );
    }
    // A window opened or closed: take the switcher's pictures now, in the background,
    // so it never opens on icons.
    let changed = {
        let mut a: Vec<&str> = app
            .hypr
            .windows
            .iter()
            .map(|w| w.address.as_str())
            .collect();
        let mut b: Vec<&str> = s.windows.iter().map(|w| w.address.as_str()).collect();
        a.sort_unstable();
        b.sort_unstable();
        a != b
    };
    // The keyboard layout: an update that does not say keeps the one known; a new
    // one (Super+Space) is shown, as macOS and GNOME show the input source.
    let mut s = s;
    if s.layout.is_empty() {
        s.layout.clone_from(&app.hypr.layout);
    } else if !app.hypr.layout.is_empty() && s.layout != app.hypr.layout {
        log::info!("keyboard layout: {} -> {}", app.hypr.layout, s.layout);
        app.show_event(
            PopUp::Keyboard,
            Icon::Keyboard,
            s.layout.clone(),
            "Keyboard layout".into(),
        );
    }
    // The overview is for choosing a window; switching workspace from the keyboard while
    // it is open (Super+5) means you went somewhere else: it closes.
    let moved = app.hypr.active_on(&app.hypr.focused_monitor) != s.active_on(&s.focused_monitor);
    let overview_open = app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Overview);
    // The window just left, kept fresh for the overview (`overview::refresh_left`).
    let left = (s.window_address != app.hypr.window_address && !overview_open)
        .then(|| app.hypr.window_address.clone())
        .filter(|a| !a.is_empty());
    // A recording announced (a flash, a banner) shows whatever else changed.
    app.touched = if started || ended.is_some() {
        Touched::ALL
    } else {
        hypr_touches(&app.hypr, &s)
    };
    app.hypr = s;
    let left = left.map_or_else(Task::none, |a| {
        let act = panels::overview::refresh_left(&mut app.panels.overview, &a);
        panels::action::perform(app, act, |m| Message::Panel(panels::Message::Overview(m)))
    });
    // A window chosen as a panel closed, once Hyprland no longer shows its layer.
    let after =
        if app.after_close.is_some() && !app.hypr.layers.iter().any(|n| n == "kestrel-panel") {
            app.after_close.take().map_or_else(Task::none, Task::done)
        } else {
            Task::none()
        };
    if moved && overview_open {
        let a = panels::overview::refresh_missing(&app.panels.overview, &app.hypr);
        let refresh =
            panels::action::perform(app, a, |m| Message::Panel(panels::Message::Overview(m)));
        return Task::batch([app.close(), refresh, after, left]);
    }
    if changed {
        let a = panels::overview::refresh_missing(&app.panels.overview, &app.hypr);
        let refresh =
            panels::action::perform(app, a, |m| Message::Panel(panels::Message::Overview(m)));
        return Task::batch([refresh, after, left]);
    }
    Task::batch([after, left])
}

/// What a new Hyprland state changes on screen. Hyprland sends a whole state for every event,
/// most often a terminal or a browser retitling a window (`windowtitlev2`), and every one
/// rebuilt every surface. The bar, the banner and the pop-ups never show the windows' list nor
/// the focused title (`modules::*`; the bar shows the focused app by its class): a state that
/// differs only there touches the open panel and Settings, which list windows (the overview,
/// the launcher, the picker, Settings › Windows); one that differs in nothing shown, nothing.
/// Every field is named, so a field added to the state is a compile error here until it is
/// decided which side it is on.
pub(crate) fn hypr_touches(old: &hyprland::State, new: &hyprland::State) -> Touched {
    let hyprland::State {
        workspaces,
        windows,
        active,
        focused_monitor,
        window_title: _,
        window_class,
        window_address,
        fullscreen,
        screencast,
        mirrored,
        recording,
        recording_since,
        recording_pid,
        captured_at: _,
        layout,
        layers,
        origins,
        scales,
        special,
    } = new;
    let rest = *workspaces == old.workspaces
        && *active == old.active
        && *focused_monitor == old.focused_monitor
        && *window_class == old.window_class
        && *window_address == old.window_address
        && *fullscreen == old.fullscreen
        && *screencast == old.screencast
        && *mirrored == old.mirrored
        && *recording == old.recording
        && *recording_since == old.recording_since
        && *recording_pid == old.recording_pid
        && *layout == old.layout
        && *layers == old.layers
        && *origins == old.origins
        && *scales == old.scales
        && *special == old.special;
    if !rest {
        Touched::ALL
    } else if *windows != old.windows {
        Touched::PANELS | Touched::WINDOWS
    } else {
        Touched::NONE
    }
}

/// What a tray item's picture is prepared under (`App::icons_ready`): the item and its icon.
fn tray_key(i: &crate::services::tray::Item) -> String {
    let icon = match &i.icon {
        Some(crate::services::tray::TrayIcon::Name(n)) => n.as_str(),
        Some(crate::services::tray::TrayIcon::Rgba(_)) => "pixels",
        None => "",
    };
    format!("tray:{}:{icon}", i.id)
}
