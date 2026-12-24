//! Readings from system services (sound, network, Bluetooth, power, media, Hyprland…).

use super::super::*;

#[allow(clippy::too_many_lines)]
pub(crate) fn handle(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::HyprRead(s) => {
            let s = s.with_events_of(&app.hypr);
            handle(app, Message::Hypr(s))
        }
        Message::Hypr(s) => hypr_state(app, s),
        Message::Entries => {
            // An app's icon may now be another file: the ones the bar and the sound lists show
            // prepared again off the UI thread (as when they first came), then drawn.
            let sounds: Vec<_> = app
                .audio
                .apps
                .iter()
                .chain(&app.audio.recorders)
                .cloned()
                .collect();
            let tray = app.tray.items.clone();
            // The launcher's apps and programs, as the watching thread has them now.
            let launcher =
                panels::command::reload().map(|m| Message::Panel(panels::Message::Command(m)));
            let icons = Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        for a in &sounds {
                            if let Some(p) = a.icon_path() {
                                crate::ui::warm_picture(
                                    &p,
                                    crate::panels::settings::AUDIO_APP_ICON,
                                );
                                crate::ui::warm_picture(&p, crate::panels::desk::AUDIO_APP_ICON);
                            }
                        }
                        for item in &tray {
                            crate::ui::core::warm_tray_icon(item);
                        }
                    })
                    .await;
                },
                |()| Message::EntriesReady,
            );
            Task::batch([launcher, icons])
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
            // Known ready only once warmed (`AudioReady`), as the workspaces' icons: marked
            // here, a second state arriving meanwhile was shown at once and the Sound list
            // decoded the icon while drawing (QA 2026-12-05).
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
                                crate::ui::warm_picture(&p, crate::panels::desk::AUDIO_APP_ICON);
                            }
                        }
                    })
                    .await;
                    s
                },
                move |s| Message::AudioReady(seen, s),
            )
        }
        Message::AudioReady(seen, s) => {
            // Its apps' icons are warm now, whether or not a newer state came meanwhile.
            app.icons_ready.extend(
                s.apps
                    .iter()
                    .chain(&s.recorders)
                    .map(|a| format!("audio:{}", a.icon)),
            );
            if seen == app.audio_seen {
                app.audio_changed(s);
            }
            Task::none()
        }
        Message::Net(mut s) => {
            crate::app::change::hold(&mut app.asked.wifi, &mut s.wifi_enabled);
            let before = std::mem::replace(&mut app.net, *s);
            app.panels.lists_changed(&app.net, &app.bt);
            app.captive_portal();
            // Settings' Network page reads its connection again when it moved (only while
            // its window is open).
            if app.settings_window.is_none() {
                return Task::none();
            }
            let a = panels::settings::network_changed(&app.panels.settings, &app.net, &before);
            crate::app::route::perform(app, a, |m| Message::Panel(panels::Message::Settings(m)))
        }
        Message::Bt(mut s) => {
            crate::app::change::hold(&mut app.asked.bt, &mut s.powered);
            // A device connecting or leaving is told to scripts (not on the first snapshot, nor
            // when the adapter itself goes off and takes every device with it). No pop-up: it
            // shows where it lives, the bar's Bluetooth and its Desk page (DESIGN-v2 §12 rule 3).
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
                        crate::api::emit(crate::api::Kind::Device, || crate::api::Event::Device {
                            name: d.name.clone(),
                            connected: d.connected,
                        });
                    }
                }
            }
            app.bt = s;
            app.panels.lists_changed(&app.net, &app.bt);
            app.devices_battery();
            if crate::panels::desk::column::pods::device(&app.bt).is_none() {
                app.pods = None;
                // Their page says they are gone (`desk::pods`).
            }
            Task::none()
        }
        Message::Pods(p) => {
            // Their lowest bud warned about when low (`device_battery`).
            if let Some(p) = &p {
                let name = crate::panels::desk::column::pods::device(&app.bt)
                    .map_or_else(|| "AirPods".to_string(), |d| d.name.clone());
                app.device_battery(&name, p.level(), p.charging());
            }
            app.pods = p;
            Task::none()
        }
        // The backlight read back after any change. Its pop-up shows for a change the user's key or
        // the bar's wheel asked for (DESIGN-v2 §12 rule 3), at the level the screen has, never
        // the one asked for; another change (the idle dim before the lock and back, the
        // charger's level, Settings' slider) shows where it was made, or nowhere.
        Message::Backlight(v) => {
            // While the keys step, the level stays the one last asked for (each step from it,
            // so held keys never lose one); otherwise it is the screen's.
            if app.brightness_by_key() {
                app.say(Said::Brightness(v));
            } else {
                app.brightness = Some(v);
            }
            Task::none()
        }
        Message::KeyboardLight(level, top) => {
            app.say(Said::KeyboardLight(level as f32 / top.max(1) as f32));
            Task::none()
        }
        Message::Power(s) => {
            // Only between two readings of the battery: one without it (UPower restarting, or
            // not answered yet) says nothing about the charger, and taken as "plugged in" it
            // showed "Charging" and switched the power mode with the charger out.
            let battery = app.power.has_battery && s.has_battery;
            let plugged_changed = battery && app.power.on_battery != s.on_battery;
            if s.has_battery && app.power.percent.round() != s.percent.round() {
                crate::api::emit(crate::api::Kind::Battery, || crate::api::Event::Battery {
                    percent: s.percent.round() as i64,
                });
            }
            if plugged_changed {
                crate::api::emit(crate::api::Kind::Power, || crate::api::Event::Power {
                    charging: !s.on_battery,
                    percent: s.percent.round() as i64,
                });
            }
            app.battery_warning(&s);
            let before = std::mem::replace(&mut app.power, s);
            // Each source's power mode and brightness, and power saver at its charge
            // (`app::power_source`).
            app.power_by_source(&before)
        }
        Message::LowSpace(low) => app.low_space(&low),
        Message::FailedUnits(f) => app.failed_units(f),
        Message::RestartNeeded(k) => app.restart_needed(k.as_ref()),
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
            app.privacy.camera = apps;
            Task::none()
        }
        Message::Dictation(e) => {
            let level = matches!(e, services::dictation::Event::Level(_));
            app.dictation(e);
            // A level, 25 a second while it listens, touches only where its pop-up is drawn:
            // the island in the bars, and its copy over a fullscreen window (a card).
            if level {
                app.touched = if !app.dictation_shown() {
                    Touched::NONE
                } else if app.pop_up_over_fullscreen().is_some() {
                    Touched::BARS | Touched::PANELS
                } else {
                    Touched::BARS
                };
            }
            Task::none()
        }
        Message::ScreenShared(apps) => {
            app.privacy.screen = apps;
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
                // Stopped answering: said, and its level forgotten, so the keys say they
                // can't change it (it was dropped and the picture dimmed instead).
                None => {
                    log::error!("ddc: monitor on bus {bus} stopped answering its brightness");
                    app.ddc_level.remove(&bus);
                }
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
            // Known ready only once warmed (`TrayReady`), as the audio and workspace icons.
            let seen = app.tray_seen;
            Task::perform(
                async move {
                    let _ = tokio::task::spawn_blocking(move || {
                        for item in &new {
                            crate::ui::core::warm_tray_icon(item);
                        }
                    })
                    .await;
                    s
                },
                move |s| Message::TrayReady(seen, s),
            )
        }
        Message::TrayReady(seen, s) => {
            app.icons_ready.extend(s.items.iter().map(tray_key));
            if seen == app.tray_seen {
                panels::tray::tray_changed(&mut app.panels.tray, &s.items);
                app.tray = s;
            }
            Task::none()
        }
        Message::Notification(e) => app.notification(e),
        Message::NotificationReady(seq, n) => {
            // Only the newest update to it: an older one done first waits for it.
            if app.notes.pending.get(&n.id) == Some(&seq) {
                app.notes.pending.remove(&n.id);
                app.notify(notifications::Event::Added(n));
            }
            Task::none()
        }
        Message::PictureSaved(id, to) => {
            app.picture_saved(id, &to);
            Task::none()
        }
        Message::VolumeStep(lines) => {
            // 5 % a notch (a touchpad's small scrolls add up to one), up to Settings > Sound's
            // maximum like the volume keys, and heard again if muted as they do; its level in
            // the island (the bar's glyph does not say it).
            let n = notches(&mut app.volume_scroll, lines);
            if n == 0 {
                return Task::none();
            }
            let r = app.step_volume(n as f32 * 5.0);
            if r.is_ok() {
                app.say(Said::Volume);
            }
            super::super::change::sound(r)
        }
        Message::Weather(w) => {
            let changed = app.weather.as_ref() != Some(&w);
            if changed {
                let kept = w.clone();
                crate::disk::write(move || services::web::keep_weather(&kept));
            }
            app.weather = Some(w);
            Task::none()
        }
        // The level stream yields nothing now (its readings are read each frame).
        Message::Level => {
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
                Message::Panel(panels::Message::Command(panels::command::Message::Clips(c)))
            })
        }
        // Read and written once only: a second key would read the history in again.
        Message::HistoryKey(Ok(_)) if services::vault::key().is_some() => Task::none(),
        Message::HistoryKey(Ok(key)) => {
            services::vault::set(key);
            Task::perform(
                async {
                    tokio::task::spawn_blocking(|| {
                        services::clips::unlocked();
                        crate::history::read_saved()
                    })
                    .await
                    .unwrap_or_else(|e| Err(format!("its reader failed: {e}")))
                },
                Message::HistoryRead,
            )
        }
        Message::HistoryKey(Err(why)) => {
            log::error!(
                "history key: {why}; the clipboard and notification histories are kept in \
                 memory only, nothing is written until the keyring gives it"
            );
            Task::none()
        }
        Message::HistoryRead(read) => {
            let readable = read.is_ok();
            crate::history::unlocked(&mut app.notes.list, read);
            app.notes_changed();
            // Written sealed at once: what came in meanwhile, and a file from before sealing
            // replaced by its sealed copy.
            if readable {
                crate::history::save(&app.notes.list);
            }
            app.notes.saved = crate::history::fingerprint(&app.notes.list);
            // The history's icons and pictures prepared off the UI thread, so the list's first
            // open finds them (it read them from disk while drawing).
            let history = app.notes.list.clone();
            let warm = Task::future(async move {
                let _ = tokio::task::spawn_blocking(move || {
                    for n in &history {
                        crate::panels::notifications::warm(n);
                    }
                })
                .await;
            })
            .discard();
            // The clipboard history was read in with the key too.
            let clips = Task::perform(panels::clipboard::clip_list(), |c| {
                Message::Panel(panels::Message::Command(panels::command::Message::Clips(c)))
            });
            Task::batch([warm, clips])
        }
        Message::Updates(s) => {
            app.updates = s;
            Task::none()
        }
        Message::System(s) => {
            // Read every 3 s; the bar shows only what stalls (`modules::system`): a reading
            // that changes nothing there touches nothing.
            app.touched = if app.system.stall == s.stall {
                Touched::NONE
            } else {
                Touched::BARS
            };
            app.system = s;
            app.system_alert();
            Task::none()
        }
        Message::Locks(caps, num, is_caps) => {
            let (name, on) = if is_caps {
                ("Caps Lock", caps)
            } else {
                ("Num Lock", num)
            };
            app.say(Said::Lock { name, on });
            Task::none()
        }
        Message::Vpn(s) => {
            app.vpn = s;
            Task::none()
        }
        Message::Effects(s) => {
            app.effects = s;
            app.effects_seen = true;
            Task::none()
        }
        _ => unreachable!("routed here by app::dispatch"),
    }
}

/// A player state, its covers decoded: shown, artwork settling as before.
fn media_state(app: &mut App, s: mpris::State) -> Task<Message> {
    // The main player paused: when, and a wake once the island lets it go.
    let paused = s.main().is_some_and(|p| !p.playing);
    let wake = match (paused, app.paused_since) {
        (false, _) => {
            app.paused_since = None;
            Task::none()
        }
        (true, Some(_)) => Task::none(),
        (true, None) => {
            app.paused_since = Some(std::time::Instant::now());
            Task::perform(
                async { tokio::time::sleep(crate::theme::tok::HOLD_PAUSED).await },
                |()| Message::Batch(Vec::new()),
            )
        }
    };
    Task::batch([wake, media_state_now(app, s)])
}

fn media_state_now(app: &mut App, s: mpris::State) -> Task<Message> {
    let key = |m: &mpris::State| m.main().map(|p| (p.title.clone(), p.playing));
    if key(&s) != key(&app.media)
        && let Some(p) = s.main()
    {
        crate::api::emit(crate::api::Kind::Media, || crate::api::Event::Media {
            title: p.title.clone(),
            artist: p.artist.clone(),
            playing: p.playing,
        });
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
    // A pause, a play or a new track: where the song is is read again at once, whatever
    // shows (`media::Message::Locate`), so the Desk opens on the song's real place; while the
    // Desk shows it, with its lyrics too (`Poll`).
    let shown =
        app.desk_on(panels::desk::DeskPage::Now) || app.desk_on(panels::desk::DeskPage::Main);
    tasks.push(Task::done(Message::Panel(panels::Message::Media(
        if shown {
            panels::media::Message::Poll
        } else {
            panels::media::Message::Locate
        },
    ))));
    Task::batch(tasks)
}

/// A Hyprland state, its workspaces' app icons ready: shown.
fn hypr_state(app: &mut App, s: hyprland::State) -> Task<Message> {
    // A screen turned off has nothing to light: readiness waits for the others only.
    if app.first_light.is_some() && s.screens_off != app.hypr.screens_off {
        app.hypr.screens_off.clone_from(&s.screens_off);
        app.first_light_check();
    }
    // Choosing a part of the screen: what can be picked follows the screen (a workspace
    // switched under the picker).
    if let Some(p) = app.panels.picker.area_mut() {
        p.follow(&s);
    }
    // A recording ending says where it is saved, in a banner (its notification). Started, it
    // shows where it lives (the privacy item's stop mark, or the island's): no pop-up
    // (DESIGN-v2 §12 rule 3).
    // Ended: the recorder process is gone (Hyprland's screencast flag flickers during a
    // recording, which announced "saved" again on every flicker), once per file.
    let ended = match (&app.hypr.recording, &s.recording) {
        (Some(f), None) if app.saved_recording.as_deref() != Some(f.as_str()) => Some(f.clone()),
        _ => None,
    };
    if let Some(file) = &ended {
        // The source made for its sound, if it had one (`Sound::Both`), goes with it.
        // Not taken only while PipeWire is gone, and the source went with it (logged by
        // `command`): nothing is left to end.
        let _ = crate::services::audio::command(crate::services::audio::Command::EndMix);
        app.saved_recording = Some(file.clone());
        app.say(Said::Recording(file.clone()));
    }
    // Scripts hear about a new workspace or a new focused app.
    use crate::api::{Event, Kind, emit};
    let ws = |h: &hyprland::State| h.active_on(&h.focused_monitor);
    if ws(&s) != ws(&app.hypr)
        && let Some(id) = ws(&s)
    {
        emit(Kind::Workspace, || Event::Workspace { id });
    }
    if s.window_class != app.hypr.window_class || s.window_title != app.hypr.window_title {
        emit(Kind::Window, || Event::Window {
            class: s.window_class.clone(),
            title: s.window_title.clone(),
        });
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
        app.say(Said::Layout(s.layout.clone()));
    }
    // The overview is for choosing a window; switching workspace from the keyboard while
    // it is open (Super+5) means you went somewhere else: it closes.
    let moved = app.hypr.active_on(&app.hypr.focused_monitor) != s.active_on(&s.focused_monitor);
    let overview_open = app
        .panel
        .as_ref()
        .is_some_and(|p| p.open && p.kind == PanelKind::Overview);
    // The window just left, kept fresh for the switcher (`overview::refresh_left`).
    let left = (s.window_address != app.hypr.window_address && !overview_open)
        .then(|| app.hypr.window_address.clone())
        .filter(|a| !a.is_empty());
    // A recording announced (its banner) shows whatever else changed.
    app.touched = if ended.is_some() {
        Touched::ALL
    } else {
        hypr_touches(&app.hypr, &s)
    };
    // Present ends with its copy, however that ended (Present off, the copy ended in Settings,
    // the projector unplugged): Do not disturb and night light as they were before it.
    // The first state after the shell started: Present remembered but nothing copied (it
    // ended while the shell was not running) is over, its layout put back too.
    let presented = if app.hypr.mirrored && !s.mirrored {
        app.present_over(false)
    } else if app.hypr.connected == 0
        && s.connected > 0
        && !s.mirrored
        && crate::state::get(|st| st.toggles.present.is_some())
    {
        app.present_over(true)
    } else {
        Task::none()
    };
    app.hypr = s;
    app.landed();
    let left = left.map_or_else(Task::none, |a| {
        let act = panels::overview::refresh_left(&mut app.panels.overview, &a);
        crate::app::route::perform(app, act, |m| Message::Panel(panels::Message::Overview(m)))
    });
    // A window chosen as a panel closed, once Hyprland no longer shows its layer and no
    // layer of kestrel's has the keyboard: Hyprland refuses a window's focus while a layer
    // holds it. A panel hung on the bar's own surface (the full style) leaves no panel layer
    // to wait for: the bar keeps the keyboard until Hyprland has taken it back, and the focus
    // sent at once was refused (Alt+Tab, Enter or a click in the overview on a window of the
    // workspace you are on did nothing, rig 2026-12-24). The keyboard's leave reads Hyprland
    // again (`outputs::handle`), so this runs once it has gone.
    let panel_shown = app.hypr.layers.iter().any(|n| {
        n == crate::app::surfaces::PANEL_NAMESPACE || n == crate::services::hyprland::PRIVATE_LAYER
    });
    let after =
        if app.after_close.is_some() && !panel_shown && !kestrel_runtime::layer_holds_keyboard() {
            app.after_close.take().map_or_else(Task::none, Task::done)
        } else {
            Task::none()
        };
    let after = Task::batch([after, presented]);
    if moved && overview_open {
        let a = panels::overview::refresh_missing(&app.panels.overview, &app.hypr);
        let refresh =
            crate::app::route::perform(app, a, |m| Message::Panel(panels::Message::Overview(m)));
        return Task::batch([app.close(), refresh, after, left]);
    }
    if changed {
        panels::overview::windows_changed(&mut app.panels.overview, &app.hypr);
        let a = panels::overview::refresh_missing(&app.panels.overview, &app.hypr);
        let refresh =
            crate::app::route::perform(app, a, |m| Message::Panel(panels::Message::Overview(m)));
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
        recent: _,
        fullscreen,
        screencast,
        mirrored,
        connected,
        recording,
        recording_since,
        recording_pid,
        captured_at: _,
        layout,
        layers,
        origins,
        scales,
        special,
        urgent,
        // Shown nowhere: only whether the shell is ready waits on it (`first_light_check`).
        screens_off: _,
        submap,
        submap_exit,
        config_errors,
    } = new;
    // A switch of workspace or of the focused window changes only what the bars and an open
    // panel show: they are all that is synced for it (every surface was, twice per switch:
    // a held workspace key stuttered, audit 2026-12-03).
    // A window asking for attention marks its workspace in the bar (`urgent_on`: by the
    // windows' workspaces too, so a marked window moving moves its mark).
    let shown_only = *active != old.active
        || *window_class != old.window_class
        || *window_address != old.window_address
        || *urgent != old.urgent
        // The key-binding mode in force, said in the island (`modules::island`).
        || *submap != old.submap
        || *submap_exit != old.submap_exit
        // What Hyprland's configuration has wrong: the island's attention slot.
        || *config_errors != old.config_errors
        || (!urgent.is_empty() && *windows != old.windows)
        // A window put away in the scratchpad, or the last one taken out: its slot in the bar.
        || scratch(windows) != scratch(&old.windows);
    let rest = *workspaces == old.workspaces
        && *focused_monitor == old.focused_monitor
        && *fullscreen == old.fullscreen
        && *screencast == old.screencast
        && *mirrored == old.mirrored
        && *connected == old.connected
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
    } else if shown_only {
        Touched::BARS | Touched::PANELS | Touched::WINDOWS
    } else if *windows != old.windows {
        Touched::PANELS | Touched::WINDOWS
    } else {
        Touched::NONE
    }
}

/// Whether windows are put away in a special workspace (the scratchpad).
fn scratch(windows: &[crate::services::hyprland::Window]) -> bool {
    windows.iter().any(|w| !w.special.is_empty())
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
