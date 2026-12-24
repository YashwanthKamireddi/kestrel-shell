//! Outputs, frames, measurements, timers and the wallpaper.

use super::super::*;
use crate::panels::PanelSpec;

pub(crate) fn handle(app: &mut App, msg: Message) -> Task<Message> {
    // A layer of kestrel's let go of the keyboard while something waits for that (a window to
    // focus once a panel is gone, `after_close`): Hyprland is read again, and the read goes on
    // with it (`hypr_state`). The event is handled as ever too.
    if app.after_close.is_some()
        && matches!(
            msg,
            Message::CoreInput(
                _,
                kestrel_runtime::Event::Keyboard(kestrel_runtime::keyboard::Event::Left),
                _
            )
        )
    {
        let read = Task::perform(crate::services::hyprland::snapshot(), |s| match s {
            Some(s) => Message::HyprRead(s),
            None => Message::Batch(Vec::new()),
        });
        return Task::batch([read, route(app, msg)]);
    }
    route(app, msg)
}

#[allow(clippy::too_many_lines)]
fn route(app: &mut App, msg: Message) -> Task<Message> {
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
            app.break_check();
            let night = Task::batch([app.night_schedule(), app.turn_wallpaper()]);
            app.quiet_schedule();
            app.lapse_mutes();
            // Do not disturb for a while: ends by itself at its time.
            if app.switches.dnd
                && let Some(t) = crate::state::get(|s| s.toggles.dnd_until)
                && std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|d| d.as_secs() >= t)
            {
                app.switches.dnd = false;
                crate::state::update(|s| {
                    s.toggles.dnd = false;
                    s.toggles.dnd_until = None;
                });
            }
            // Caffeine for a while: the computer may sleep again at its time.
            if app.switches.caffeine
                && let Some(t) = crate::state::get(|s| s.toggles.caffeine_until)
                && std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .is_ok_and(|d| d.as_secs() >= t)
            {
                app.switches.caffeine = false;
                crate::state::update(|s| {
                    s.toggles.caffeine = false;
                    s.toggles.caffeine_until = None;
                });
                return Task::batch([night, crate::app::change::send_caffeine(false, true)]);
            }
            night
        }
        // The same picture read back for a screen that needs drawing: put in, nothing else
        // (no recolour).
        Message::WallpaperLoaded(Ok((_, wall, _))) if app.wall.restoring => {
            app.wall.restoring = false;
            app.wall.picture = Some(wall);
            Task::none()
        }
        Message::WallpaperLoaded(Ok((seed, wall, (used, scheme)))) => {
            // A picture: no live wallpaper any more.
            app.live_stop();
            app.wall.pending = false;
            app.wall.released = false;
            log::info!(
                "wallpaper seed: hue {:.0} chroma {:.3} coverage {:.4}",
                seed.hue,
                seed.chroma,
                seed.coverage
            );
            app.seed = seed;
            app.backdrop = wall.backdrop;
            app.wall.picture = Some(wall);
            app.wall.id += 1;
            app.apply_colours(used, scheme)
        }
        Message::Recoloured(Some((used, scheme))) => app.apply_colours(used, scheme),
        Message::Recoloured(None) => Task::none(),
        Message::Configured => Task::none(),
        // The click catcher (an overlay): a press outside the open panel closes it (not a
        // modal one: `registry::Spec::modal`).
        Message::CoreInput(id, event, _) if app.stills.has(id) => {
            let press = matches!(
                event,
                kestrel_runtime::Event::Mouse(kestrel_runtime::mouse::Event::ButtonPressed(_))
            );
            if press
                && app
                    .panel
                    .as_ref()
                    .is_some_and(|p| p.open && !p.kind.spec().modal)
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
            // pressed.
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
        // A pin is moved, sized and closed by the app (`App::floating_input`).
        Message::CoreInput(id, event, at) if app.floats_on(id) => {
            app.floating_input(id, &event, at)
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
        // The screenshot editor draws with the pointer itself (`App::markup_input`).
        Message::CoreInput(id, event, at)
            if app
                .panel_surface
                .is_some_and(|(s, k, _)| s == id && k == crate::panels::PanelKind::Markup) =>
        {
            app.markup_input(id, &event, at)
        }
        Message::CoreInput(id, event, at) => {
            // As on a window (above): the card marks itself.
            app.touched = Touched::NONE;
            let out = app.panel_host.input(id, &event, at);
            Task::batch(out.into_iter().map(Task::done))
        }
        Message::PanelGone(id) => {
            // Already gone with the handover (`App::handing`), or not yet: once only.
            if !app.closing_panels.iter().any(|(s, _)| *s == id) {
                return Task::none();
            }
            // A handover that ran its longest (the new panel never showed): the surface is
            // kept for the next panel. Only its own timer's: a kept surface handed over again
            // since has a later one.
            if let Some(&(_, since)) = app.handing.iter().find(|(s, _)| *s == id) {
                if since.elapsed() < tok::PANEL_HANDOVER {
                    return Task::none();
                }
                return app.handed_over(id);
            }
            app.closing_panels.retain(|(s, _)| *s != id);
            app.roles.remove(&id);
            destroy_layer_surface(id)
        }
        Message::PanelReady(id) => {
            // The kept surface's new place, size, input and keyboard went to the compositor
            // after the turn that gave it the panel: the panel shows on it in this sync.
            if app.panel_waiting.is_some_and(|(s, _)| s == id) {
                app.panel_waiting = None;
                app.touched = Touched::SURFACES | Touched::PANELS;
            } else {
                app.touched = Touched::NONE;
            }
            Task::none()
        }
        Message::WallpaperLoaded(Err(why)) => {
            // Nothing to show: the wallpaper stays as it was, and a picture that would not
            // read says why (it did nothing, without a word: QA 2026-12-05).
            app.wall.pending = false;
            app.wall.restoring = false;
            match why {
                Some(why) => Task::done(Message::Failed("Wallpaper not set".into(), why)),
                None => Task::none(),
            }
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
        Message::Live(m) => app.live_message(m),
        Message::ReloadWallpaper => {
            // Any wallpaper set: the next turn counted from now.
            app.wall.next = None;
            load_wallpaper(&app.config)
        }
        Message::NextWallpaper(p) => {
            let s = p.to_string_lossy().into_owned();
            let keep = s.clone();
            crate::disk::write(move || crate::config::set_wallpaper(&keep));
            app.config.wallpaper = Some(s);
            app.wall.next = None;
            load_wallpaper(&app.config)
        }
        Message::Tick => {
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
        // allocator's free memory back to the system (the trim on a thread of its own). What
        // is on screen stays.
        Message::Pressure => {
            crate::ui::shrink_caches();
            crate::panels::media::shrink_caches();
            crate::services::lyrics::forget();
            kestrel_scene::text::forget_sizes();
            kestrel_scene::forget_kept_thread();
            crate::render::trim_off_thread();
            // The kept panel surfaces go: their buffers and render threads.
            app.unpark(|_| true)
        }
        Message::Away(away) => {
            let digest = app.away_changed(Some(away), None);
            app.screentime.away(away);
            let brk = app.config.screentime.secs().1;
            app.breaks.away(away, crate::screentime::wall_secs(), brk);
            // Nothing shown changed, but for the island's return digest (`attention`).
            app.touched = if digest { Touched::BARS } else { Touched::NONE };
            Task::none()
        }
        // kestrel idle holds Caffeine (it outlives the shell): what it says is shown, also a
        // change made elsewhere (`kestrel idle inhibit`). A time it was set for stays only
        // while it is on.
        // Not running (None): nothing holds Caffeine, and it shows off.
        Message::CaffeineHeld(held) => {
            let on = held.unwrap_or(false);
            if on != app.switches.caffeine {
                app.switches.caffeine = on;
                crate::state::update(|s| {
                    s.toggles.caffeine = on;
                    if !on {
                        s.toggles.caffeine_until = None;
                    }
                });
            }
            Task::none()
        }
        Message::TintDone(_, Ok(())) => Task::none(),
        Message::TintDone(what, Err(why)) => {
            let night = services::toggles::night_light();
            app.switches.night_light = night;
            app.dim = services::toggles::dim_level();
            crate::state::update(|s| s.toggles.night_light = night);
            Task::done(Message::Failed(what.to_string(), why))
        }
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
            app.containers_running = n;
            Task::none()
        }
        Message::Ports(p) => {
            app.ports = p;
            Task::none()
        }
        Message::Agents(v) => {
            crate::agent_setup::seen(&v.config_dirs);
            app.coding.sessions = v.sessions;
            app.coding.details = v.details;
            app.agents_changed();
            app.limits_changed();
            // The agent a triage run shows answered: the next comes up (app/attention.rs).
            app.run_follow()
        }
        Message::Ci(v) => {
            app.coding.ci = v;
            Task::none()
        }
        Message::FocusAgent(id) => app.focus_agent(&id),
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
        Message::ClockCard(w) => app.clock_card_open(w),
        Message::ClocksDue => {
            app.clocks_due();
            Task::none()
        }
        Message::ExpandOsd => {
            let open = !app.osd_expanded && app.expandable();
            app.expand(open);
            Task::none()
        }
        _ => unreachable!("routed here by app::dispatch"),
    }
}
