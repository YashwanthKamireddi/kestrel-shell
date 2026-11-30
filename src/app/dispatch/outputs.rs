//! Outputs, frames, measurements, timers and the wallpaper.

use super::super::*;

#[allow(clippy::too_many_lines)]
pub(crate) fn handle(app: &mut App, msg: Message) -> Task<Message> {
    match msg {
        Message::Output(OutputEvent::Added(info)) => {
            log::info!("output added: {:?} {:?}", info.name, info.logical_size);
            app.add_output(info)
        }
        Message::Output(OutputEvent::Removed(id)) => app.remove_output(id),
        Message::Output(OutputEvent::InfoChanged(info)) => {
            if let Some(o) = app.outputs.iter_mut().find(|o| o.id == info.id)
                && let Some((w, h)) = info.logical_size
            {
                o.info = info.clone();
                let size = Size::new(w as f32, h as f32);
                if o.size != size {
                    o.size = size;
                    // Re-apply the bar's size and input region for the new width.
                    o.plan = None;
                    o.name = info.name;
                    return Task::none();
                }
                o.name = info.name;
            }
            Task::none()
        }
        Message::Second => {
            app.now = chrono::Local::now();
            // Seconds show only in the bar's clock (the calendar and the island show the date;
            // the date and everything else timed by the minute come with `Minute`): Settings
            // open was built again every second.
            app.touched = Touched::BARS;
            Task::none()
        }
        Message::Minute => {
            app.now = chrono::Local::now();
            app.screentime.tick();
            let night = app.night_schedule();
            app.quiet_schedule();
            // Do not disturb for a while: ends by itself at its time.
            if app.dnd
                && let Some(t) = crate::state::get(|s| s.toggles.dnd_until)
                && std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|d| d.as_secs() >= t)
            {
                app.dnd = false;
                crate::state::update(|s| {
                    s.toggles.dnd = false;
                    s.toggles.dnd_until = None;
                });
            }
            // Caffeine for a while: the computer may sleep again at its time.
            if app.caffeine
                && let Some(t) = crate::state::get(|s| s.toggles.caffeine_until)
                && std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|d| d.as_secs() >= t)
            {
                app.caffeine = false;
                crate::state::update(|s| {
                    s.toggles.caffeine = false;
                    s.toggles.caffeine_until = None;
                });
                return Task::batch([
                    night,
                    Task::future(crate::services::toggles::set_caffeine(false)).discard(),
                ]);
            }
            night
        }
        // The same picture read back for a screen that needs drawing: put in, nothing else
        // (no cross-fade, no recolour).
        Message::WallpaperLoaded(Some((_, wall, _))) if app.wallpaper_restoring => {
            app.wallpaper_restoring = false;
            app.wallpaper = Some(wall);
            Task::none()
        }
        Message::WallpaperLoaded(Some((seed, wall, (used, scheme)))) => {
            // A picture: no live wallpaper any more.
            app.live_stop();
            app.wallpaper_pending = false;
            app.wallpaper_released = false;
            log::info!(
                "wallpaper seed: hue {:.0} chroma {:.3} coverage {:.4}",
                seed.hue,
                seed.chroma,
                seed.coverage
            );
            app.seed = seed;
            let fade = app.fade_wallpaper();
            app.wallpaper = Some(wall);
            app.wallpaper_id += 1;
            Task::batch([fade, app.apply_colours(used, scheme)])
        }
        Message::Recoloured(Some((used, scheme))) => app.apply_colours(used, scheme),
        Message::Recoloured(None) => Task::none(),
        Message::Configured => Task::none(),
        // The click catcher (an overlay): a press outside the open panel closes it (not a
        // modal one: `PanelKind::modal`).
        Message::CoreInput(id, event, _) if app.stills.has(id) => {
            let press = matches!(
                event,
                kestrel_runtime::Event::Mouse(kestrel_runtime::mouse::Event::ButtonPressed(_))
            );
            if press
                && app
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && !p.kind.modal())
            {
                app.close()
            } else {
                // The pointer crossing the click catcher changes nothing shown.
                app.touched = Touched::NONE;
                Task::none()
            }
        }
        Message::CoreInput(id, event, at) if app.windows.has(id) => {
            use crate::panels::settings;
            // Settings' own keys, before its view: a shortcut being recorded takes the keys
            // pressed; Esc ends a card's drag in the bar editor.
            if let kestrel_runtime::Event::Keyboard(
                kestrel_runtime::keyboard::Event::KeyPressed { key, modifiers, .. },
            ) = &event
            {
                let st = &app.panels.settings;
                if settings::recording(st) {
                    return settings::combo(key, *modifiers).map_or_else(Task::none, |k| {
                        Task::done(Message::Panel(crate::panels::Message::Combo(id, k)))
                    });
                }
                if settings::dragging(st)
                    && *key
                        == kestrel_runtime::keyboard::Key::Named(
                            kestrel_runtime::keyboard::key::Named::Escape,
                        )
                {
                    return Task::done(Message::Panel(crate::panels::Message::Settings(
                        settings::Message::BarCancel,
                    )));
                }
            }
            // Input on a surface's own view changes only that view's state (hover, press,
            // focus, scroll): the surface marks itself for the sync (`render::Windows`). What
            // its handlers ask for are messages of their own, touching what they change.
            app.touched = Touched::NONE;
            Task::batch(
                app.windows
                    .input(id, &event, at)
                    .into_iter()
                    .map(Task::done),
            )
        }
        Message::CoreInput(id, event, at) if app.bar_host.has(id) => {
            app.touched = Touched::NONE;
            Task::batch(
                app.bar_host
                    .input(id, &event, at)
                    .into_iter()
                    .map(Task::done),
            )
        }
        // The screen picker's pointer and keys are the app's (`App::picker_input`).
        Message::CoreInput(id, event, at)
            if app
                .panel_surface
                .is_some_and(|(s, k, _)| s == id && k == crate::panels::PanelKind::Picker) =>
        {
            let task = app.picker_input(&event, at);
            // Still choosing on the same surface: only the picker shows what changed (its
            // reticle, the part being drawn), 125 times a second under a moving mouse.
            if app
                .panel_surface
                .is_some_and(|(s, k, _)| s == id && k == crate::panels::PanelKind::Picker)
                && app
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == crate::panels::PanelKind::Picker)
            {
                app.touched = Touched::PANELS;
            }
            task
        }
        Message::CoreInput(id, event, at) => {
            // As on a window (above): the card marks itself.
            app.touched = Touched::NONE;
            let mut out = app.panel_host.input(id, &event, at);
            // The file picker: Ctrl and Shift change what a click picks.
            if let kestrel_runtime::Event::Keyboard(
                kestrel_runtime::keyboard::Event::ModifiersChanged(m),
            ) = event
                && app
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && p.kind == crate::panels::PanelKind::Files)
            {
                out.push(Message::Panel(crate::panels::Message::Files(
                    crate::panels::files::Message::Mods(m),
                )));
            }
            Task::batch(out.into_iter().map(Task::done))
        }
        Message::PanelGone(id) => {
            // Already gone with the handover (`App::handing`), or not yet: once only.
            if !app.closing_panels.iter().any(|(s, _)| *s == id) {
                return Task::none();
            }
            app.handing.retain(|s| *s != id);
            app.closing_panels.retain(|(s, _)| *s != id);
            app.roles.remove(&id);
            destroy_layer_surface(id)
        }
        Message::WallpaperLoaded(None) => {
            // Unreadable: the plain background shows instead of nothing.
            app.wallpaper_pending = false;
            app.wallpaper_restoring = false;
            Task::none()
        }
        Message::Key(k) => {
            app.keys_shown = Some((k, std::time::Instant::now()));
            app.touched = Touched::PANELS;
            Task::none()
        }
        Message::KeysTick => {
            if app
                .keys_shown
                .as_ref()
                .is_some_and(|(_, at)| at.elapsed() >= crate::shell::keys::HOLD)
            {
                app.keys_shown = None;
                app.touched = Touched::PANELS;
            } else {
                app.touched = Touched::NONE;
            }
            Task::none()
        }
        Message::WifiLight => {
            // Done once every bar has had its step (and one more to rest on).
            let total = 5.0 * crate::motion::secs(crate::theme::tok::WIFI_STEP);
            if app
                .wifi_lit
                .is_none_or(|t| t.elapsed().as_secs_f32() > total)
            {
                app.wifi_lit = None;
            }
            app.touched = Touched::BARS;
            Task::none()
        }
        Message::WallpaperFade => {
            let task = app.wallpaper_fade_frame();
            // A frame of the fade shows nothing new to a view; its end lets the old surfaces
            // go and the picture in memory with them (the still surfaces' part of the sync).
            app.touched = if app.wallpaper_fade.is_none() {
                Touched::SURFACES
            } else {
                Touched::NONE
            };
            task
        }
        Message::Live(m) => app.live_message(m),
        Message::ReloadWallpaper => load_wallpaper(&app.config),
        Message::Breathe => {
            // The recording's, a timer's or the stopwatch's time shows in the bar and in its
            // card: nothing in Settings changes, and it was built again every second.
            app.touched = Touched::BARS | Touched::PANELS;
            Task::none()
        }
        Message::FontsReady => {
            // Laid out again by this update (every surface: `Touched::ALL`), drawn again here.
            app.bar_host.redraw_all();
            app.panel_host.redraw_all();
            app.windows.redraw_all();
            Task::none()
        }
        Message::Expire(now) => {
            app.expire(now);
            Task::none()
        }
        // As systemd's own daemons answer it (`sd_event_trim_memory`): caches, then the
        // allocator's free memory back to the system. What is on screen stays.
        Message::Pressure => {
            crate::ui::shrink_caches();
            crate::panels::media::shrink_caches();
            crate::services::lyrics::forget();
            kestrel_scene::text::forget_sizes();
            crate::render::trim();
            Task::none()
        }
        Message::Away(away) => {
            app.screentime.away(away);
            app.touched = Touched::NONE;
            Task::none()
        }
        // kestrel idle holds Caffeine (it outlives the shell): what it says is shown, also a
        // change made elsewhere (`kestrel idle inhibit`). A time it was set for stays only
        // while it is on.
        Message::CaffeineHeld(Some(on)) => {
            if on != app.caffeine {
                app.caffeine = on;
                crate::state::update(|s| {
                    s.toggles.caffeine = on;
                    if !on {
                        s.toggles.caffeine_until = None;
                    }
                });
            }
            Task::none()
        }
        Message::CaffeineHeld(None) => Task::none(),
        Message::NetRate(r) => {
            // Shown only on the bar: once a second, nothing else is laid out again (and an
            // unchanged reading touches nothing).
            app.touched = if app.net_rate == r {
                Touched::NONE
            } else {
                Touched::BARS
            };
            app.net_rate = r;
            Task::none()
        }
        Message::Containers(n) => {
            let changed = app.containers_running != n;
            app.containers_running = n;
            // A container started or stopped, or no list read yet: read it again now, so the
            // panel opens with it whole (`panels::containers::refresh`).
            if changed || !crate::panels::containers::read(&app.panels.containers) {
                let a = crate::panels::containers::refresh();
                return crate::panels::action::perform(app, a, |m| {
                    Message::Panel(crate::panels::Message::Containers(m))
                });
            }
            Task::none()
        }
        Message::Ports(p) => {
            app.ports = p;
            Task::none()
        }
        Message::Plugged(v) => {
            app.drive_plugged(v);
            Task::none()
        }
        Message::OpenDrive(path, mount) => app.open_drive(path, mount),
        Message::IslandHover(on) => {
            app.hold_island(on);
            Task::none()
        }
        Message::CardHover(on) => {
            app.hold_card(on);
            Task::none()
        }
        Message::Clock(ask) => {
            app.clock(&ask);
            Task::none()
        }
        Message::ClockCard(w) => {
            app.clock_card_open(w);
            Task::none()
        }
        Message::ClocksDue => {
            app.clocks_due();
            Task::none()
        }
        Message::ExpandOsd => {
            app.osd_expanded = !app.osd_expanded && app.expandable();
            app.expand_grace = None;
            Task::none()
        }
        _ => unreachable!("routed here by app::dispatch"),
    }
}
