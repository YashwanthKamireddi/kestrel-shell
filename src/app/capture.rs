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
//! read by `services::ocr` and copied).

use super::*;
use crate::panels::picker::{self, Mode, Purpose};
use std::path::PathBuf;

/// A screenshot taken: its PNG, where it was saved (if it was), and its card's preview, made
/// off the UI thread with it.
#[derive(Clone, Debug)]
pub(crate) struct Taken {
    pub png: Vec<u8>,
    pub saved: Option<PathBuf>,
    pub preview: Option<crate::ui::Picture>,
}

/// Where a colour is to be picked: the screen with the focus, and where the pointer is on it
/// (logical pixels), if Hyprland said.
pub(crate) struct PickAt {
    monitor: String,
    pointer: Option<(f32, f32)>,
}

impl std::fmt::Debug for PickAt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PickAt")
            .field("monitor", &self.monitor)
            .field("pointer", &self.pointer)
            .finish_non_exhaustive()
    }
}

/// The card's preview width, in pixels (drawn at about half).
const PREVIEW_W: u32 = 600;

/// `rgba` (opaque, `w` × `h`) shrunk for the island's card: the one picture of it (the pill
/// shows its icon, so the card never shows the screenshot twice).
fn preview(rgba: &[u8], w: u32, h: u32) -> Option<crate::ui::Picture> {
    let img = image::RgbaImage::from_raw(w, h, rgba.to_vec())?;
    let t = image::imageops::thumbnail(&img, PREVIEW_W, (PREVIEW_W * h / w.max(1)).max(1));
    crate::render::pixmap(t.width(), t.height(), t.into_raw())
}

impl App {
    /// A picture of the focused screen: copied, and saved unless `copy_only`. Taken off the
    /// UI thread; announced by the clipboard's own path (`copied`) as a screenshot.
    pub(crate) fn screenshot(&mut self, what: &str, copy_only: bool) -> Task<Message> {
        let purpose = Purpose::Shot { copy_only };
        match what {
            "screen" => {}
            "region" => return self.pick(Mode::Region, purpose, what),
            "window" => return self.pick(Mode::Window, purpose, what),
            _ => {
                log::warn!("screenshot: unknown kind {what} (screen, region, window)");
                return Task::none();
            }
        }
        let monitor = self.hypr.focused_monitor.clone();
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || take(&monitor, copy_only))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::Shot,
        )
    }

    /// A screenshot taken: copied to the clipboard, where kestrel's own copy is announced once
    /// (`copied`, which knows it is this screenshot and where it was saved).
    pub(crate) fn shot_taken(&mut self, r: Result<Taken, String>) -> Task<Message> {
        match r {
            Ok(t) => {
                self.shot = Some((Instant::now(), t.saved, t.preview));
                Task::future(services::clipboard::copy(&["image/png"], t.png)).discard()
            }
            Err(e) => {
                log::warn!("screenshot: {e}");
                self.show_event(PopUp::Reply, Icon::Camera, "No screenshot".into(), e);
                Task::none()
            }
        }
    }

    /// Starts a recording of the focused screen, or stops the one running. `sound`: none, the
    /// computer's (`Some(false)`) or the microphone (`Some(true)`).
    pub(crate) fn record(&mut self, what: &str, sound: Option<bool>) -> Task<Message> {
        if self.hypr.recording_pid.is_some() {
            return Task::done(Message::StopRecording);
        }
        // The default output's monitor (what the computer plays) or the default microphone;
        // none while the sound server names no default.
        let audio = match sound {
            Some(false) => (!self.audio.default_sink.is_empty())
                .then(|| format!("{}.monitor", self.audio.default_sink)),
            Some(true) => Some(self.audio.default_source.clone()).filter(|s| !s.is_empty()),
            None => None,
        };
        let purpose = Purpose::Record { audio };
        match what {
            "screen" => {}
            "region" => return self.pick(Mode::Region, purpose, what),
            "window" => return self.pick(Mode::Window, purpose, what),
            _ => {
                log::warn!("record: unknown kind {what} (screen, region, window)");
                return Task::none();
            }
        }
        let Purpose::Record { audio } = purpose else {
            return Task::none();
        };
        match recording(&["-o", &self.hypr.focused_monitor], audio.as_deref()) {
            Some(cmd) => Task::done(Message::Dispatch(services::compositor::Action::Exec(cmd))),
            None => Task::none(),
        }
    }

    /// A part of the focused screen to be chosen: the windows' places are read again and the
    /// picker opens over the live screen (`picked`). An open panel goes first, so it is not in
    /// the picture: asked again once Hyprland shows it gone. `what` is the command's word, for
    /// asking again.
    fn pick(&mut self, mode: Mode, purpose: Purpose, what: &str) -> Task<Message> {
        match self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            // Asked again while choosing: the choice under way stays.
            Some(PanelKind::Picker) => return Task::none(),
            // A screenshot over one of kestrel's panels: the screen is taken now, with the
            // panel on it, and the choice made on that picture (the picker takes the panel's
            // place). A recording is live: the panel goes first.
            Some(_) if matches!(purpose, Purpose::Shot { .. }) => {
                let monitor = self.hypr.focused_monitor.clone();
                return Task::perform(
                    async move {
                        let name = monitor.clone();
                        let shot = tokio::task::spawn_blocking(move || {
                            services::screenshot::output(&name)
                        });
                        let (shot, hypr) = tokio::join!(shot, services::hyprland::snapshot());
                        picker::Ready {
                            mode,
                            purpose,
                            hypr,
                            monitor,
                            frozen: shot.ok().and_then(Result::ok),
                        }
                    },
                    |r| Message::Picked(std::sync::Arc::new(r)),
                );
            }
            Some(_) => {
                if purpose == Purpose::Text {
                    return crate::panels::action::close_then(
                        self,
                        Message::Ipc("pick text".into()),
                    );
                }
                let word = if matches!(purpose, Purpose::Shot { .. }) {
                    "screenshot"
                } else {
                    "record"
                };
                let tail = match &purpose {
                    Purpose::Shot { copy_only: true } => " copy",
                    Purpose::Record { audio: Some(a) } if *a == self.audio.default_source => " mic",
                    Purpose::Record { audio: Some(_) } => " sound",
                    _ => "",
                };
                return crate::panels::action::close_then(
                    self,
                    Message::Ipc(format!("{word} {what}{tail}")),
                );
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
                }
            },
            |r| Message::Picked(std::sync::Arc::new(r)),
        )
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
                    width: (2.0 * w.w * k).round().max(2.0) as u32,
                    height: (2.0 * w.h * k).round().max(2.0) as u32,
                    radius: (2.0 * tok::R_CONTROL()) as u32,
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
                    crate::render::pixmap(t.width(), t.height(), t.into_raw())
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
        let Some(o) = self
            .outputs
            .iter()
            .find(|o| o.name == self.hypr.focused_monitor)
        else {
            crate::ipc::answer(id, String::new());
            return close;
        };
        let (out, w) = (o.id, o.size.width);
        let mid = Rectangle {
            x: w / 2.0,
            y: 0.0,
            width: 0.0,
            height: 0.0,
        };
        let open = self.open_panel(PanelKind::Launcher, out, mid);
        // After the launcher's own opening reset its query and selection.
        self.panels.launcher.dmenu = Some((id, lines, prompt));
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
                    .and_then(|f| crate::render::pixmap(f.width, f.height, f.rgba.clone()));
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
        let Some(o) = self.outputs.iter().find(|o| o.name == monitor) else {
            return Task::none();
        };
        let (out, w) = (o.id, o.size.width);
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
                }
            },
            |r| Message::Picked(std::sync::Arc::new(r)),
        )
    }

    /// The windows are read: the picker opens, covering that screen.
    pub(crate) fn picked(&mut self, r: std::sync::Arc<picker::Ready>) -> Task<Message> {
        let Ok(mut r) = std::sync::Arc::try_unwrap(r) else {
            return Task::none();
        };
        let Some(o) = self.outputs.iter().find(|o| o.name == r.monitor) else {
            log::warn!("picker: no output {}", r.monitor);
            return Task::none();
        };
        let (id, screen) = (o.id, (o.size.width, o.size.height));
        // The picture is opaque, so it is already premultiplied: moved, not copied.
        let frozen = r
            .frozen
            .take()
            .and_then(|s| crate::render::pixmap(s.width, s.height, s.rgba));
        let mut p = picker::Picking::new(r, screen);
        p.frozen = frozen;
        self.panels.picker.choosing = Some(picker::Choosing::Area(p));
        self.open_panel(PanelKind::Picker, id, Rectangle::default())
    }

    /// `kestrel pick colour`: the picker opens over the focused screen, live, with the loupe
    /// where the pointer is (`pick_at`). An open panel goes first, so it is not under the loupe:
    /// asked again once Hyprland shows it gone.
    pub(crate) fn pick_colour(&mut self) -> Task<Message> {
        match self.panel.as_ref().filter(|p| p.open).map(|p| p.kind) {
            // Asked again while picking: the pick under way stays.
            Some(PanelKind::Picker) => return Task::none(),
            Some(_) => {
                return crate::panels::action::close_then(self, Message::Ipc("pick colour".into()));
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
                }
            },
            |f| Message::PickAt(std::sync::Arc::new(f)),
        )
    }

    /// Where the pointer is is known: the colour picker opens, covering that screen.
    pub(crate) fn pick_at(&mut self, f: std::sync::Arc<PickAt>) -> Task<Message> {
        let Some(o) = self.outputs.iter().find(|o| o.name == f.monitor) else {
            log::warn!("pick colour: no output {}", f.monitor);
            return Task::none();
        };
        let (id, screen) = (o.id, (o.size.width, o.size.height));
        self.panels.picker.choosing = Some(picker::Choosing::Colour(
            picker::colour::Sampling::new(screen, f.monitor.clone(), f.pointer),
        ));
        self.open_panel(PanelKind::Picker, id, Rectangle::default())
    }

    /// `kestrel pick text`: a part of the focused screen to be chosen over the live screen, its
    /// text then read and copied (PowerToys' Text Extractor).
    pub(crate) fn pick_text(&mut self) -> Task<Message> {
        self.pick(Mode::Region, Purpose::Text, "region")
    }

    /// The part chosen for its text, the picker gone from the screen: taken and read off the UI
    /// thread (`services::ocr`).
    pub(crate) fn read_area(
        &mut self,
        monitor: String,
        area: picker::Area,
        screen: (f32, f32),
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
                    services::ocr::read(&part.rgba, part.width, part.height)
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))
            },
            Message::TextRead,
        )
    }

    /// The text read: copied (announced by the clipboard's own path, `copied`), or why not.
    pub(crate) fn text_read(&mut self, r: Result<String, String>) -> Task<Message> {
        match r {
            Ok(t) if !t.trim().is_empty() => Task::future(services::clipboard::copy(
                services::clipboard::TEXT_TYPES,
                t.into_bytes(),
            ))
            .discard(),
            Ok(_) => {
                self.show_event(
                    PopUp::Reply,
                    Icon::Crop,
                    "No text found".into(),
                    "Nothing readable in that part of the screen".into(),
                );
                Task::none()
            }
            Err(e) => {
                log::warn!("pick text: {e}");
                self.show_event(PopUp::Reply, Icon::Crop, "Text not read".into(), e);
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
        copy_only: bool,
    ) -> Task<Message> {
        Task::perform(
            async move {
                tokio::task::spawn_blocking(move || take_area(&monitor, area, screen, copy_only))
                    .await
                    .unwrap_or_else(|e| Err(e.to_string()))
            },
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
            return match picker::colour::input(c, event, at) {
                picker::colour::Outcome::Stay => Task::none(),
                picker::colour::Outcome::Cancel => self.close(),
                picker::colour::Outcome::Picked(rgb) => {
                    let copy = self.copy_colour(rgb, picker::colour::hex(rgb));
                    Task::batch([self.close(), copy])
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
                let cut = Task::perform(
                    async move {
                        tokio::task::spawn_blocking(move || match picture {
                            Some(f) => cut(f.data(), f.width(), f.height(), rect, copy_only),
                            None => Err("no picture".into()),
                        })
                        .await
                        .unwrap_or_else(|e| Err(e.to_string()))
                    },
                    Message::Shot,
                );
                Task::batch([self.close(), cut])
            }
            Purpose::Shot { copy_only } => {
                let then = Message::ShootArea(p.monitor.clone(), area, p.screen, *copy_only);
                crate::panels::action::close_then(self, then)
            }
            Purpose::Text => {
                let then = Message::ReadArea(p.monitor.clone(), area, p.screen);
                crate::panels::action::close_then(self, then)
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
                    Some(cmd) => crate::panels::action::close_then(
                        self,
                        Message::Dispatch(services::compositor::Action::Exec(cmd)),
                    ),
                    None => self.close(),
                }
            }
        }
    }
}

/// The part `rect` (x, y, width, height in its pixels) of a picture of the screen (`rgba`,
/// `w` × `h`) as a PNG, saved unless `copy_only`.
fn cut(
    rgba: &[u8],
    w: u32,
    h: u32,
    rect: (u32, u32, u32, u32),
    copy_only: bool,
) -> Result<Taken, String> {
    let shot = services::screenshot::cut(rgba, w, h, rect);
    let (png, saved) = save(&shot, copy_only)?;
    Ok(Taken {
        png,
        saved,
        preview: preview(&shot.rgba, shot.width, shot.height),
    })
}

/// The part `area` (logical pixels on a screen `screen` big) of `monitor` as a PNG, saved
/// unless `copy_only`.
fn take_area(
    monitor: &str,
    area: picker::Area,
    screen: (f32, f32),
    copy_only: bool,
) -> Result<Taken, String> {
    let whole = services::screenshot::output(monitor)?;
    let scale = whole.width as f32 / screen.0.max(1.0);
    cut(
        &whole.rgba,
        whole.width,
        whole.height,
        picker::pixels(area, scale),
        copy_only,
    )
}

/// When a screenshot or recording is made, for its file name.
fn stamp() -> String {
    chrono::Local::now().format("%Y-%m-%d_%H.%M.%S").to_string()
}

/// A picture of `monitor` as a PNG, saved in Pictures/Screenshots unless `copy_only`.
fn take(monitor: &str, copy_only: bool) -> Result<Taken, String> {
    let shot = services::screenshot::output(monitor)?;
    let (png, saved) = save(&shot, copy_only)?;
    Ok(Taken {
        png,
        saved,
        preview: preview(&shot.rgba, shot.width, shot.height),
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
    let dir = services::xdg::user_dir("PICTURES").join("Screenshots");
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let path = dir.join(format!("Screenshot_{}.png", stamp()));
    services::files::write_atomic(&path, &png).map_err(|e| format!("{}: {e}", path.display()))?;
    Ok((png, Some(path)))
}

/// The command starting wf-recorder with `args` (where: an output or a region), the sound of
/// `audio` (a PipeWire node) if any, into Videos/Recordings. Run by the compositor (`Action::Exec`), so the
/// recording outlives a restart of the shell; every value quoted for the shell it runs in.
pub(crate) fn recording(args: &[&str], audio: Option<&str>) -> Option<String> {
    let dir = services::xdg::user_dir("VIDEOS").join("Recordings");
    if let Err(e) = std::fs::create_dir_all(&dir) {
        log::warn!("record: {}: {e}", dir.display());
        return None;
    }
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
    Some(cmd.iter().map(|a| quote(a)).collect::<Vec<_>>().join(" "))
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
