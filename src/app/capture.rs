//! Screenshots and recordings, kestrel's own: the screen read through wlr-screencopy
//! (`services::screenshot`), the picture copied through kestrel's clipboard and saved in
//! Pictures/Screenshots; recordings by wf-recorder (the encoder) started with exact arguments.
//! No shell pipeline, no grim, jq, hyprctl, pactl or xdg-user-dir.
//!
//! `kestrel screenshot screen|region|window [copy]` (the screen with the focus, or a part of it
//! chosen over the live screen: `panels::picker`; `copy`: to the clipboard only, else saved
//! too), `kestrel record screen|region|window [sound|mic]` (the computer's sound or the
//! microphone; again to stop), `kestrel pick colour` (a colour off the live screen, copied
//! as hex: `panels::picker::colour`), `kestrel pick text` (the text in a part of the screen,
//! read by `services::ocr` and copied), `kestrel pick qr` (the QR code in a part of the screen,
//! read by `services::qr` and copied, with Open for a link and Join for a Wi-Fi network). Apps' screenshots and colours through the portal
//! (`services::screenshot_portal`) use the same picker and loupe (`screenshot_asked`). The
//! capture strip's scrolling capture and the screenshot card's Pin float over the screen
//! (`app::floating`); its Send to agent opens Command with the file or the copied text, a row
//! for each agent's pane (`herdr::paste`, never submitted).

#![deny(clippy::disallowed_methods)]

use super::*;
use crate::api::Area;
use crate::panels::picker::{self, Mode, Purpose};
use crate::services::screenshot_portal::{self as shots, Answer};
use std::path::PathBuf;

/// A screenshot taken: its PNG, where it was saved (if it was), its card's preview, made off
/// the UI thread with it, and the region of a screen it shows (a pin of it opens there).
#[derive(Clone, Debug)]
pub(crate) struct Taken {
    pub png: Vec<u8>,
    pub saved: Option<PathBuf>,
    pub preview: Option<crate::ui::Picture>,
    pub place: Option<(String, picker::Area)>,
}

/// Where a colour is to be picked: the screen with the focus, and where the pointer is on it
/// (logical pixels), if Hyprland said.
pub(crate) struct PickAt {
    monitor: String,
    pointer: Option<(f32, f32)>,
    /// The screenshot portal's question the colour answers, if an app asked.
    portal: Option<u64>,
}

impl std::fmt::Debug for PickAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickAt")
            .field("pointer", &self.pointer)
            .field("portal", &self.portal)
            .finish_non_exhaustive()
    }
}

/// The card's preview width, in pixels (drawn at about half), and its tallest: 4:3.
const PREVIEW_W: u32 = 600;
const PREVIEW_MAX_H: u32 = PREVIEW_W * 3 / 4;

/// `rgba` (opaque, `w` × `h`) shrunk for the island's card: the one picture of it (the pill
/// shows its icon, so the card never shows the screenshot twice). A picture taller than 4:3 (a
/// scrolling capture is many screens tall; a narrow region) is fitted whole into that box,
/// centred on clear: the card is drawn as wide as itself, and a tall preview made it taller than
/// the screen. Never cut.
pub(super) fn preview(rgba: &[u8], w: u32, h: u32) -> Option<crate::ui::Picture> {
    let img = image::ImageBuffer::<image::Rgba<u8>, &[u8]>::from_raw(w, h, rgba)?;
    let (w, h) = (u64::from(w.max(1)), u64::from(h.max(1)));
    if h * u64::from(PREVIEW_W) <= w * u64::from(PREVIEW_MAX_H) {
        let t = image::imageops::thumbnail(
            &img,
            PREVIEW_W,
            (u64::from(PREVIEW_W) * h / w).max(1) as u32,
        );
        return crate::ui::picture_rgba(t.width(), t.height(), t.into_raw());
    }
    let tw = (u64::from(PREVIEW_MAX_H) * w / h).max(1) as u32;
    let t = image::imageops::thumbnail(&img, tw, PREVIEW_MAX_H);
    let mut boxed = image::RgbaImage::new(PREVIEW_W, PREVIEW_MAX_H);
    image::imageops::overlay(
        &mut boxed,
        &t,
        i64::from((PREVIEW_W - tw.min(PREVIEW_W)) / 2),
        0,
    );
    crate::ui::picture_rgba(PREVIEW_W, PREVIEW_MAX_H, boxed.into_raw())
}

/// A scrolling capture's picture, joined: saved and copied as every screenshot is, its card
/// with it (`shot_taken`). Encoded off the UI thread (it can be tens of megabytes).
pub(super) fn saved_shot(shot: Arc<services::screenshot::Shot>) -> Task<Message> {
    Task::perform(
        async move {
            tokio::task::spawn_blocking(move || {
                let (png, saved) = save(&shot, false)?;
                Ok(Taken {
                    png,
                    saved,
                    preview: preview(&shot.rgba, shot.width, shot.height),
                    place: None,
                })
            })
            .await
            .unwrap_or_else(|e| Err(e.to_string()))
        },
        Message::Shot,
    )
}

impl App {
    /// A message of capture's: the strip's own go to its panel (`panels::capture::update`);
    /// the scrolling capture, the pins and Send to agent are the app's (surfaces, threads,
    /// files).
    pub(crate) fn capture_message(&mut self, m: crate::panels::capture::Message) -> Task<Message> {
        use crate::panels::capture::Message as M;
        match m {
            M::ScrollPick => self.pick(Mode::Region, Purpose::Scroll, Area::Region),
            M::ScrollStart(monitor, area, screen) => self.scroll_start(monitor, area, screen),
            M::Scrolled(n, s) => self.scrolled(n, s),
            M::ScrollSave => self.scroll_save(),
            M::ScrollCancel => self.scroll_cancel(),
            M::Pin(file) => self.pin_file(file),
            M::Pinned(r) => self.pinned(r),
            M::Unpin(n) => self.unpin(n),
            M::PassThrough(n) => self.pass_through(n),
            // The text the card carries, to Command, where each agent's pane is a row (its
            // press is checked again there: `command::update`). Nothing goes to an agent
            // while the session is locked or the screen is shared.
            M::Send(text) => match self.agents_refused() {
                Some(why) => Task::done(Message::Failed("Not sent".into(), why.into())),
                None => Task::done(Message::Selected(Ok(text.to_string()), None)),
            },
            M::More(note) => {
                let st = &mut self.panels.capture;
                st.more = (st.more != Some(note)).then_some(note);
                self.touched = Touched::PANELS;
                Task::none()
            }
            m => {
                let a = crate::panels::capture::update(&mut self.panels.capture, m);
                crate::app::route::perform(self, a, |m| {
                    Message::Panel(crate::panels::Message::Capture(m))
                })
            }
        }
    }

    /// A picture of the focused screen: copied, and saved unless `copy_only`. Taken off the
    /// UI thread; announced by the clipboard's own path (`copied`) as a screenshot.
    pub(crate) fn screenshot(&mut self, area: Area, copy_only: bool) -> Task<Message> {
        let purpose = Purpose::Shot { copy_only };
        match area {
            Area::Screen => {}
            Area::Region => return self.pick(Mode::Region, purpose, area),
            Area::Window => return self.pick(Mode::Window, purpose, area),
        }
        let monitor = self.hypr.focused_monitor.clone();
        let private = self.private_in_shot();
        Task::perform(
            shoot(private, monitor, move |shot| take(&shot, copy_only)),
            Message::Shot,
        )
    }

    /// Whether the user's own screenshot shows the private layer (Command, the prompts) as the user sees it:
    /// only while nothing else sees the screen (not locked, shared, recorded or mirrored:
    /// `agents_refused`'s signs), since its exclusion is lifted for every capture while the
    /// picture is taken (`hyprland::private_shown_while`).
    fn private_in_shot(&self) -> bool {
        self.agents_refused().is_none()
    }

    /// A screenshot taken: copied to the clipboard, where kestrel's own copy is announced once
    /// (`copied`, which knows it is this screenshot and where it was saved).
    pub(crate) fn shot_taken(&mut self, r: Result<Taken, String>) -> Task<Message> {
        match r {
            Ok(t) => {
                // A region saved: a pin of its file opens over it (`App::pinned`).
                if let (Some(path), Some((monitor, area))) = (&t.saved, t.place) {
                    self.floating.last_shot = Some((path.clone(), monitor, area));
                }
                self.shot = Some((Instant::now(), t.saved, t.preview));
                // A new card opens with its More put away.
                self.panels.capture.more = None;
                Task::future(services::clipboard::copy(&["image/png"], t.png)).discard()
            }
            Err(e) => {
                log::warn!("screenshot: {e}");
                self.say(Said::Reply {
                    icon: Icon::Camera,
                    title: "No screenshot".into(),
                    sub: e,
                });
                Task::none()
            }
        }
    }

    /// Starts a recording of the focused screen, or stops the one running, with the sound
    /// asked for.
    pub(crate) fn record(
        &mut self,
        area: Area,
        sound: crate::panels::capture::Sound,
    ) -> Task<Message> {
        use crate::panels::capture::Sound;
        if self.hypr.recording_pid.is_some() {
            return Task::done(Message::StopRecording);
        }
        // The default output's monitor (what the computer plays), the default microphone, or
        // the two mixed in a source made for it. A sound asked for that can't be had starts
        // no recording, said why: a recording without it found out only afterwards (it went
        // on silent, or with the computer's sound alone: QA 2026-12-05).
        let none = |why: &str| Task::done(Message::Failed("Not recording".into(), why.to_string()));
        let audio = match sound {
            Sound::Computer if self.audio.default_sink.is_empty() => {
                return none("the sound server names no output to record");
            }
            Sound::Computer => Some(format!("{}.monitor", self.audio.default_sink)),
            Sound::Microphone if self.audio.default_source.is_empty() => {
                return none("the sound server names no microphone");
            }
            Sound::Microphone => Some(self.audio.default_source.clone()),
            Sound::Both => {
                return Task::perform(services::audio::mix_for_recording(), move |r| match r {
                    Ok(source) => Message::RecordWith(area, Some(source)),
                    Err(e) => Message::Failed(
                        "Not recording".into(),
                        format!("the computer's sound and the microphone could not be mixed: {e}"),
                    ),
                });
            }
            Sound::None => None,
        };
        self.record_with(area, audio)
    }

    /// `record` once its sound source is known.
    pub(crate) fn record_with(&mut self, area: Area, audio: Option<String>) -> Task<Message> {
        let purpose = Purpose::Record { audio };
        match area {
            Area::Screen => {}
            Area::Region => return self.pick(Mode::Region, purpose, area),
            Area::Window => return self.pick(Mode::Window, purpose, area),
        }
        let Purpose::Record { audio } = purpose else {
            return Task::none();
        };
        match recording(&["-o", &self.hypr.focused_monitor], audio.as_deref()) {
            Ok(cmd) => Task::done(Message::Dispatch(services::compositor::Action::Exec(cmd))),
            Err(why) => Task::done(Message::Failed("Not recording".into(), why)),
        }
    }

    /// A part of the focused screen to be chosen: the windows' places are read again and the
    /// picker opens over the live screen (`picked`). An open panel goes first, so it is not in
    /// the picture: asked again once Hyprland shows it gone. `area` is what the command asked
    /// for, for asking again.
    fn pick(&mut self, mode: Mode, purpose: Purpose, area: Area) -> Task<Message> {
        let open = self.panel.as_ref().filter(|p| p.open).map(|p| p.kind);
        match open {
            // Asked again while choosing: the choice under way stays.
            Some(PanelKind::Picker) => return Task::none(),
            // A screenshot is chosen on a still of the screen taken at the key press, so a
            // tooltip, a menu, a hover or a video's frame is in it as it was (Windows' Snipping
            // Tool, GNOME's screenshot UI and Omarchy freeze it so; before, only over a panel).
            // Over one of kestrel's panels the panel is in it as the user sees it (Command too:
            // `private_in_shot`), the picker taking its place. A recording is live: a panel
            // goes first.
            _ if matches!(purpose, Purpose::Shot { .. }) => {
                let monitor = self.hypr.focused_monitor.clone();
                let shown = self.private_in_shot();
                // A private panel in the picture makes the picker private too.
                let private = open.is_some() && shown && self.panel_private();
                return Task::perform(
                    async move {
                        let shot = shoot(shown, monitor.clone(), Ok);
                        let (shot, hypr) = tokio::join!(shot, services::hyprland::snapshot());
                        // A screen that could not be taken opens no picker: it worked on the
                        // live screen instead, without the panel the user wanted in the shot (QA
                        // 2026-12-05).
                        let frozen = shot?;
                        Ok(picker::Ready {
                            mode,
                            purpose,
                            hypr,
                            monitor,
                            frozen: Some(frozen),
                            private,
                        })
                    },
                    |r: Result<picker::Ready, String>| match r {
                        Ok(r) => Message::Picked(std::sync::Arc::new(r)),
                        Err(why) => Message::Failed("No screenshot".into(), why),
                    },
                );
            }
            Some(_) => {
                use crate::api::{Command, Pick};
                use crate::panels::capture::Sound;
                // The same ask again, once the panel is gone.
                let again = match &purpose {
                    Purpose::Text => Some(Message::Command(Command::Pick(Pick::Text))),
                    Purpose::Qr => Some(Message::Command(Command::Pick(Pick::Qr))),
                    Purpose::Record { audio } => Some(Message::Command(Command::Record {
                        area,
                        sound: match audio {
                            None => Sound::None,
                            Some(a) if *a == self.audio.default_source => Sound::Microphone,
                            Some(_) => Sound::Computer,
                        },
                    })),
                    Purpose::Scroll => Some(Message::Panel(crate::panels::Message::Capture(
                        crate::panels::capture::Message::ScrollPick,
                    ))),
                    // A screenshot is taken with the panel on it (above); the portals' questions
                    // close any panel before they are asked here (`screenshot_asked`).
                    Purpose::Shot { .. } | Purpose::Share { .. } | Purpose::Portal { .. } => None,
                };
                if let Some(m) = again {
                    return crate::app::route::close_then(self, m);
                }
            }
            None => {}
        }
        let monitor = self.hypr.focused_monitor.clone();
        Task::perform(
            async move {
                picker::Ready {
                    mode,
                    purpose,
                    hypr: services::hyprland::snapshot().await,
                    monitor,
                    frozen: None,
                    private: false,
                }
            },
            |r| Message::Picked(std::sync::Arc::new(r)),
        )
    }

    /// An app asks through the screenshot portal (`services::screenshot_portal`): the whole
    /// focused screen at once, a part of it chosen in the picker, or a colour off it with the
    /// loupe. An open panel goes first, so it is not in the picture (asked again once Hyprland
    /// shows it gone); a choice already under way keeps the screen and the app hears
    /// "cancelled". Taken back by the app, the picker open for it goes.
    pub(crate) fn screenshot_asked(&mut self, e: shots::Event) -> Task<Message> {
        let ask = match e {
            shots::Event::Gone(id) if self.panels.picker.asked() == Some(id) => {
                return self.close();
            }
            shots::Event::Gone(_) => return Task::none(),
            // Taken back while it waited behind a closing panel: nothing to do.
            shots::Event::Ask(a) if !shots::waiting(a.id) => return Task::none(),
            shots::Event::Ask(a) => a,
        };
        match self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            Some(PanelKind::Picker) => {
                shots::answer(ask.id, Answer::Cancel);
                return Task::none();
            }
            Some(_) => {
                return crate::app::route::close_then(
                    self,
                    Message::ScreenshotAsk(shots::Event::Ask(ask)),
                );
            }
            None => {}
        }
        match ask.want {
            shots::Want::Screen => {
                let monitor = self.hypr.focused_monitor.clone();
                Task::future(for_app(ask.id, monitor, None)).discard()
            }
            shots::Want::Area => {
                self.pick(Mode::Region, Purpose::Portal { id: ask.id }, Area::Region)
            }
            shots::Want::Colour => self.pick_colour_for(Some(ask.id)),
        }
    }

    /// The screen-share portal asks what to share (`kestrel-share-picker`, question `id`):
    /// a picture of the focused screen and of every window it lists is taken (off the UI
    /// thread, the windows all at once, about a frame), then the dialog opens whole with them
    /// (`share_ready`). `ask` is the portal's lists as JSON: `windows`
    /// (`<handle>[HC>]<class>[HT>]<title>[HE>]<address>[HA>]`…), `allow_token`.
    pub(crate) fn share_pick(&mut self, id: u64, ask: &str) -> Task<Message> {
        use crate::panels::share::{THUMB_H, THUMB_W};
        let ask: serde_json::Value = serde_json::from_str(ask).unwrap_or_default();
        let list = ask["windows"].as_str().unwrap_or_default().to_string();
        let token = ask["allow_token"].as_bool().unwrap_or(false);
        // The portal's windows, with the place Hyprland knows each by (its address).
        let listed: Vec<(u32, String, String, u64)> = list
            .split("[HA>]")
            .filter_map(|e| {
                let (handle, rest) = e.split_once("[HC>]")?;
                let (class, rest) = rest.split_once("[HT>]")?;
                let (title, address) = rest.rsplit_once("[HE>]")?;
                Some((
                    handle.trim().parse().ok()?,
                    class.to_string(),
                    title.to_string(),
                    address.trim().parse().ok()?,
                ))
            })
            .collect();
        // Each window's picture fitted into the card's room, drawn at half its pixels.
        let jobs: Vec<services::previews::Job> = listed
            .iter()
            .filter_map(|(_, _, _, address)| {
                let w = self.hypr.windows.iter().find(|w| {
                    u64::from_str_radix(w.address.trim_start_matches("0x"), 16).ok()
                        == Some(*address)
                })?;
                let k = (THUMB_W / w.w.max(1.0)).min(THUMB_H / w.h.max(1.0));
                Some(services::previews::Job {
                    address: w.address.clone(),
                    targets: vec![services::previews::Target {
                        width: (2.0 * w.w * k).round().max(2.0) as u32,
                        height: (2.0 * w.h * k).round().max(2.0) as u32,
                        radius: (2.0 * crate::panels::share::picture_radius()).round() as u32,
                    }],
                })
            })
            .collect();
        let monitor = self.hypr.focused_monitor.clone();
        let close = if self.panel.as_ref().is_some_and(|p| p.open) {
            self.close()
        } else {
            Task::none()
        };
        let classes: Vec<String> = listed.iter().map(|(_, c, _, _)| c.clone()).collect();
        let ask = Task::perform(
            async move {
                let name = monitor.clone();
                let screen = tokio::task::spawn_blocking(move || {
                    let shot = services::screenshot::output(&name).ok()?;
                    let img = image::RgbaImage::from_raw(shot.width, shot.height, shot.rgba)?;
                    let k =
                        (2.0 * THUMB_W / shot.width as f32).min(2.0 * THUMB_H / shot.height as f32);
                    let t = image::imageops::thumbnail(
                        &img,
                        (shot.width as f32 * k).round() as u32,
                        (shot.height as f32 * k).round() as u32,
                    );
                    crate::ui::picture_rgba(t.width(), t.height(), t.into_raw())
                });
                let icons = tokio::task::spawn_blocking(move || {
                    for c in classes {
                        crate::ui::core::warm_app_icon(&c, tok::ICON);
                    }
                });
                let frames =
                    services::previews::snapshot(jobs, std::time::Duration::from_millis(150));
                let (screen, frames, _) = tokio::join!(screen, frames, icons);
                let screen = screen.ok().flatten();
                (screen, frames)
            },
            move |(screen, frames)| {
                Message::ShareReady(std::sync::Arc::new(std::sync::Mutex::new(Some((
                    id,
                    token,
                    screen,
                    frames,
                    listed.clone(),
                )))))
            },
        );
        Task::batch([close, ask])
    }

    /// A script asks to choose one of its lines (`kestrel dmenu`): the launcher opens with
    /// them; the line chosen, or nothing, is its answer (`ipc::answer`).
    pub(crate) fn dmenu(&mut self, id: u64, ask: &str) -> Task<Message> {
        let ask: serde_json::Value = serde_json::from_str(ask).unwrap_or_default();
        let lines: Vec<String> = ask["lines"]
            .as_array()
            .map(|a| {
                a.iter()
                    .filter_map(|l| l.as_str().map(String::from))
                    .collect()
            })
            .unwrap_or_default();
        let prompt = ask["prompt"].as_str().unwrap_or_default().to_string();
        // Whatever was open goes (a launcher already asking answers "cancelled").
        let close = if self.panel.as_ref().is_some_and(|p| p.open) {
            self.close()
        } else {
            Task::none()
        };
        // No focused screen: the script hears "nothing chosen" at once, and the user hears why.
        let (out, w) = match self.focused() {
            Ok(o) => (o.id, o.size.width),
            Err(why) => {
                crate::ipc::answer(id, String::new());
                let said = Task::done(Message::Failed("Menu not shown".into(), why));
                return Task::batch([close, said]);
            }
        };
        let mid = Rectangle {
            x: w / 2.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        let open = self.open_panel(PanelKind::Command, out, mid);
        // After the launcher's own opening reset its query and selection.
        self.panels.command.dmenu = Some((id, lines, prompt));
        Task::batch([close, open])
    }

    /// The pictures are in: the dialog opens, centred under the bar of the focused screen.
    pub(crate) fn share_ready(&mut self, r: crate::app::ShareReady) -> Task<Message> {
        let Some((id, token, screen, frames, listed)) = r
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take()
        else {
            return Task::none();
        };
        let monitor = self.hypr.focused_monitor.clone();
        // No focused screen: the app asking hears "cancelled" at once (it waited for the
        // portal's timeout, with the question left set: QA 2026-12-05), and the user hears why.
        let (out, w) = match self.focused() {
            Ok(o) => (o.id, o.size.width),
            Err(why) => {
                crate::ipc::answer(id, String::new());
                return Task::done(Message::Failed("Screen not shared".into(), why));
            }
        };
        let windows = listed
            .into_iter()
            .map(|(handle, class, title, address)| {
                let picture = self
                    .hypr
                    .windows
                    .iter()
                    .find(|w| {
                        u64::from_str_radix(w.address.trim_start_matches("0x"), 16).ok()
                            == Some(address)
                    })
                    .and_then(|w| frames.iter().find(|f| f.address == w.address))
                    .and_then(|f| crate::ui::picture_rgba(f.width, f.height, f.rgba.clone()));
                crate::panels::share::Win {
                    handle,
                    class,
                    title,
                    picture,
                }
            })
            .collect();
        self.panels.share.asking = Some(crate::panels::share::Asking {
            id,
            token,
            monitor: monitor.clone(),
            screen,
            windows,
        });
        let mid = Rectangle {
            x: w / 2.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        self.open_panel(PanelKind::Share, out, mid)
    }

    /// Part of the screen to share: drawn over the live screen, as a screenshot's region; the
    /// portal's question `id` is answered when it is drawn (`picker_input`).
    pub(crate) fn share_region(&mut self, id: u64, token: bool, monitor: String) -> Task<Message> {
        let purpose = Purpose::Share {
            id,
            windows: Vec::new(),
            token,
        };
        Task::perform(
            async move {
                picker::Ready {
                    mode: Mode::Region,
                    purpose,
                    hypr: services::hyprland::snapshot().await,
                    monitor,
                    frozen: None,
                    private: false,
                }
            },
            |r| Message::Picked(std::sync::Arc::new(r)),
        )
    }

    /// The windows are read: the picker opens, covering that screen.
    pub(crate) fn picked(&mut self, r: std::sync::Arc<picker::Ready>) -> Task<Message> {
        // An app's question taken back while the windows were read: no picker for it.
        if let Purpose::Portal { id } = r.purpose
            && !shots::waiting(id)
        {
            return Task::none();
        }
        let Some(o) = self.outputs.iter().find(|o| o.name == r.monitor) else {
            log::warn!("picker: no output {}", r.monitor);
            not_opened(&r.purpose);
            return Task::none();
        };
        let (id, screen) = (o.id, (o.size.width, o.size.height));
        let mut r = match std::sync::Arc::try_unwrap(r) {
            Ok(r) => r,
            Err(r) => {
                log::warn!("picker: its windows were shared elsewhere");
                not_opened(&r.purpose);
                return Task::none();
            }
        };
        cancel_replaced(&self.panels.picker);
        // The picture is opaque, so it is already premultiplied: moved, not copied.
        let frozen = r
            .frozen
            .take()
            .and_then(|s| crate::ui::picture_rgba(s.width, s.height, s.rgba));
        let mut p = picker::Picking::new(r, screen);
        p.frozen = frozen;
        p.last = self.panels.picker.last_of(&p.monitor);
        self.panels.picker.choosing = Some(picker::Choosing::Area(p));
        self.open_panel(PanelKind::Picker, id, Rectangle::default())
    }

    /// `kestrel pick colour`: the picker opens over the focused screen, live, with the loupe
    /// where the pointer is (`pick_at`). An open panel goes first, so it is not under the loupe:
    /// asked again once Hyprland shows it gone.
    pub(crate) fn pick_colour(&mut self) -> Task<Message> {
        self.pick_colour_for(None)
    }

    /// The colour picker, for `kestrel pick colour` (copied) or for the screenshot portal's
    /// question `portal` (answered to the app).
    fn pick_colour_for(&mut self, portal: Option<u64>) -> Task<Message> {
        match self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            // Asked again while picking: the pick under way stays.
            Some(PanelKind::Picker) => return Task::none(),
            Some(_) => {
                return crate::app::route::close_then(
                    self,
                    Message::Command(crate::api::Command::Pick(crate::api::Pick::Colour)),
                );
            }
            None => {}
        }
        let monitor = self.hypr.focused_monitor.clone();
        let origin = self
            .hypr
            .origins
            .iter()
            .find(|(n, _)| *n == monitor)
            .map_or((0.0, 0.0), |(_, o)| *o);
        Task::perform(
            async move {
                let pointer = services::hyprland::cursor().await;
                PickAt {
                    monitor,
                    pointer: pointer.map(|(x, y)| (x - origin.0, y - origin.1)),
                    portal,
                }
            },
            |f| Message::PickAt(std::sync::Arc::new(f)),
        )
    }

    /// Where the pointer is is known: the colour picker opens, covering that screen.
    pub(crate) fn pick_at(&mut self, f: std::sync::Arc<PickAt>) -> Task<Message> {
        if f.portal.is_some_and(|id| !shots::waiting(id)) {
            return Task::none();
        }
        let Some(o) = self.outputs.iter().find(|o| o.name == f.monitor) else {
            log::warn!("pick colour: no output {}", f.monitor);
            if let Some(id) = f.portal {
                shots::answer(id, Answer::Failed);
            }
            return Task::none();
        };
        let (id, screen) = (o.id, (o.size.width, o.size.height));
        cancel_replaced(&self.panels.picker);
        let mut sampling = picker::colour::Sampling::new(screen, f.monitor.clone(), f.pointer);
        sampling.portal = f.portal;
        self.panels.picker.choosing = Some(picker::Choosing::Colour(sampling));
        self.open_panel(PanelKind::Picker, id, Rectangle::default())
    }

    /// `kestrel pick text`: a part of the focused screen to be chosen over the live screen, its
    /// text then read and copied (PowerToys' Text Extractor).
    pub(crate) fn pick_text(&mut self) -> Task<Message> {
        self.pick(Mode::Region, Purpose::Text, Area::Region)
    }

    /// `kestrel pick qr`: a part of the focused screen to be chosen over the live screen, the QR
    /// code in it then read and copied (KDE Spectacle's and Omarchy's QR scan).
    pub(crate) fn pick_qr(&mut self) -> Task<Message> {
        self.pick(Mode::Region, Purpose::Qr, Area::Region)
    }

    /// The part chosen for its text or its QR code (`qr`), the picker gone from the screen:
    /// taken and read off the UI thread (`services::ocr`, `services::qr`).
    pub(crate) fn read_area(
        &mut self,
        monitor: String,
        area: picker::Area,
        screen: (f32, f32),
        qr: bool,
    ) -> Task<Message> {
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || {
                    let whole = services::screenshot::output(&monitor)?;
                    let scale = whole.width as f32 / screen.0.max(1.0);
                    let part = services::screenshot::cut(
                        &whole.rgba,
                        whole.width,
                        whole.height,
                        picker::pixels(area, scale),
                    );
                    if qr {
                        services::qr::read(&part.rgba, part.width, part.height)
                    } else {
                        services::ocr::read(&part.rgba, part.width, part.height)
                    }
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            move |r| {
                if qr {
                    Message::QrRead(r)
                } else {
                    Message::TextRead(r)
                }
            },
        )
    }

    /// The QR code read: its text copied, announced by the clipboard's own path as this code
    /// (`copied`: its card offers Open for a link, Join for a Wi-Fi network), or why not.
    pub(crate) fn qr_read(&mut self, r: Result<String, String>) -> Task<Message> {
        match r {
            Ok(t) if !t.trim().is_empty() => {
                self.qr = Some((Instant::now(), t.clone()));
                Task::future(services::clipboard::copy(
                    services::clipboard::TEXT_TYPES,
                    t.into_bytes(),
                ))
                .discard()
            }
            Ok(_) => {
                self.say(Said::Reply {
                    icon: Icon::QrCode,
                    title: "Empty QR code".into(),
                    sub: "The code holds no text".into(),
                });
                Task::none()
            }
            Err(e) => {
                self.say(Said::Reply {
                    icon: Icon::QrCode,
                    title: "No QR code read".into(),
                    sub: e,
                });
                Task::none()
            }
        }
    }

    /// The text read: copied (announced by the clipboard's own path, `copied`), or why not.
    /// The text read off the screen whole, if the copy `shown` (the clipboard's report of its
    /// start: whitespace folded, 120 characters) is it, copied in the last few seconds: the
    /// copied card carries it, and its Send gives exactly that, never a later clipboard read.
    pub(crate) fn read_for_card(&mut self, shown: &str) -> Option<Arc<str>> {
        let (at, text) = self.panels.capture.read.take()?;
        let start: String = text
            .split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .chars()
            .take(120)
            .collect();
        (at.elapsed() < Duration::from_secs(4) && start == shown).then_some(text)
    }

    pub(crate) fn text_read(&mut self, r: Result<String, String>) -> Task<Message> {
        match r {
            Ok(t) if !t.trim().is_empty() => {
                // Its copied card carries it whole, for Send (`read_for_card`).
                self.panels.capture.read = Some((Instant::now(), t.as_str().into()));
                self.panels.capture.more = None;
                Task::future(services::clipboard::copy(
                    services::clipboard::TEXT_TYPES,
                    t.into_bytes(),
                ))
                .discard()
            }
            Ok(_) => {
                self.say(Said::Reply {
                    icon: Icon::Crop,
                    title: "No text found".into(),
                    sub: "Nothing readable in that part of the screen".into(),
                });
                Task::none()
            }
            Err(e) => {
                log::warn!("pick text: {e}");
                self.say(Said::Reply {
                    icon: Icon::Crop,
                    title: "Text not read".into(),
                    sub: e,
                });
                Task::none()
            }
        }
    }

    /// Copies `text`, one of `rgb`'s formats; its copy is announced as that colour (`copied`).
    pub(crate) fn copy_colour(&mut self, rgb: picker::colour::Rgb, text: String) -> Task<Message> {
        self.colour = Some((Instant::now(), rgb, text.clone()));
        Task::future(services::clipboard::copy(
            services::clipboard::TEXT_TYPES,
            text.into_bytes(),
        ))
        .discard()
    }

    /// The part chosen, the picker gone from the screen: its picture taken off the UI thread.
    pub(crate) fn shoot_area(
        &mut self,
        monitor: String,
        area: picker::Area,
        screen: (f32, f32),
        purpose: Purpose,
    ) -> Task<Message> {
        let copy_only = match purpose {
            Purpose::Shot { copy_only } => copy_only,
            Purpose::Portal { id } => {
                return Task::future(for_app(id, monitor, Some((area, screen)))).discard();
            }
            _ => return Task::none(),
        };
        let private = self.private_in_shot();
        Task::perform(
            shoot(private, monitor.clone(), move |whole| {
                take_area(&whole, monitor, area, screen, copy_only)
            }),
            Message::Shot,
        )
    }

    /// A pointer or key event on the picker: the choice follows; Esc cancels; a choice made
    /// closes it and, once it is gone from the screen, takes the screenshot or starts the
    /// recording.
    pub(crate) fn picker_input(
        &mut self,
        event: &kestrel_runtime::Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Task<Message> {
        if matches!(event, kestrel_runtime::Event::Mouse(_)) {
            // The colour picker draws its own reticle (`picker::colour`).
            kestrel_runtime::set_cursor(if self.panels.picker.colour().is_some() {
                kestrel_runtime::CursorShape::Hidden
            } else {
                kestrel_runtime::CursorShape::Crosshair
            });
        }
        if let Some(picker::Choosing::Colour(c)) = self.panels.picker.choosing.as_mut() {
            let portal = c.portal;
            return match picker::colour::input(c, event, at) {
                picker::colour::Outcome::Stay => Task::none(),
                picker::colour::Outcome::Cancel => self.close(),
                picker::colour::Outcome::Picked(rgb) if portal.is_none() => {
                    let copy = self.copy_colour(rgb, picker::colour::hex(rgb));
                    Task::batch([self.close(), copy])
                }
                // An app asked: the colour is its answer, nothing copied.
                picker::colour::Outcome::Picked(rgb) => {
                    if let Some(id) = portal {
                        shots::answer(id, Answer::Colour(rgb));
                    }
                    self.close()
                }
            };
        }
        let outcome = picker::input(&mut self.panels.picker, event, at);
        if let Some(p) = self.panels.picker.area()
            && let Purpose::Share { id, windows, token } = &p.purpose
        {
            let flags = if *token { "r" } else { "" };
            let what = match outcome {
                picker::Outcome::Stay => return Task::none(),
                picker::Outcome::Cancel => None,
                picker::Outcome::Screen => Some(format!("screen:{}", p.monitor)),
                picker::Outcome::Window(address) => {
                    let address = u64::from_str_radix(address.trim_start_matches("0x"), 16).ok();
                    windows
                        .iter()
                        .find(|(a, _)| Some(*a) == address)
                        .map(|(_, handle)| format!("window:{handle}"))
                }
                picker::Outcome::Done(a) => Some(format!(
                    "region:{}@{},{},{},{}",
                    p.monitor,
                    a.x.round(),
                    a.y.round(),
                    a.w.round(),
                    a.h.round()
                )),
            };
            crate::ipc::answer(
                *id,
                what.map(|w| format!("[SELECTION]{flags}/{w}"))
                    .unwrap_or_default(),
            );
            return self.close();
        }
        let area = match outcome {
            picker::Outcome::Stay => return Task::none(),
            picker::Outcome::Done(a) => a,
            _ => return self.close(),
        };
        let Some(monitor) = self.panels.picker.area().map(|p| p.monitor.clone()) else {
            return self.close();
        };
        self.panels.picker.remember(&monitor, area);
        let Some(p) = self.panels.picker.area() else {
            return self.close();
        };
        match &p.purpose {
            Purpose::Share { .. } => self.close(),
            // Chosen on the picture taken with a panel open: cut from it.
            Purpose::Shot { copy_only } if p.frozen.is_some() => {
                let (picture, copy_only) = (p.frozen.clone(), *copy_only);
                let scale = picture
                    .as_ref()
                    .map_or(1.0, |f| f.width() as f32 / p.screen.0.max(1.0));
                let rect = picker::pixels(area, scale);
                let place = Some((p.monitor.clone(), area));
                let cut = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || match picture {
                            Some(f) => cut(f.data(), f.width(), f.height(), rect, copy_only, place),
                            None => Err("no picture".into()),
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::Shot,
                );
                Task::batch([self.close(), cut])
            }
            Purpose::Shot { .. } => {
                let then = Message::ShootArea(p.monitor.clone(), area, p.screen, p.purpose.clone());
                crate::app::route::close_then(self, then)
            }
            Purpose::Portal { .. } => {
                let then = Message::ShootArea(p.monitor.clone(), area, p.screen, p.purpose.clone());
                // The choice is made: the picker holds the question no longer, so closing it
                // cancels nothing; the app hears once the picture is saved.
                self.panels.picker.choosing = None;
                crate::app::route::close_then(self, then)
            }
            Purpose::Text | Purpose::Qr => {
                let qr = p.purpose == Purpose::Qr;
                let then = Message::ReadArea(p.monitor.clone(), area, p.screen, qr);
                crate::app::route::close_then(self, then)
            }
            // Followed once the picker is gone from the screen (it would be in the picture).
            Purpose::Scroll => {
                let then = Message::Panel(crate::panels::Message::Capture(
                    crate::panels::capture::Message::ScrollStart(p.monitor.clone(), area, p.screen),
                ));
                crate::app::route::close_then(self, then)
            }
            Purpose::Record { audio } => {
                // wf-recorder takes the compositor's layout coordinates.
                let geometry = format!(
                    "{},{} {}x{}",
                    (p.origin.0 + area.x).round(),
                    (p.origin.1 + area.y).round(),
                    area.w.round(),
                    area.h.round()
                );
                match recording(&["-g", &geometry], audio.as_deref()) {
                    Ok(cmd) => crate::app::route::close_then(
                        self,
                        Message::Dispatch(services::compositor::Action::Exec(cmd)),
                    ),
                    Err(why) => Task::batch([
                        self.close(),
                        Task::done(Message::Failed("Not recording".into(), why)),
                    ]),
                }
            }
        }
    }
}

/// The part `rect` (x, y, width, height in its pixels) of a picture of the screen (`rgba`,
/// `w` × `h`) as a PNG, saved unless `copy_only`; `place`: the region of a screen it shows.
fn cut(
    rgba: &[u8],
    w: u32,
    h: u32,
    rect: (u32, u32, u32, u32),
    copy_only: bool,
    place: Option<(String, picker::Area)>,
) -> Result<Taken, String> {
    let shot = services::screenshot::cut(rgba, w, h, rect);
    let (png, saved) = save(&shot, copy_only)?;
    Ok(Taken {
        png,
        saved,
        preview: preview(&shot.rgba, shot.width, shot.height),
        place,
    })
}

/// The part `area` (logical pixels on a screen `screen` big) of `whole`, a picture of
/// `monitor`, as a PNG, saved unless `copy_only`.
fn take_area(
    whole: &services::screenshot::Shot,
    monitor: String,
    area: picker::Area,
    screen: (f32, f32),
    copy_only: bool,
) -> Result<Taken, String> {
    let scale = whole.width as f32 / screen.0.max(1.0);
    cut(
        &whole.rgba,
        whole.width,
        whole.height,
        picker::pixels(area, scale),
        copy_only,
        Some((monitor, area)),
    )
}

/// A picture of `monitor` (the part `area` of it, on a screen of that logical size), saved
/// in Pictures/Screenshots as kestrel's own are, for the screenshot portal's question `id`:
/// the file is the answer. Nothing is copied and no card shows: the app asked, and has it.
async fn for_app(id: u64, monitor: String, area: Option<(picker::Area, (f32, f32))>) {
    // Taken back by the app (`Request.Close`) before or while the picture is taken: nothing
    // taken or saved for nobody (None).
    let saved = tokio::task::spawn_blocking(move || {
        if !shots::waiting(id) {
            return Ok(None);
        }
        let whole = services::screenshot::output(&monitor)?;
        let shot = match area {
            Some((area, screen)) => {
                let scale = whole.width as f32 / screen.0.max(1.0);
                let rect = picker::pixels(area, scale);
                services::screenshot::cut(&whole.rgba, whole.width, whole.height, rect)
            }
            None => whole,
        };
        if !shots::waiting(id) {
            return Ok(None);
        }
        save(&shot, false)?
            .1
            .map(Some)
            .ok_or_else(|| "the picture was not saved".to_string())
    })
    .await
    .unwrap_or_else(|e| Err(e.to_string()));
    let answer = match saved {
        Ok(Some(path)) => Answer::Saved(path),
        Ok(None) => return,
        Err(e) => {
            log::warn!("screenshot for an app: {e}");
            Answer::Failed
        }
    };
    shots::answer(id, answer);
}

/// A picker for `purpose` that could not open: whoever asked through a portal hears so (the
/// call would wait for good otherwise).
fn not_opened(purpose: &Purpose) {
    match purpose {
        Purpose::Portal { id } => shots::answer(*id, Answer::Failed),
        // The share picker's empty answer: nothing chosen.
        Purpose::Share { id, .. } => crate::ipc::answer(*id, String::new()),
        _ => {}
    }
}

/// A picker about to be replaced by a new one: the app waiting on its question, if any,
/// hears "cancelled" (it would wait for good otherwise).
fn cancel_replaced(st: &picker::State) {
    if let Some(id) = st.asked() {
        shots::answer(id, Answer::Cancel);
    }
}

/// When a screenshot or recording is made, for its file name.
fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H.%M.%S").to_string()
}

/// The user's own screenshot of `monitor`, then `then` with it, both off the UI thread: with the
/// private layer in the picture as the user sees it when `private` (`App::private_in_shot`), else as
/// every capture sees it. The layer is shown to captures for the copy of a frame alone, never
/// while connecting or while the picture is encoded and saved: lifted around the whole of it,
/// a recording running beside saw Command for 7 frames (rig, 2026-12-15).
async fn shoot<T: Send + 'static>(
    private: bool,
    monitor: String,
    then: impl FnOnce(services::screenshot::Shot) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    // Connected first, so the layer is shown only while the frame is copied.
    let copier = tokio::task::spawn_blocking(move || services::screenshot::Copier::new(&monitor))
        .await
        .map_err(|e| e.to_string())
        .flatten()?;
    let copy = move || {
        let mut copier = copier;
        copier.whole()
    };
    let shot = if private {
        services::hyprland::private_shown_while(copy).await
    } else {
        tokio::task::spawn_blocking(copy)
            .await
            .map_err(|e| e.to_string())
    }
    .flatten()?;
    tokio::task::spawn_blocking(move || then(shot))
        .await
        .map_err(|e| e.to_string())
        .flatten()
}

/// A picture of a screen as a PNG, saved in Pictures/Screenshots unless `copy_only`.
fn take(shot: &services::screenshot::Shot, copy_only: bool) -> Result<Taken, String> {
    let (png, saved) = save(shot, copy_only)?;
    Ok(Taken {
        png,
        saved,
        preview: preview(&shot.rgba, shot.width, shot.height),
        place: None,
    })
}

/// `shot` as a PNG, saved in Pictures/Screenshots unless `copy_only`.
fn save(
    shot: &services::screenshot::Shot,
    copy_only: bool,
) -> Result<(Vec<u8>, Option<PathBuf>), String> {
    let png = shot.png().ok_or("the picture could not be encoded")?;
    if copy_only {
        return Ok((png, None));
    }
    let path = new_shot()?;
    services::files::write_atomic(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((png, Some(path)))
}

/// A new screenshot's file in Pictures/Screenshots, named for now (the folder made if it is not
/// there); a second one in the same second gets a number, never the first one's name.
pub(crate) fn new_shot() -> Result<PathBuf, String> {
    let dir = crate::panels::markup::shots_dir();
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let now = stamp();
    let mut path = dir.join(format!("Screenshot_{now}.png"));
    let mut n = 2;
    while path.exists() {
        path = dir.join(format!("Screenshot_{now}-{n}.png"));
        n += 1;
    }
    Ok(path)
}

/// The command starting wf-recorder with `args` (where: an output or a region), the sound of
/// `audio` (a PipeWire node) if any, into Videos/Recordings. Run by the compositor (`Action::Exec`), so the
/// recording outlives a restart of the shell; every value quoted for the shell it runs in.
pub(crate) fn recording(args: &[&str], audio: Option<&str>) -> Result<String, String> {
    let dir = services::xdg::user_dir("VIDEOS").join("Recordings");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let file = dir.join(format!("Recording_{}.mp4", stamp()));
    let mut cmd = vec!["wf-recorder".to_string()];
    cmd.extend(args.iter().map(|a| (*a).to_string()));
    // On the graphics card's own encoder when it has one: wf-recorder then takes the screen as
    // GPU buffers from the compositor's own device (DMA-BUF) and encodes there, as GNOME's
    // recorder does (vah264lpenc/vah264enc on DMA-BUF first, software only without them).
    // Its default, software x264 into shared memory, makes the compositor read every changed
    // frame back to the CPU and x264 encode it on 2-4 cores: a workspace switch changes the
    // whole screen every frame, and the desktop stalled through it while recording.
    if gpu_encodes_h264() {
        cmd.push("--codec=h264_vaapi".into());
    }
    if let Some(a) = audio {
        cmd.push(format!("--audio={a}"));
    }
    cmd.push("-f".into());
    cmd.push(file.to_string_lossy().into_owned());
    Ok(cmd.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "))
}

/// Whether every graphics card here can encode H.264 itself through VA-API: its kernel driver
/// is one whose VA-API driver encodes (Intel's i915/xe: iHD or i965; AMD's amdgpu: radeonsi)
/// and that VA-API driver is installed where libva looks. Every card, because wf-recorder
/// encodes on the compositor's card, which may be any of them.
fn gpu_encodes_h264() -> bool {
    let dirs = std::env::var("LIBVA_DRIVERS_PATH").unwrap_or_else(|_| "/usr/lib/dri".into());
    let installed = |names: &[&str]| {
        names.iter().any(|n| {
            dirs.split(':').any(|d| {
                std::path::Path::new(d)
                    .join(format!("{n}_drv_video.so"))
                    .exists()
            })
        })
    };
    let Ok(nodes) = std::fs::read_dir("/sys/class/drm") else {
        return false;
    };
    let mut cards = 0;
    for node in nodes.flatten() {
        if !node.file_name().to_string_lossy().starts_with("renderD") {
            continue;
        }
        let driver = std::fs::read_link(node.path().join("device/driver"))
            .ok()
            .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let va: &[&str] = match driver.as_str() {
            "i915" | "xe" => &["iHD", "i965"],
            "amdgpu" => &["radeonsi"],
            _ => return false,
        };
        if !installed(va) {
            return false;
        }
        cards += 1;
    }
    cards > 0
}

/// `s` as one word for /bin/sh.
fn quote(s: &str) -> String {
    format!("'{}'", s.replace('\'', "'\\''"))
}
