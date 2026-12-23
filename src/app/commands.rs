//! Commands carried out (`api::Command`, read at one place: `api::parse`), and game mode.

use super::*;
use crate::api::{self, Command, LockKey, Pick, Question, Volume};

impl App {
    /// A command line that came as text (a `kestrel:` mouse action, checked when config.toml
    /// was read; a line typed in the launcher), read and carried out. A line that is no command
    /// is said in the log.
    pub(crate) fn ipc(&mut self, line: &str) -> Task<Message> {
        match api::parse(line) {
            Ok(api::Request::Do(c)) => self.command(c),
            Ok(_) => {
                log::error!(
                    "command line {:?} is a question for the socket",
                    crate::ipc::verb(line)
                );
                Task::none()
            }
            Err(why) => {
                log::error!("command line {line:?}: {why}");
                Task::none()
            }
        }
    }

    /// A question from the socket, by its number: answered through `ipc::answer`.
    pub(crate) fn asked(&mut self, id: u64, q: Question) -> Task<Message> {
        match q {
            // The screen-share portal's question.
            Question::SharePick(ask) => self.share_pick(id, &ask),
            // A script's question (`kestrel dmenu`): its lines in the launcher.
            Question::Dmenu(ask) => self.dmenu(id, &ask),
            // The live wallpaper (`app::live`).
            Question::Wallpaper(w) => self.wallpaper_command(id, w),
            // An agent's read (`kestrel q`) or tool call (`kestrel mcp`) (`app::query`).
            Question::Query(ask) => self.query(id, ask),
            Question::Mcp(ask) => self.agent_call(id, &ask),
        }
    }

    /// A command carried out. Every one is named here, with no catch-all: a command added to
    /// `api::Command` and not handled does not build.
    pub(crate) fn command(&mut self, c: Command) -> Task<Message> {
        match c {
            // The default app for a kind of thing ("files", "browser", …), opening an optional
            // path: what Settings > Default apps chose, terminal apps in the default terminal.
            Command::OpenDefault { kind, path } => {
                let mime = match kind.as_str() {
                    "files" => "inode/directory",
                    "browser" => "x-scheme-handler/https",
                    "mail" => "x-scheme-handler/mailto",
                    "text" => "text/plain",
                    // A MIME type (`api::parse` takes nothing else).
                    other => other,
                }
                .to_string();
                let arg = if path.is_empty() && kind == "files" {
                    std::env::var("HOME").unwrap_or_default()
                } else {
                    path
                };
                // The default and its desktop file are read off the UI thread.
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || {
                            services::defaults::command_for(&mime, &arg)
                        })
                        .await
                        .ok()
                        .flatten()
                    },
                    move |cmd| match cmd {
                        Some(cmd) => Message::Dispatch(services::compositor::Action::Exec(cmd)),
                        None => {
                            log::warn!("open-default {kind}: no default app");
                            Message::Batch(Vec::new())
                        }
                    },
                )
            }
            // Settings is a window of its own: opened, or brought forward if open. A toggle
            // closes it when it is the window in front (as every other toggle closes its panel).
            Command::ToggleSettings
                if self.settings_window.is_some() && self.hypr.window_class == SETTINGS_CLASS =>
            {
                self.close_settings()
            }
            Command::ToggleSettings | Command::Settings(None) => self.open_settings(),
            Command::CloseSettings => self.close_settings(),
            // Settings on a page: `kestrel settings sound` (bindable in Settings > Shortcuts).
            Command::Settings(Some(p)) => self.settings_at(p),
            // `kestrel screenshot screen [copy]`, `kestrel record screen [sound|mic|both]`
            // (app/capture.rs).
            Command::Screenshot { area, copy } => self.screenshot(area, copy),
            Command::Record { area, sound } => self.record(area, sound),
            // `kestrel pick colour` (app/capture.rs).
            Command::Pick(Pick::Colour) => self.pick_colour(),
            // `kestrel pick text`: the text in a part of the screen, copied (app/capture.rs).
            Command::Pick(Pick::Text) => self.pick_text(),
            // `kestrel pick qr`: the QR code in a part of the screen, read and copied.
            Command::Pick(Pick::Qr) => self.pick_qr(),
            // `kestrel keys`: the shortcuts pressed shown on screen, or no longer.
            Command::Keys => {
                self.keys_on = !self.keys_on;
                if !self.keys_on {
                    self.keys_shown = None;
                }
                Task::none()
            }
            // From the keyboard (a shortcut): what opens takes the keys.
            Command::Toggle(r) => {
                self.panel_keys = true;
                self.open_route(r, None)
            }
            // `kestrel switch next|previous|done`: the window switcher held from Alt+Tab.
            Command::Switch(step) => self.switch_windows(step),
            // `open desk/sound`: shown on that page; already open, moved to it.
            Command::Open(r) => {
                let open = self
                    .panel
                    .as_ref()
                    .is_some_and(|o| o.open && Some(o.kind) == r.kind());
                match (open, r) {
                    (true, api::Route::Desk(page)) => Task::done(Message::Panel(
                        panels::Message::Desk(panels::desk::Message::Show(page)),
                    )),
                    (true, _) => Task::none(),
                    (false, _) => {
                        self.panel_keys = true;
                        self.open_route(r, None)
                    }
                }
            }
            // The bar's buttons from the keyboard (app/bar_keys.rs).
            Command::FocusBar => self.focus_bar(),
            Command::AgentNext => self.agent_next(),
            // `kestrel back` (app/back.rs).
            Command::Back => self.go_back(),
            // `kestrel attention` (app/attention.rs): what the island's level-3 slot holds.
            Command::Attention => self.attend(),
            // `kestrel app <id>`: launch or focus (app/back.rs's jump keeps where it left).
            Command::App(id) => self.app_or_window(&id),
            Command::Close => self.close(),
            // `kestrel open command [--selection]` (app/panel_flow.rs): the selection is read
            // off the UI thread, refused while private reads are (`clipboard::selection_text`).
            Command::Find {
                selection: false,
                scope,
            } => self.open_command(None, scope),
            Command::Find {
                selection: true,
                scope,
            } => Task::perform(
                async {
                    tokio::task::spawn_blocking(services::clipboard::selection_text)
                        .await
                        .map_err(|e| e.to_string())
                        .flatten()
                },
                move |r| Message::Selected(r, scope),
            ),
            Command::GameMode => self.change(Change::GameMode),
            Command::Turn(sw, how) => self.turn(sw, how),
            Command::PowerMode(m) => self.change(Change::Profile(match m {
                api::PowerMode::Saver => crate::services::power::Profile::PowerSaver,
                api::PowerMode::Balanced => crate::services::power::Profile::Balanced,
                api::PowerMode::Performance => crate::services::power::Profile::Performance,
            })),
            Command::Session(a) => self.session(a),
            // A made-up shortcut, pop-up or prompt on screen, for the rig (`shell::keys`).
            #[cfg(feature = "devtools")]
            Command::Preview(which, arg) => self.preview(&which, arg.as_deref()),
            #[cfg(feature = "memtrace")]
            Command::Memdump => {
                log::info!("memdump: {}", crate::memtrace::dump());
                Task::none()
            }
            // A lock key: said as the keyboard Hyprland types with has it (nothing when it did
            // not say, `hyprland::locks`).
            Command::Osd(key) => {
                let is_caps = key == LockKey::Caps;
                Task::perform(hyprland::locks(), move |l| match l {
                    Some((c, n)) => Message::Locks(c, n, is_caps),
                    None => Message::Batch(Vec::new()),
                })
            }
            // The focused window's app: its sound streams muted, unmuted or toggled.
            Command::Volume(Volume::App(mute)) => self.mute_focused_app(mute),
            // The mute key: the bar's and the Desk's mute, said in the island (the change is
            // set as asked at once, so the sound server's answer is no news to wait for).
            Command::Volume(Volume::Mute) => {
                if self.audio.sink().is_none() {
                    return Task::none();
                }
                let t = self.change(Change::SinkMute);
                self.say(Said::Volume);
                t
            }
            // The volume keys: Settings > Sound's step, on whole steps.
            Command::Volume(Volume::Up) => self.volume_key(self.key_step()),
            Command::Volume(Volume::Down) => self.volume_key(-self.key_step()),
            Command::Volume(Volume::By(step)) => self.volume_key(step),
            // `kestrel media play-pause|play|pause|next|previous|stop`: the media keys, on the
            // player the island shows (`mpris::State::main`, as Desk › Now's own keys and
            // the lock screen's buttons), over MPRIS.
            Command::Media(what) => {
                let Some(bus) = self.media.main().map(|p| p.bus.clone()) else {
                    return Task::none();
                };
                Task::future(mpris::command(media_command(what, bus))).discard()
            }
            // Dictation's key (Right Alt held: start, let go: stop), through kestrel so a key
            // pressed while voxtype is not running says why in the island; stop and cancel
            // only log (a failed start already said it).
            Command::Dictation(d) => {
                use crate::api::Dictation;
                let r = match d {
                    Dictation::Start => services::dictation::signal(true),
                    Dictation::Stop => services::dictation::signal(false),
                    Dictation::Cancel => services::dictation::cancel().map(drop),
                };
                match (d, r) {
                    (_, Ok(())) => {}
                    (Dictation::Start, Err(why)) => {
                        self.say(Said::Failed {
                            what: "Dictation not started".into(),
                            why,
                        });
                    }
                    (_, Err(why)) => log::info!("dictation {d:?}: {why}"),
                }
                Task::none()
            }
            // The microphone's key: the Desk's mute, said in the island.
            Command::MicMute => {
                if self.audio.source().is_none() {
                    return Task::none();
                }
                let t = self.change(Change::SourceMute);
                self.say(Said::Mic);
                t
            }
            Command::Brightness(step) => self.brightness_by(step),
            // `kestrel timer 25m`, `stopwatch`, `alarm 7:30`, `timer pause`… (crate::clocks).
            Command::Clock(ask) => {
                self.clock(&ask);
                Task::none()
            }
            // `kestrel notification act|dismiss|restore` (app/alerts.rs).
            Command::Notification(what) => self.notification_command(what),
            // `kestrel paste …`: transforms and the paste stack (app/paste.rs).
            Command::Paste(p) => self.paste(p),
        }
    }

    /// `kestrel app <id>`: launch or focus (U2). The jump keeps where it left (`back.rs`).
    fn app_or_window(&mut self, id: &str) -> Task<Message> {
        match panels::command::launch_or_focus(&mut self.panels.command, id, &self.hypr.windows) {
            Ok(a) => crate::app::route::close_then(self, Message::Dispatch(a)),
            Err(why) => Task::done(Message::Failed("Not opened".into(), why)),
        }
    }

    /// `kestrel switch …`: the window switcher (`panels::overview`), on the focused screen. A
    /// `done` with nothing held does nothing (the release bind fires at every Alt let go).
    fn switch_windows(&mut self, step: api::WindowSwitch) -> Task<Message> {
        let shown = self
            .panel
            .as_ref()
            .is_some_and(|p| p.open && p.kind == PanelKind::Overview);
        let o = match self.focused() {
            Ok(o) => o,
            Err(_) if step == api::WindowSwitch::Done => return Task::none(),
            Err(why) => return Task::done(Message::Failed("Not opened".into(), why)),
        };
        let at = Rectangle::new(
            kestrel_runtime::Point::new(o.size.width / 2.0, 0.0),
            Size::new(0.0, tok::BAR),
        );
        let id = o.id;
        let room =
            panels::overview::Room::on(self.config.bar.style.floating(), self.frame(), o.size);
        // From the keyboard: it takes the keys once shown.
        if step != api::WindowSwitch::Done {
            self.panel_keys = true;
        }
        let a = panels::overview::switch(
            &mut self.panels.overview,
            &self.hypr,
            shown,
            id,
            at,
            room,
            step,
        );
        // Alt let go: the window chosen is focused as a switch, not a jump (app/back.rs).
        use crate::services::compositor::Action::FocusWindow;
        match a {
            panels::action::Action::Dispatch(FocusWindow(w)) => Task::done(Message::Switched(w)),
            panels::action::Action::CloseThen(FocusWindow(w)) => {
                crate::app::route::close_then(self, Message::Switched(w))
            }
            a => crate::app::route::perform(self, a, |m| {
                Message::Panel(panels::Message::Overview(m))
            }),
        }
    }

    /// Settings > Sound's step for the volume keys, in percent.
    fn key_step(&self) -> f32 {
        self.config.sound.step.clamp(1, 25) as f32
    }

    /// The output's volume `step` percent up or down, said in the island, with the click
    /// heard at the new volume (the output's own level) when Settings > Sound has it.
    fn volume_key(&mut self, step: f32) -> Task<Message> {
        if self.audio.sink().is_none() {
            return Task::none();
        }
        let r = self.step_volume(step);
        if r.is_ok() {
            self.say(Said::VolumeKey);
        }
        super::change::sound(r)
    }

    /// `kestrel brightness <step>`: the laptop's backlight, a monitor's over DDC/CI, or the
    /// picture dimmed.
    fn brightness_by(&mut self, step: f32) -> Task<Message> {
        // The laptop screen off (docked): the keys dim the picture instead.
        // A level is changed only from one actually read: a guess of 50 % made a
        // monitor at 100 % jump to 55 % (QA 2026-12-05).
        let not_changed =
            |why: &str| Task::done(Message::Failed("Brightness not changed".into(), why.into()));
        if let Some(bus) = self.ddc_target() {
            let Some(cur) = self.ddc_level.get(&bus).copied() else {
                return not_changed("the monitor has not said its brightness yet");
            };
            let v = (cur + step / 100.0).clamp(0.0, 1.0);
            self.ddc_level.insert(bus, v);
            self.say(Said::Brightness(v));
            return Task::future(services::ddc::set(bus, v)).discard();
        }
        let laptop = self.outputs.iter().any(|o| o.name.starts_with("eDP"));
        // A screen without a settable backlight (no DDC/CI either) has its picture
        // dimmed: its own way to be darker, not a stand-in for a failure.
        if !laptop {
            let v = (self.dim + step / 100.0).clamp(toggles::MIN_GAMMA as f32 / 100.0, 1.0);
            self.dim = v;
            self.say(Said::Brightness(v));
            return Task::perform(toggles::set_dim(v), |r| {
                Message::TintDone("Screen not dimmed", r)
            });
        }
        let Some(cur) = self.brightness.or_else(power::brightness) else {
            return not_changed("the laptop's backlight can't be read");
        };
        // Stepped from the last level asked for, so held keys never lose a step; the pop-up
        // shows the backlight as read back once it changed (`Message::Backlight`).
        let v = (cur + step / 100.0).clamp(0.01, 1.0);
        self.brightness_asked = Some(Instant::now());
        // At an end (1 %, full) nothing changes, so nothing is read back: the level the
        // screen has is said now (a key at the end showed nothing at all).
        if v == cur {
            let now = power::brightness().unwrap_or(cur);
            self.say(Said::Brightness(now));
            return Task::none();
        }
        self.brightness = Some(v);
        Task::perform(power::set_brightness(v), |r| {
            crate::app::route::failed("Brightness not changed", r)
        })
    }

    /// The backlight's change now is one the brightness keys (or the bar's wheel) asked for:
    /// its read-back is said in the island (`Message::Backlight`), and the level stays the one
    /// last asked for while they step.
    pub(crate) fn brightness_by_key(&self) -> bool {
        const ANSWERED_WITHIN: Duration = Duration::from_millis(500);
        self.brightness_asked
            .is_some_and(|t| t.elapsed() < ANSWERED_WITHIN)
    }

    /// `kestrel preview <what> [arg]` (the rig): a made-up shortcut, pop-up or prompt.
    #[cfg(feature = "devtools")]
    fn preview(&mut self, which: &str, arg: Option<&str>) -> Task<Message> {
        use panels::auth::Preview;
        if which == "keys" {
            return Task::done(Message::Key(arg.unwrap_or("Super+Shift+S").to_string()));
        }
        // A fault, not a look: the bar's next frame blocks its render thread in its present
        // for good, as a hung driver would; the watchdog names it and holds its pings back,
        // and systemd starts the shell again (src/watchdog.rs).
        if which == "stall-render" {
            kestrel_scene::stall_next_present();
            self.bar_host.redraw_all();
            return Task::none();
        }
        // Every pop-up there is (DESIGN-v2 §12 rule 3), each through its real path: the
        // volume and the microphone read as the sound server has them (the development machine's: only
        // read, never changed), the other levels with made-up values.
        match which {
            "volume" | "volume-boost" => {
                self.say(Said::Volume);
                return Task::none();
            }
            "mic-off" => {
                self.say(Said::Mic);
                return Task::none();
            }
            "brightness" => {
                self.say(Said::Brightness(0.7));
                return Task::none();
            }
            "keyboard-light" => return Task::done(Message::KeyboardLight(1, 2)),
            "caps" => return Task::done(Message::Locks(true, false, true)),
            _ => {}
        }
        match panels::auth::preview(which) {
            Some(Preview::Polkit(r)) => {
                Task::done(Message::Polkit(services::polkit::Event::Ask(r)))
            }
            Some(Preview::Wifi(a)) => Task::done(Message::WifiAsk(a)),
            Some(Preview::Bt(a)) => Task::done(Message::BtAsk(a)),
            Some(Preview::Keyring(p)) => {
                Task::done(Message::KeyringAsk(services::keyring::Ask::Prompt(p)))
            }
            None => {
                log::warn!("preview: nothing called {which}");
                Task::none()
            }
        }
    }
}

impl App {
    /// The output's volume `step` percent up or down, on whole steps up to the maximum; a muted
    /// output is heard again (the volume keys and scrolling on the bar's volume). Stepped from
    /// the level last set, which stands until the sound server has caught up
    /// (`App::set_sink_volume`): a held key's steps, faster than its answers, each count.
    /// Ok, or why PipeWire could not take it.
    pub(crate) fn step_volume(&mut self, step: f32) -> Result<(), String> {
        let Some(cur) = self.audio.sink().map(|d| d.volume) else {
            return Ok(());
        };
        self.set_sink_volume(stepped(cur, step, self.config.sound.top()))
    }

    /// `kestrel volume mute-app | unmute-app | toggle-mute-app`: the sound of the focused
    /// window's app, muted (`Some(true)`), heard again (`Some(false)`) or toggled (`None`: muted
    /// unless all of it is already). Its streams are the ones its process or a process it
    /// started plays (`audio::streams_of`, by each stream's `application.process.id`), so a
    /// browser's window mutes that browser, not another app with the same name. Said in the
    /// island in words, with the app's name and icon; what could not be done is said as every
    /// failure is (`Message::Failed`).
    pub(crate) fn mute_focused_app(&mut self, mute: Option<bool>) -> Task<Message> {
        let Some(w) = self
            .hypr
            .windows
            .iter()
            .find(|w| w.address == self.hypr.window_address)
        else {
            return Task::none();
        };
        // The parents of the few processes that play, read from /proc (in memory, a few
        // small reads): never the whole process table.
        let found = audio::streams_of(&self.audio.apps, w.pid, audio::parent_of);
        let Some(first) = found.first() else {
            let name = services::apps::name_for_class(&w.class);
            let name = if name.is_empty() {
                w.class.clone()
            } else {
                name
            };
            return Task::done(Message::Failed(
                "Sound not changed".into(),
                format!("{name} is not playing any sound"),
            ));
        };
        let on = mute.unwrap_or_else(|| !found.iter().all(|a| a.muted));
        for a in &found {
            if let Err(why) = audio::command(audio::Command::AppMute(a.streams.clone(), on)) {
                return super::change::sound(Err(why));
            }
            // The whole app muted: its row in the sound lists says so before PipeWire does.
            if let Some(all) = self.audio.apps.iter_mut().find(|x| x.streams == a.streams) {
                all.muted = on;
            }
        }
        self.say(Said::AppMuted {
            name: first.name.clone(),
            muted: on,
            picture: first.icon_path(),
        });
        Task::none()
    }
}

/// The MPRIS command for `kestrel media <what>` on the player at `bus`.
fn media_command(what: api::Media, bus: String) -> mpris::Command {
    use api::Media;
    use mpris::Command as C;
    match what {
        Media::PlayPause => C::PlayPause(bus),
        Media::Play => C::Play(bus),
        Media::Pause => C::Pause(bus),
        Media::Stop => C::Stop(bus),
        Media::Next => C::Next(bus),
        Media::Previous => C::Previous(bus),
    }
}

/// Whole notches in a scroll of `lines` (positive = up), with what is left of a notch kept
/// in `acc`: a mouse wheel's notch is one line, a touchpad sends many small fractions of one,
/// each of which was a whole step (a flick ran the volume from quiet to full). Turning back
/// drops what was left the other way.
pub(crate) fn notches(acc: &mut f32, lines: f32) -> i32 {
    if *acc * lines < 0.0 {
        *acc = 0.0;
    }
    *acc += lines;
    let n = acc.trunc();
    *acc -= n;
    n as i32
}

/// The volume one step of `step` percent from `cur`, on whole steps, from silent to `max`. A
/// step never moves the other way: up from a level above `max` (boosted, then the maximum
/// lowered) stays where it is instead of dropping to `max`.
pub(crate) fn stepped(cur: f32, step: f32, max: f32) -> f32 {
    let unit = step.abs().max(0.01) / 100.0;
    let v = (((cur + step / 100.0) / unit).round() * unit).clamp(0.0, max);
    if step > 0.0 { v.max(cur) } else { v.min(cur) }
}

/// The game mode flag in the session's runtime folder; none without one (the shared temporary
/// folder stood in, outliving the session: QA 2026-12-05).
pub(crate) fn game_mode_flag() -> Option<std::path::PathBuf> {
    let dir = std::env::var_os("XDG_RUNTIME_DIR").filter(|d| !d.is_empty())?;
    Some(std::path::PathBuf::from(dir).join(format!(
        "kestrel-game-mode-{}",
        std::env::var("HYPRLAND_INSTANCE_SIGNATURE").unwrap_or_default()
    )))
}

/// Records game mode in the runtime directory (cleared at logout), so a restarted shell agrees
/// with Hyprland about whether it is on. Written by the disk writer, in order.
pub fn remember_game_mode(on: bool) {
    crate::disk::write(move || write_game_mode(on));
}

fn write_game_mode(on: bool) {
    let Some(flag) = game_mode_flag() else {
        log::error!("game mode not remembered: XDG_RUNTIME_DIR is not set");
        return;
    };
    let r = if on {
        std::fs::write(&flag, b"")
    } else {
        std::fs::remove_file(&flag).or_else(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                Ok(())
            } else {
                Err(e)
            }
        })
    };
    if let Err(e) = r {
        log::warn!("game mode flag {}: {e}", flag.display());
    }
}

impl App {
    /// `kestrel <switch> on|off|toggle|<length>` (`Command::Turn`): the change the Desk's tile
    /// makes, read against the switch as it is now (on asked of what is on does nothing), so a
    /// key, a script, Lua and an agent turn it exactly as the tile does (STRUCTURE-AUDIT #4).
    fn turn(&mut self, sw: api::SystemSwitch, how: api::Turn) -> Task<Message> {
        use api::{SystemSwitch as S, Turn};
        let now = {
            let (_, cx) = super::cx::of(self);
            match sw {
                S::Wifi => Some(cx.net.wifi_enabled),
                S::Bluetooth => Some(cx.bt.powered),
                S::Airplane => Some(cx.airplane()),
                S::Dnd => Some(cx.dnd),
                S::NightLight => Some(cx.night_light),
                S::Caffeine => Some(cx.caffeine),
                S::Warp => cx.vpn.warp,
                S::Tailscale => cx.vpn.tailscale,
                S::Present => Some(cx.hypr.mirrored),
            }
        };
        let Some(on) = now else {
            let what = if sw == S::Warp {
                "Cloudflare WARP"
            } else {
                "Tailscale"
            };
            return Task::done(Message::Failed(
                "Not changed".into(),
                format!("{what} is not running"),
            ));
        };
        if let Turn::For(ms) = how {
            let minutes = ms.div_ceil(60_000).max(1);
            return self.change(if sw == S::Dnd {
                Change::DndFor(minutes)
            } else {
                Change::CaffeineFor(minutes)
            });
        }
        let want = match how {
            Turn::On | Turn::For(_) => true,
            Turn::Off => false,
            Turn::Flip => !on,
        };
        if want == on {
            return Task::none();
        }
        self.change(match sw {
            S::Wifi => Change::Wifi(want),
            S::Bluetooth => Change::Bluetooth(want),
            S::Airplane => Change::Airplane,
            S::Dnd => Change::Dnd,
            S::NightLight => Change::NightLight,
            S::Caffeine => Change::Caffeine,
            S::Warp => Change::Warp(want),
            S::Tailscale => Change::Tailscale(want),
            S::Present => Change::Present,
        })
    }

    /// `kestrel session sleep|log-out|restart|shut-down`: as the power menu does it
    /// (`power::run`). Restart and shut down are refused while packages are being installed (the
    /// power menu asks "anyway?" there; a key has no one to ask).
    fn session(&mut self, a: api::SessionAct) -> Task<Message> {
        use crate::panels::power::Action as P;
        let a = match a {
            api::SessionAct::Sleep => P::Sleep,
            api::SessionAct::LogOut => P::LogOut,
            api::SessionAct::Restart => P::Restart,
            api::SessionAct::ShutDown => P::ShutDown,
        };
        if matches!(a, P::Restart | P::ShutDown) && crate::services::upgrade::transaction_running()
        {
            return Task::done(Message::Failed(
                a.failed_words().into(),
                "Packages are being installed".into(),
            ));
        }
        super::route::perform(
            self,
            crate::panels::power::run::<crate::panels::Message>(a),
            Message::Panel,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{media_command, notches, stepped};
    use crate::services::mpris::Command;

    #[test]
    fn media_words_name_their_mpris_command() {
        use crate::api::{Command as Do, Request, parse};
        let c = |w: &str| match parse(&format!("media {w}")) {
            Ok(Request::Do(Do::Media(m))) => {
                Some(media_command(m, "org.mpris.MediaPlayer2.x".into()))
            }
            _ => None,
        };
        assert!(matches!(c("play-pause"), Some(Command::PlayPause(b)) if b.ends_with(".x")));
        assert!(matches!(c("play"), Some(Command::Play(_))));
        assert!(matches!(c("pause"), Some(Command::Pause(_))));
        assert!(matches!(c("stop"), Some(Command::Stop(_))));
        assert!(matches!(c("next"), Some(Command::Next(_))));
        assert!(matches!(c("previous"), Some(Command::Previous(_))));
        assert!(c("seek").is_none());
    }

    #[test]
    fn a_volume_step_never_goes_the_wrong_way() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        // Whole steps, up to the maximum.
        assert!(near(stepped(0.5, 5.0, 1.5), 0.55));
        assert!(near(stepped(1.48, 5.0, 1.5), 1.5));
        assert!(near(stepped(0.01, -5.0, 1.5), 0.0));
        // Boosted past the bar's old 100 % cap: up goes on up.
        assert!(near(stepped(1.2, 5.0, 1.5), 1.25));
        // Above a maximum lowered since: up stays, down comes down.
        assert!(near(stepped(1.3, 2.0, 1.0), 1.3));
        assert!(near(stepped(1.3, -2.0, 1.0), 1.0));
    }

    #[test]
    fn small_scrolls_add_up_to_whole_notches() {
        let mut acc = 0.0;
        // A wheel: a step a notch.
        assert_eq!(notches(&mut acc, 1.0), 1);
        assert_eq!(notches(&mut acc, -2.0), -2);
        // A touchpad flick: 3 px a time (iced's pixels, 40 to a line) is no step until a
        // whole line has gone by.
        acc = 0.0;
        let steps: i32 = (0..20).map(|_| notches(&mut acc, 3.0 / 40.0)).sum();
        assert_eq!(steps, 1);
        // Turning back drops what was left the other way: 0.9 up, then 0.5 down is no step.
        acc = 0.0;
        assert_eq!(notches(&mut acc, 0.9), 0);
        assert_eq!(notches(&mut acc, -0.5), 0);
        assert_eq!(notches(&mut acc, -0.5), -1);
    }
}
