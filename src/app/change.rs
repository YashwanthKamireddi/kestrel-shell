//! Changes to the system the shell holds: radios, Do not disturb, night light, sound levels,
//! brightness, joining networks, connecting devices. One list (`panels::action::Change`, what a
//! surface may ask for) and one place that carries it out (`App::change`), whoever asks: the
//! control centre, Settings, the bar's buttons, the island or an IPC command. Each change is shown at once (the shell's state is
//! set as asked, never waiting on the service) and sent on; the service's next report is the
//! truth again.

use super::*;

impl App {
    /// Present is over: Do not disturb and night light back as they were before it, its
    /// memory cleared. `layout`: the screens put back too (Present found over when the shell
    /// starts); not when the copy was ended by Present itself (already back), in Settings or
    /// by a screen unplugged (the user's layout from then on).
    pub(crate) fn present_over(&mut self, layout: bool) -> Task<Message> {
        let Some(was) = crate::state::get(|s| s.toggles.present.clone()) else {
            return Task::none();
        };
        crate::state::update(|s| s.toggles.present = None);
        let quiet = if self.switches.dnd == was.dnd {
            Task::none()
        } else {
            self.change(Change::Dnd)
        };
        let warm = if self.switches.night_light == was.night_light {
            Task::none()
        } else {
            self.change(Change::NightLight)
        };
        let screens = if layout {
            Task::perform(services::displays::present_end(Some(was.before)), |r| {
                crate::app::route::failed("Screens not put back after Present", r)
            })
        } else {
            Task::none()
        };
        Task::batch([quiet, warm, screens])
    }

    /// Carries out a change. The task ends when the service has done it (a panel that asked
    /// with `Action::ChangeThen` hears back then).
    pub(crate) fn change(&mut self, c: Change) -> Task<Message> {
        match c {
            Change::Wifi(on) => {
                let was = Was::Wifi(self.net.wifi_enabled);
                self.net.wifi_enabled = on;
                self.asked.wifi = Some((on, Instant::now()));
                Task::perform(
                    network::try_command(network::Command::SetWifi(on)),
                    refused(if on { "Wi-Fi not on" } else { "Wi-Fi not off" }, was),
                )
            }
            Change::Bluetooth(on) => {
                let was = Was::Bluetooth(self.bt.powered);
                self.bt.powered = on;
                self.asked.bt = Some((on, Instant::now()));
                Task::perform(
                    bluetooth::command(bluetooth::Command::SetPowered(on)),
                    refused(
                        if on {
                            "Bluetooth not on"
                        } else {
                            "Bluetooth not off"
                        },
                        was,
                    ),
                )
            }
            Change::FlipWifi => self.change(Change::Wifi(!self.net.wifi_enabled)),
            Change::FlipBluetooth => self.change(Change::Bluetooth(!self.bt.powered)),
            // Which way by the radios as they are (both off is airplane mode, whoever turned
            // them off), never by kestrel's memory: that was wrong once a radio changed
            // elsewhere (CRITIQUE A13). Its memory only says how to come back.
            Change::Airplane => {
                let on = !self.net.wifi_enabled && !self.bt.powered;
                let (wifi, bt) = if on {
                    // Off: each radio back to how it was, or both on.
                    let was = crate::state::get(|s| s.toggles.airplane);
                    crate::state::update(|s| s.toggles.airplane = None);
                    was.filter(|w| w.0 || w.1).unwrap_or((true, true))
                } else {
                    // On: remember them, then both off.
                    let was = (self.net.wifi_enabled, self.bt.powered);
                    crate::state::update(|s| s.toggles.airplane = Some(was));
                    (false, false)
                };
                // Each radio refused alone is put back alone (one may take it, the other not).
                let was = (
                    Was::Wifi(self.net.wifi_enabled),
                    Was::Bluetooth(self.bt.powered),
                );
                self.net.wifi_enabled = wifi;
                self.bt.powered = bt;
                self.asked.wifi = Some((wifi, Instant::now()));
                self.asked.bt = Some((bt, Instant::now()));
                Task::batch([
                    Task::perform(
                        network::try_command(network::Command::SetWifi(wifi)),
                        refused("Airplane mode: Wi-Fi not changed", was.0),
                    ),
                    Task::perform(
                        bluetooth::command(bluetooth::Command::SetPowered(bt)),
                        refused("Airplane mode: Bluetooth not changed", was.1),
                    ),
                ])
            }
            Change::Dnd => {
                self.switches.dnd = !self.switches.dnd;
                let on = self.switches.dnd;
                crate::state::update(|s| {
                    s.toggles.dnd = on;
                    s.toggles.dnd_until = None;
                });
                Task::none()
            }
            Change::DndFor(minutes) => {
                let until = dnd_until(minutes);
                self.switches.dnd = true;
                crate::state::update(|s| {
                    s.toggles.dnd = true;
                    s.toggles.dnd_until = until;
                });
                Task::none()
            }
            Change::NightLight => {
                self.switches.night_light = !self.switches.night_light;
                let on = self.switches.night_light;
                crate::state::update(|s| s.toggles.night_light = on);
                let k = self.config.night_light_temperature;
                Task::perform(toggles::set_night_light(on, k), move |r| {
                    Message::TintDone(
                        if on {
                            "Night light not on"
                        } else {
                            "Night light not off"
                        },
                        r,
                    )
                })
            }
            Change::NightSchedule(on) => self.change(Change::Settings(vec![config::Edit::new(
                &[],
                "night_light_schedule",
                toml_edit::value(on),
            )])),
            Change::NightTemperature(k) => self.change(Change::Settings(vec![config::Edit::new(
                &[],
                "night_light_temperature",
                toml_edit::value(i64::from(k)),
            )])),
            Change::Caffeine => {
                let on = !self.switches.caffeine;
                self.switches.caffeine = on;
                crate::state::update(|s| {
                    s.toggles.caffeine = on;
                    s.toggles.caffeine_until = None;
                });
                send_caffeine(on, !on)
            }
            Change::CaffeineFor(minutes) => {
                let until = (minutes > 0).then(|| dnd_until(minutes)).flatten();
                let was = self.switches.caffeine;
                self.switches.caffeine = true;
                crate::state::update(|s| {
                    s.toggles.caffeine = true;
                    s.toggles.caffeine_until = until;
                });
                if was {
                    Task::none()
                } else {
                    send_caffeine(true, was)
                }
            }
            Change::Profile(p) => {
                let was = Was::Profile(self.power.profile);
                self.power.profile = Some(p);
                // Chosen by hand: the user's choice from now on, kept for this source when it is left
                // (`app::power_source`), even if it is power saver.
                if crate::state::get(|s| s.power.saver_by_itself) {
                    crate::state::update(|s| s.power.saver_by_itself = false);
                }
                Task::perform(
                    power::set_profile(p),
                    refused("Power mode not changed", was),
                )
            }
            Change::GameMode => {
                self.switches.game_mode = !self.switches.game_mode;
                remember_game_mode(self.switches.game_mode);
                // Every corner square while a game runs.
                kestrel_scene::compositor::set_square(self.switches.game_mode);
                // The plain look in effect (`game_look`) or the file's again: the whole black
                // bar, square, no visualiser. Game mode drops the screen frame too, so the game
                // gets every pixel.
                let look = super::reload::apply_config(self, self.config_file.clone());
                self.bar_host.redraw_all();
                self.panel_host.redraw_all();
                let words = if self.switches.game_mode {
                    "Game mode not turned on"
                } else {
                    "Game mode not turned off"
                };
                let hypr = Task::perform(hyprland::game_mode(self.switches.game_mode), move |r| {
                    crate::app::route::failed(words, r)
                });
                // The apps' look follows (`apptheme::frosted`): solid while a game runs (the
                // compositor's blur is off, so a see-through window showed other windows'
                // text), their glass back after.
                crate::apptheme::request(crate::apptheme::Request {
                    scheme: self.scheme,
                    wallpaper: self
                        .config
                        .wallpaper
                        .as_deref()
                        .map(|p| crate::config::expand(p).to_string_lossy().into_owned()),
                    icons: self.config.look.icons.clone(),
                    themed: self.config.theme_apps,
                    // The config in effect is plainer in game mode (`game_look`: black, no frost).
                    frosted: self.config.material == crate::config::Material::Frosted,
                });
                Task::batch([hypr, look, self.apply_frame()])
            }
            // The screens first: only once they show one picture is anything else changed or
            // remembered, so a Present that fails changes nothing.
            Change::Present if !self.hypr.mirrored => {
                if self.hypr.connected < 2 {
                    return Task::done(Message::Failed(
                        "Not presenting".into(),
                        "only one display is connected".into(),
                    ));
                }
                Task::perform(services::displays::present(), |r| match r {
                    Ok(before) => Message::Change(Change::Presenting(before)),
                    Err(why) => Message::Failed("Not presenting".into(), why),
                })
            }
            // The screens back to the layout from before; the rest comes back as the copy
            // ends (`present_over`).
            Change::Present => {
                let before = crate::state::get(|s| s.toggles.present.clone()).map(|p| p.before);
                Task::perform(services::displays::present_end(before), |r| {
                    crate::app::route::failed("Still presenting", r)
                })
            }
            Change::Presenting(before) => {
                // How they were before the first ask, kept until Present ends.
                if crate::state::get(|s| s.toggles.present.is_none()) {
                    let was = crate::state::Presenting {
                        dnd: self.switches.dnd,
                        night_light: self.switches.night_light,
                        before,
                    };
                    crate::state::update(|s| s.toggles.present = Some(was));
                }
                let quiet = if self.switches.dnd {
                    Task::none()
                } else {
                    self.change(Change::Dnd)
                };
                let warm = if self.switches.night_light {
                    self.change(Change::NightLight)
                } else {
                    Task::none()
                };
                Task::batch([quiet, warm])
            }
            Change::TopUp(on) => {
                let was = Was::TopUp(self.power.top_up);
                self.power.top_up = on;
                Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || power::top_up(on))
                            .await
                            .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    refused(
                        if on {
                            "Not charging to 100%"
                        } else {
                            "The charge limit did not come back"
                        },
                        was,
                    ),
                )
            }
            Change::Warp(on) => {
                self.vpn.warp = Some(on);
                Task::perform(
                    async move { units_now("WARP not changed", vpn::set_warp(on).await).await },
                    |m| m,
                )
            }
            Change::Tailscale(on) => {
                self.vpn.tailscale = Some(on);
                // The Tailscale page follows tailscaled's own bus once it listens
                // (`vpn::tailnet`): nothing to wait for here.
                Task::perform(
                    async move {
                        units_now("Tailscale not changed", vpn::set_tailscale(on).await).await
                    },
                    |m| m,
                )
            }
            // Each sound change says on the island when PipeWire could not take it (it was
            // dropped while the sound server restarted, unsaid); what is shown comes back to
            // the truth with PipeWire's next state.
            Change::SinkVolume(v) => sound(self.set_sink_volume(v)),
            Change::SinkMute => {
                let default = self.audio.default_sink.clone();
                let mut r = Ok(());
                if let Some(d) = self.audio.sinks.iter_mut().find(|d| d.name == default) {
                    d.muted = !d.muted;
                    r = audio::command(audio::Command::SinkMute(d.name.clone(), d.muted));
                }
                sound(r)
            }
            Change::SourceVolume(v) => {
                let default = self.audio.default_source.clone();
                let mut r = Ok(());
                if let Some(d) = self.audio.sources.iter_mut().find(|d| d.name == default) {
                    d.volume = v;
                    self.level_set = Some((d.name.clone(), v, Instant::now()));
                    r = audio::command(audio::Command::SourceVolume(d.name.clone(), d.channels, v));
                }
                sound(r)
            }
            Change::SourceMute => {
                let default = self.audio.default_source.clone();
                let mut r = Ok(());
                if let Some(d) = self.audio.sources.iter_mut().find(|d| d.name == default) {
                    d.muted = !d.muted;
                    r = audio::command(audio::Command::SourceMute(d.name.clone(), d.muted));
                }
                sound(r)
            }
            Change::MicOn => {
                let names = self.audio.muted_in_use();
                let mut r = Ok(());
                for d in self.audio.sources.iter_mut() {
                    if d.muted && names.contains(&d.name) {
                        d.muted = false;
                        r = r.and(audio::command(audio::Command::SourceMute(
                            d.name.clone(),
                            false,
                        )));
                    }
                }
                sound(r)
            }
            Change::Sink(name) => {
                // Choosing an output ends any mode switch's hold: the user's choice is what shows.
                self.mode_switch = None;
                self.audio.default_sink = name.clone();
                sound(audio::command(audio::Command::DefaultSink(name)))
            }
            Change::Port(p) => {
                // As choosing an output: the user's choice ends any mode switch's hold.
                self.mode_switch = None;
                sound(audio::command(audio::Command::Port(p)))
            }
            Change::Source(name) => {
                self.audio.default_source = name.clone();
                sound(audio::command(audio::Command::DefaultSource(name)))
            }
            // Each per-app change finds its app by any stream it still has and acts on its
            // streams now: matched by the whole list drawn, a tab starting or ending a sound
            // mid-drag made the change a silent nothing.
            Change::AppVolume(ids, v) => {
                let mut r = Ok(());
                if let Some(a) = app_of(&mut self.audio.apps, &ids) {
                    a.volume = v;
                    a.muted = false;
                    let ids = a.streams.clone();
                    r = audio::command(audio::Command::AppVolume(ids.clone(), a.channels, v))
                        .and_then(|()| audio::command(audio::Command::AppMute(ids, false)));
                }
                sound(r)
            }
            Change::AppMute(ids) => {
                let mut r = Ok(());
                if let Some(a) = app_of(&mut self.audio.apps, &ids) {
                    a.muted = !a.muted;
                    r = audio::command(audio::Command::AppMute(a.streams.clone(), a.muted));
                }
                sound(r)
            }
            Change::AppTo(ids, sink) => {
                let mut r = Ok(());
                if let Some(a) = app_of(&mut self.audio.apps, &ids) {
                    a.sink = sink.clone();
                    r = audio::command(audio::Command::AppMove(a.streams.clone(), sink));
                }
                sound(r)
            }
            Change::RecVolume(ids, v) => {
                let mut r = Ok(());
                if let Some(a) = app_of(&mut self.audio.recorders, &ids) {
                    a.volume = v;
                    a.muted = false;
                    let ids = a.streams.clone();
                    r = audio::command(audio::Command::RecorderVolume(ids.clone(), a.channels, v))
                        .and_then(|()| audio::command(audio::Command::RecorderMute(ids, false)));
                }
                sound(r)
            }
            Change::RecMute(ids) => {
                let mut r = Ok(());
                if let Some(a) = app_of(&mut self.audio.recorders, &ids) {
                    a.muted = !a.muted;
                    r = audio::command(audio::Command::RecorderMute(a.streams.clone(), a.muted));
                }
                sound(r)
            }
            Change::RecTo(ids, source) => {
                let mut r = Ok(());
                if let Some(a) = app_of(&mut self.audio.recorders, &ids) {
                    a.sink = source.clone();
                    r = audio::command(audio::Command::RecorderMove(a.streams.clone(), source));
                }
                sound(r)
            }
            Change::Balance(b) => {
                let name = self.audio.default_sink.clone();
                if let Some(d) = self.audio.sinks.iter_mut().find(|d| d.name == name) {
                    d.balance = b;
                }
                sound(audio::command(audio::Command::SinkBalance(name, b)))
            }
            Change::CardMode(card, profile) => {
                if let Some(k) = self.audio.cards.iter_mut().find(|k| k.index == card) {
                    k.active = profile.clone();
                }
                self.mode_switch = Some((card, profile.clone(), Instant::now()));
                sound(audio::command(audio::Command::CardProfile(card, profile)))
            }
            Change::Brightness(v) => {
                self.brightness = Some(v);
                Task::perform(power::set_brightness(v), |r| {
                    crate::app::route::failed("Brightness not changed", r)
                })
            }
            Change::DdcBrightness(v) => match self.ddc_target() {
                Some(bus) => {
                    self.ddc_level.insert(bus, v);
                    Task::future(services::ddc::set(bus, v)).discard()
                }
                None => Task::none(),
            },
            Change::Dim(v) => {
                self.dim = v.max(toggles::MIN_GAMMA as f32 / 100.0);
                Task::perform(toggles::set_dim(v), |r| {
                    Message::TintDone("Screen not dimmed", r)
                })
            }
            // Written and read back by the disk writer, in order (a slider's steps land as
            // they were made); applied when the read is in. A change that could not be written
            // is said (a broken config.toml made every switch snap back with no word: QA
            // 2026-12-05). The job is queued here, before the read, so the read sees it.
            Change::Settings(edits) => {
                let (tx, rx) = tokio::sync::oneshot::channel();
                crate::disk::write(move || {
                    let r: Result<(), String> = edits.into_iter().try_for_each(|e| e.write());
                    let _ = tx.send(r);
                });
                let written = Task::perform(rx, |r| match r {
                    Ok(Ok(())) => Message::Batch(Vec::new()),
                    Ok(Err(why)) => Message::Failed("Setting not saved".into(), why),
                    Err(_) => Message::Failed(
                        "Setting not saved".into(),
                        "the disk writer stopped before writing it".into(),
                    ),
                });
                Task::batch([written, self.read_config(ConfigFrom::Settings)])
            }
            Change::Join(ssid, cmd) => {
                self.connecting = Some(panels::cx::Connecting::new(ssid.clone(), true));
                self.net_error = None;
                Task::perform(network::try_command(cmd), move |r| {
                    Message::NetDone(ssid.clone(), r)
                })
            }
            Change::Disconnect => {
                if let Some(ssid) = self.net.ssid.clone() {
                    self.connecting = Some(panels::cx::Connecting::new(ssid, false));
                }
                Task::future(network::command(network::Command::Disconnect)).discard()
            }
            Change::ForgetNetwork(ssid) => {
                Task::future(network::command(network::Command::Forget(ssid))).discard()
            }
            Change::AutoJoin(ssid, on) => {
                if let Some(k) = self.net.saved.iter_mut().find(|k| k.ssid == ssid) {
                    k.auto = on;
                }
                Task::future(network::command(network::Command::AutoJoin(ssid, on))).discard()
            }
            Change::Device { path, connect } => {
                self.connecting = Some(panels::cx::Connecting::new(path.clone(), connect));
                self.device_error = None;
                let cmd = if connect {
                    bluetooth::Command::Connect(path.clone())
                } else {
                    bluetooth::Command::Disconnect(path.clone())
                };
                Task::perform(bluetooth::command(cmd), move |r| {
                    Message::DeviceDone(path.clone(), r)
                })
            }
            Change::Pair(path) => {
                if self.pairing.is_some() {
                    return Task::none();
                }
                self.pairing = Some(path.clone());
                self.device_error = None;
                Task::perform(
                    bluetooth::command(bluetooth::Command::Pair(path.clone())),
                    move |r| Message::DeviceDone(path.clone(), r),
                )
            }
            Change::ForgetDevice(path) => Task::perform(
                bluetooth::command(bluetooth::Command::Forget(path.clone())),
                move |r| Message::DeviceDone(path.clone(), r),
            ),
        }
    }

    /// The output's volume set to `v`, heard again if it was muted: shown as asked at once,
    /// and standing over the sound server's older readings until it has caught up
    /// (`App::level_set`), so the next step (a held key's, a drag's) goes on from it. The one
    /// way the output's level is set: the Desk's and Settings' sliders, the keys, the wheel.
    pub(crate) fn set_sink_volume(&mut self, v: f32) -> Result<(), String> {
        let default = self.audio.default_sink.clone();
        let Some(d) = self.audio.sinks.iter_mut().find(|d| d.name == default) else {
            return Ok(());
        };
        let was_muted = d.muted;
        d.volume = v;
        d.muted = false;
        self.level_set = Some((d.name.clone(), v, Instant::now()));
        audio::command(audio::Command::SinkVolume(d.name.clone(), d.channels, v))?;
        if was_muted {
            audio::command(audio::Command::SinkMute(d.name.clone(), false))?;
        }
        Ok(())
    }

    /// A join ended: no more "Connecting…", and why it failed (shown under its name).
    pub(crate) fn net_done(&mut self, ssid: String, r: Result<(), String>) -> Task<Message> {
        if self.connecting.as_ref().is_some_and(|c| c.is(&ssid)) {
            self.connecting = None;
        }
        // Joined from a QR code's card, gone by now: the island says why it failed (joined, the
        // bar's network says so).
        if self.qr_join.as_deref() == Some(ssid.as_str()) {
            self.qr_join = None;
            if let Err(e) = &r
                && e != "Cancelled"
            {
                self.say(Said::Reply {
                    icon: Icon::WifiOff,
                    title: format!("Couldn't join {ssid}"),
                    sub: e.clone(),
                });
            }
        }
        self.net_error = match r {
            // Cancelling the password prompt is not an error to show.
            Err(e) if e != "Cancelled" => Some((ssid, e)),
            _ => None,
        };
        Task::none()
    }

    /// A Bluetooth action ended (connect, disconnect, pair, forget): the device and how.
    pub(crate) fn device_done(&mut self, path: String, r: Result<(), String>) -> Task<Message> {
        if self.pairing.as_deref() == Some(path.as_str()) {
            self.pairing = None;
        }
        match r {
            Ok(()) => {
                if self.device_error.as_ref().is_some_and(|(p, _)| *p == path) {
                    self.device_error = None;
                }
            }
            Err(why) => {
                if self.connecting.as_ref().is_some_and(|c| c.is(&path)) {
                    self.connecting = None;
                }
                self.device_error = Some((path, why));
            }
        }
        Task::none()
    }
}

/// Caffeine sent to `kestrel idle`, the only thing that holds it. A failure (it is not running,
/// or did not answer) is said on the island and the switch shows `was` again.
pub(crate) fn send_caffeine(on: bool, was: bool) -> Task<Message> {
    use futures::StreamExt;
    Task::stream(
        futures::stream::once(toggles::set_caffeine(on)).flat_map(move |r| {
            futures::stream::iter(match r {
                Ok(()) => Vec::new(),
                Err(why) => vec![
                    Message::CaffeineHeld(Some(was)),
                    Message::Failed("Caffeine not changed".into(), why),
                ],
            })
        }),
    )
}

/// When Do not disturb for `minutes` ends (seconds since 1970): 0 is never, u64::MAX the next
/// 7:00.
pub(crate) fn dnd_until(minutes: u64) -> Option<u64> {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    match minutes {
        0 => None,
        // Until 7:00 tomorrow (or today, before 7).
        u64::MAX => {
            let local = chrono::Local::now();
            let mut day = local.date_naive();
            if local.time() >= chrono::NaiveTime::from_hms_opt(7, 0, 0).unwrap_or_default() {
                day = day.succ_opt().unwrap_or(day);
            }
            day.and_hms_opt(7, 0, 0)
                .and_then(|t| t.and_local_timezone(chrono::Local).single())
                .map(|t| t.timestamp().max(0) as u64)
        }
        m => Some(now + m * 60),
    }
}

/// A sound change PipeWire could not take, said on the island.
pub(crate) fn sound(r: Result<(), String>) -> Task<Message> {
    match r {
        Ok(()) => Task::none(),
        Err(why) => Task::done(Message::Failed("Sound not changed".into(), why)),
    }
}

/// The app (or recorder) one of whose streams is among `ids`: the streams a row was drawn with.
fn app_of<'a>(apps: &'a mut [audio::App], ids: &[u32]) -> Option<&'a mut audio::App> {
    apps.iter_mut()
        .find(|a| a.streams.iter().any(|s| ids.contains(s)))
}

/// What was shown before a change the system may refuse (`Message::Refused`).
#[derive(Clone, Debug)]
pub enum Was {
    Wifi(bool),
    Bluetooth(bool),
    Profile(Option<power::Profile>),
    TopUp(bool),
}

/// A change's answer: nothing when done, else `Message::Refused` with what to put back.
fn refused(what: &'static str, was: Was) -> impl FnOnce(Result<(), String>) -> Message {
    move |r| match r {
        Ok(()) => Message::Batch(Vec::new()),
        Err(why) => Message::Refused(was, what.into(), why),
    }
}

/// How long a radio switched here holds against its service's reports (`Asked`).
const ASKED_HOLD: Duration = Duration::from_secs(5);

/// The radios switched here and not yet reported so by their services: Wi-Fi's and Bluetooth's
/// switches are shown as asked at once, and the reports their services send on the way (BlueZ
/// says each device disconnecting while the adapter is still powered, NetworkManager its
/// devices going down) carry the old value: each was taken as the truth, so the switch flicked
/// back and forth and the Desk was drawn anew each time (the user's report 2026-12-19). What was asked
/// stands until a report says it, the change is refused (`App::put_back`), or `ASKED_HOLD`
/// passes, as GNOME's quick settings and macOS's Control Center hold a switch.
#[derive(Default)]
pub(crate) struct Asked {
    pub wifi: Option<(bool, Instant)>,
    pub bt: Option<(bool, Instant)>,
}

/// A service's report of a radio (`now`) against what was asked of it: the ask kept over an
/// older report, let go once a report agrees or it is old.
pub(crate) fn hold(asked: &mut Option<(bool, Instant)>, now: &mut bool) {
    if let Some((want, at)) = *asked {
        if *now == want || at.elapsed() > ASKED_HOLD {
            *asked = None;
        } else {
            *now = want;
        }
    }
}

/// WARP's or Tailscale's switch refused: the units read again from systemd (a start can fail
/// after the service came up, at WARP's connect, so the switch before it is not the truth),
/// and why it failed, said.
async fn units_now(what: &'static str, r: Result<(), String>) -> Message {
    let Err(why) = r else {
        return Message::Batch(Vec::new());
    };
    let failed = Message::Failed(what.into(), why);
    match vpn::now().await {
        Ok(s) => Message::Batch(vec![Message::Vpn(s), failed]),
        Err(_) => failed,
    }
}

impl App {
    /// A refused change's state put back, where nothing has said otherwise since.
    pub(crate) fn put_back(&mut self, u: Was) {
        match u {
            Was::Wifi(was) => {
                self.asked.wifi = None;
                self.net.wifi_enabled = was;
            }
            Was::Bluetooth(was) => {
                self.asked.bt = None;
                self.bt.powered = was;
            }
            Was::Profile(was) => self.power.profile = was,
            Was::TopUp(was) => self.power.top_up = was,
        }
    }
}
