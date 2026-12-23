//! Applying a changed config.toml or init.lua without restarting.

use super::*;

/// Why config.toml was read, which decides what a mistake in it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ConfigFrom {
    /// The file was saved (by hand or by kestrel): a mistake is reported.
    File,
    /// Settings changed something: a mistake elsewhere in the file is left to the watcher.
    Settings,
    /// The Lua layer has a new bar: with a mistake, the running settings take it.
    Lua,
}

/// config.toml as read, and why.
#[derive(Clone, Debug)]
pub(crate) struct ConfigRead {
    pub from: ConfigFrom,
    /// Which read this is (`App::config_reads`): an older one answering late is dropped.
    pub seq: u64,
    pub config: Result<config::Read, String>,
}

impl App {
    /// Reads config.toml off the UI thread, after every change already queued for it
    /// (`crate::disk`), and applies it when it is in (`ConfigRead`).
    pub(crate) fn read_config(&mut self, from: ConfigFrom) -> Task<Message> {
        self.config_reads += 1;
        let seq = self.config_reads;
        Task::perform(
            crate::disk::run(move || ConfigRead {
                from,
                seq,
                config: config::read(),
            }),
            |r| match r {
                Some(r) => Message::ConfigRead(Box::new(r)),
                None => Message::Batch(Vec::new()),
            },
        )
    }
}

/// config.toml, as read: applied as each reason asks (what the handlers did when they read it
/// in place).
pub(crate) fn config_read(app: &mut App, r: ConfigRead) -> Task<Message> {
    if r.seq <= app.config_applied {
        return Task::none();
    }
    app.config_applied = r.seq;
    match (r.from, r.config) {
        (
            from,
            Ok(config::Read {
                config: c,
                mistakes,
                unknown,
            }),
        ) => {
            // A wrong value in one key: the rest applies, that key keeps its last good value,
            // and the saved file's mistakes (and the keys it does not know) are said together
            // (once per distinct set). Settings' and Lua's reads leave them to the watcher's.
            if from == ConfigFrom::File {
                app.say_config(None, &mistakes, &unknown);
            } else if mistakes.is_empty() && unknown.is_empty() {
                app.config_error = None;
            }
            // Hyprland's settings.lua is written from config.toml ([hyprland], shortcuts, rules,
            // devices, cursor, editor): a hand edit reaches it too, not only Settings' changes (a
            // hand-set `[hyprland.animations]` stayed unwritten: 2026-12-14). Written only when
            // its text changes, on the disk writer; Hyprland reloads it by itself.
            if from == ConfigFrom::File {
                crate::hypr_settings::write_lua();
            }
            // Plugin settings live in config.toml: plugins reload when they change (whichever
            // read sees it first: an older read answering late is dropped).
            if c.plugins != app.plugin_settings {
                app.plugin_settings = c.plugins.clone();
                crate::lua::reload();
            }
            apply_config(app, c)
        }
        // A file that can't be read whole (not TOML) keeps everything as it was and says where
        // it is (once per distinct mistake), instead of falling back to the defaults.
        (ConfigFrom::File, Err(e)) => {
            app.say_config(Some(&e), &[], &[]);
            Task::none()
        }
        // A hand-made mistake elsewhere in the file: the watcher says where.
        (ConfigFrom::Settings, Err(_)) => Task::none(),
        (ConfigFrom::Lua, Err(_)) => {
            // The file's last good config, not the one in effect (game mode's look would be
            // stored as the file's: QA 2026-12-05).
            let mut c = app.config_file.clone();
            app.lua_bar.apply(&mut c.bar);
            apply_config(app, c)
        }
    }
}

/// Use a freshly read config (with the Lua layer's bar on top), updating only what changed.
pub(crate) fn apply_config(app: &mut App, c: Config) -> Task<Message> {
    app.config_file = c.clone();
    let mut c = super::game_look(c, app.switches.game_mode);
    crate::look::apply(&c);
    app.lua_bar.apply(&mut c.bar);
    if c == app.config {
        return Task::none();
    }
    for id in c.bar.ids() {
        if !crate::modules::known(id) && !app.chips.contains_key(id) {
            log::info!("bar: {id:?} is not a module (yet); a Lua widget may define it");
        }
    }
    let strips_changed = c.frame() != app.config.frame();
    let wallpaper_changed = c.wallpaper != app.config.wallpaper;
    // The accent, or the apps' fonts (Qt gets them with the colours), change the colours
    // written for apps.
    let accent_changed = c.accent != app.config.accent
        || c.look.for_apps() != app.config.look.for_apps()
        || c.theme_apps != app.config.theme_apps
        // Frosted or black: the apps' windows follow the shell's material (a report: set to
        // black in Settings, only the bar went black).
        || c.material != app.config.material;
    // Quiet hours and night light's schedule follow their settings at once, however they
    // changed (Settings or a hand edit).
    let quiet_changed = c.quiet_from != app.config.quiet_from || c.quiet_to != app.config.quiet_to;
    let night_changed = c.night_light_schedule != app.config.night_light_schedule;
    // Surfaces move to or from the GPU at their next frame.
    if c.gpu != app.config.gpu {
        kestrel_scene::gpu::set_enabled(c.gpu);
    }
    app.config = c;
    let mut tasks = Vec::new();
    if quiet_changed {
        app.switches.quiet_auto = None;
        app.quiet_schedule();
    }
    if night_changed {
        app.switches.night_auto = None;
        tasks.push(app.night_schedule());
    }
    if accent_changed {
        tasks.push(app.recolour());
    }
    if wallpaper_changed {
        // A new picture, not the old one read back.
        app.wall.restoring = false;
        tasks.push(load_wallpaper(&app.config));
    }
    // Only a new frame size needs new surfaces; style and the rest change in place.
    if strips_changed {
        tasks.push(app.rebuild_outputs());
    } else {
        tasks.push(app.apply_frame());
    }
    log::info!("config: applied changes");
    Task::batch(tasks)
}

pub(crate) fn lua_event(app: &mut App, e: crate::lua::Event) -> Task<Message> {
    use crate::lua::Event;
    match e {
        Event::Loaded { bar, widgets } => {
            app.chips.retain(|name, _| widgets.contains(name));
            // A centre Lua sets is not the file's: config.toml's island rewrite holds off.
            crate::config::lua_sets_centre(bar.center.is_some());
            app.lua_bar = bar;
            app.read_config(ConfigFrom::Lua)
        }
        Event::Widget(name, Some(chip)) => {
            app.chips.insert(name, chip);
            Task::none()
        }
        Event::Widget(name, None) => {
            app.chips.remove(&name);
            Task::none()
        }
        Event::Error(e) => {
            log::warn!("lua: {e}");
            app.say(Said::LuaError(Notice::new("init.lua", e.as_str())));
            Task::none()
        }
        Event::Notify(title, body) => {
            app.say(Said::Script(Notice::new(title, body)));
            Task::none()
        }
        Event::Island(icon, title, detail) => {
            app.say(Said::ScriptIsland {
                icon: icon
                    .as_deref()
                    .and_then(Icon::named)
                    .unwrap_or(Icon::Sparkles),
                title,
                detail,
            });
            Task::none()
        }
        Event::Exec(cmd) => Task::done(Message::Dispatch(
            crate::services::compositor::Action::Exec(String::from(&cmd)),
        )),
        // A script's read (`kestrel.query`): the user's own code, so no agent policy; it waits
        // on its own thread, never the shell on it.
        Event::Query(q, n, reply) => {
            app.touched = Touched::NONE;
            let _ = reply.send(app.rows(q, n));
            Task::none()
        }
        // A script's `kestrel.call`: done as the socket's commands are.
        Event::Call(c) => app.command(c),
        // A script turned off or the scripts loaded: Settings › Plugins reads them again.
        Event::Scripts => Task::done(Message::Panel(crate::panels::Message::Settings(
            crate::panels::settings::Message::ReadPlugins,
        ))),
        Event::Wallpaper(what) => {
            // Applied by the pause policy at the end of this turn (`sync_live`); nothing a view
            // shows changes.
            app.touched = Touched::NONE;
            app.wallpaper_do(what);
            Task::none()
        }
    }
}

impl App {
    /// config.toml's mistakes and the keys it does not know, said in one notice with "Open
    /// config.toml" (`config::notice`, the one wording), once per distinct set: at boot as on a
    /// save (a mistake there at boot went only to the journal: critique A21).
    pub(crate) fn say_config(
        &mut self,
        whole: Option<&str>,
        mistakes: &[String],
        unknown: &[String],
    ) {
        let Some((title, body)) = config::notice(whole, mistakes, unknown) else {
            self.config_error = None;
            return;
        };
        let said = Some(format!("{title}\n{body}"));
        if self.config_error == said {
            return;
        }
        self.config_error = said;
        self.say(Said::Config(Notice {
            actions: vec![(
                format!("kestrel-open:{}", config::path().display()),
                "Open config.toml".into(),
            )],
            ..Notice::new(title, body)
        }));
    }
}
