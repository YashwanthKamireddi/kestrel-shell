//! Capture's floating cards: a picture pinned on top (P11: CleanShot's floating screenshots,
//! Shottr's and Flameshot's pins) and the scrolling capture under way (P16). Each is a card on a
//! surface of its own in the overlay layer, as large as its screen and taking the pointer only
//! on its card, as the banner's does: the card moves on its surface under the pointer, 1:1, with
//! no round trip to the compositor. Nothing is made or runs while there is none.
//!
//! A pin (Flameshot's `PinWidget`, read for its behaviour):
//! - opens over the place it was taken from, at its pixel size (a region just taken), else
//!   centred and fitted into half the screen;
//! - is dragged to move it and scrolled to size it around the pointer (a touchpad's pixels move
//!   its edge 1:1, a wheel's notch is a tenth);
//! - takes the keyboard when clicked (on demand): Esc closes it, Ctrl+C copies its picture, and
//!   its edge is the keyboard's (`KEY_EDGE`) while it has it;
//! - shows its two controls while the pointer is on it: pass-through (the pointer goes to what
//!   is under the picture; the controls alone still take it, so it can be undone) and close.
//!
//! The scrolling capture's card holds the picture's size so far (or why the last view did not
//! join), Cancel and Save, beside the part being followed and never over it (it would be in the
//! picture). It takes the keyboard only on demand, when clicked (then Esc cancels and Enter
//! saves): the keys stay with the window being scrolled, Hyprland sends every pointer event to a
//! layer holding the keyboard exclusively (DMS's note, hyprwm/Hyprland discussion 14136), and a
//! global Esc bind (DMS's way) would outlive a shell that stopped. It ends when the session
//! locks or the screen is shared.
#![deny(clippy::disallowed_methods)]

use super::*;
use crate::panels::capture::Message as Capture;
use crate::panels::picker::Area;
use crate::services::screenshot::{Scrolled, Stop};
use crate::theme::{Height, Ink, Role, Space, Surface, Width};
use crate::ui::control::Kind;
use crate::ui::core::{View, rgba};
use crate::ui::{self, Icon, Kit, Seg, Shape};
use kestrel_runtime::{Event, keyboard, mouse};
use kestrel_scene::Rect;
use std::path::PathBuf;

/// A message of capture's (`App::capture_message`), as its views send it.
fn capture(m: Capture) -> panels::Message {
    panels::Message::Capture(m)
}

/// The pins and the scrolling capture.
#[derive(Default)]
pub(crate) struct Floating {
    pins: Vec<Pin>,
    /// Numbers pins and scrolling captures.
    next: u64,
    scroll: Option<Scroll>,
    /// The last region screenshot saved: its file, its screen and where it was on it (a pin of
    /// it opens there, over what it shows).
    pub(super) last_shot: Option<(PathBuf, String, Area)>,
}

struct Pin {
    n: u64,
    picture: crate::ui::Picture,
    output: OutputId,
    /// Where it is on its screen (logical pixels).
    rect: Rect,
    /// The pointer goes to what is under it (its controls alone take it).
    through: bool,
    /// The pointer is on it: its controls show.
    pointer: bool,
    /// It has the keyboard.
    keys: bool,
    /// Held to be moved: where on it the pointer took it.
    grab: Option<(f32, f32)>,
    strip: Option<Strip>,
}

struct Scroll {
    n: u64,
    stop: Arc<Stop>,
    output: OutputId,
    /// Where its card is on its screen.
    card: Rect,
    /// How it goes: width, height, lost, full (none before its first view).
    going: Option<(u32, u32, bool, bool)>,
    /// Save was pressed: the card is gone, the picture on its way.
    saving: bool,
    strip: Option<Strip>,
}

/// A floating card's surface: its screen, its input region and its card.
struct Strip {
    id: SurfaceId,
    output: OutputId,
    region: Vec<Region>,
    card: crate::render::Card,
}

/// Where a floating card's surface should be.
struct Spec {
    output: OutputId,
    screen: Size,
    card: crate::render::Card,
    region: Vec<Region>,
    keyboard: KeyboardInteractivity,
}

/// A wheel's notch sizes a pin by a tenth.
const NOTCH: f32 = 1.1;

/// A pin's two controls (pass-through, close) in their well: `Control` buttons `Tight` apart
/// and in.
fn controls_size() -> (f32, f32) {
    let b = Height::Control.px();
    let t = Space::Tight.px();
    (2.0 * b + 3.0 * t, b + 2.0 * t)
}

/// Where a pin `w` wide holds its controls, on it: its top right corner, `Related` in.
fn controls_at(w: f32) -> Rect {
    let (cw, ch) = controls_size();
    let r = Space::Related.px();
    Rect::new(w - r - cw, r, cw, ch)
}

/// The smallest a pin is made: its controls and their room.
fn min_size() -> (f32, f32) {
    let (cw, ch) = controls_size();
    let r = 2.0 * Space::Related.px();
    (cw + r, ch + r)
}

/// How much of a pin stays on its screen when it is dragged off.
const KEEP_SEEN: f32 = Height::Header.px();

/// The scrolling capture's card: one row of `Control` buttons, `Tight` in.
fn scroll_size() -> (f32, f32) {
    (
        Width::Menu.px(),
        Height::Control.px() + 2.0 * Space::Tight.px(),
    )
}

fn contains(r: Rect, (x, y): (f32, f32)) -> bool {
    x >= r.x && y >= r.y && x < r.x + r.w && y < r.y + r.h
}

fn region_of(r: Rect) -> Region {
    (
        r.x.floor() as i32,
        r.y.floor() as i32,
        r.w.ceil() as i32,
        r.h.ceil() as i32,
    )
}

/// `r` with whole pixels.
fn whole(r: Rect) -> Rect {
    Rect::new(r.x.round(), r.y.round(), r.w.round(), r.h.round())
}

/// `r` kept partly on a screen `s` big (`KEEP_SEEN` of it each way at least).
fn kept_on(r: Rect, s: Size) -> Rect {
    let x = r.x.clamp(KEEP_SEEN - r.w, (s.width - KEEP_SEEN).max(0.0));
    let y = r.y.clamp(0.0, (s.height - KEEP_SEEN).max(0.0));
    Rect::new(x, y, r.w, r.h)
}

/// Where the scrolling capture's card goes for the part `r` on a screen `s` big: beside it and
/// never over it, under it first (then above, right, left), at most `Related` from it.
fn scroll_card(r: Area, s: (f32, f32)) -> Option<Rect> {
    let (w, h) = scroll_size();
    let gap = |room: f32, size: f32| ((room - size) / 2.0).min(Space::Related.px());
    let across = (r.x + (r.w - w) / 2.0).clamp(0.0, (s.0 - w).max(0.0));
    let down = (r.y + (r.h - h) / 2.0).clamp(0.0, (s.1 - h).max(0.0));
    let below = s.1 - (r.y + r.h);
    let right = s.0 - (r.x + r.w);
    let at = if below >= h && w <= s.0 {
        (across, r.y + r.h + gap(below, h))
    } else if r.y >= h && w <= s.0 {
        (across, r.y - h - gap(r.y, h))
    } else if right >= w && h <= s.1 {
        (r.x + r.w + gap(right, w), down)
    } else if r.x >= w && h <= s.1 {
        (r.x - w - gap(r.x, w), down)
    } else {
        return None;
    };
    Some(whole(Rect::new(at.0, at.1, w, h)))
}

fn region_task(id: SurfaceId, r: &[Region]) -> Task<Message> {
    set_input_region(
        id,
        Some(
            r.iter()
                .map(|&(x, y, width, height)| InputRegionRect {
                    x,
                    y,
                    width,
                    height,
                })
                .collect(),
        ),
    )
}

/// Strip `s` goes: its card hidden at once, its surface destroyed on the next update
/// (`Message::PanelGone`), as every card surface goes.
fn gone(s: Strip, closing: &mut Vec<(SurfaceId, crate::render::Card)>) -> Task<Message> {
    closing.push((
        s.id,
        crate::render::Card {
            closing: true,
            ..s.card
        },
    ));
    Task::batch([
        set_input_region(s.id, Some(vec![])),
        Task::done(Message::PanelGone(s.id)),
    ])
}

/// A floating card's surface follows `spec` (none: it goes).
fn follow(
    slot: &mut Option<Strip>,
    spec: Option<Spec>,
    roles: &mut HashMap<SurfaceId, (OutputId, super::Role)>,
    closing: &mut Vec<(SurfaceId, crate::render::Card)>,
) -> Task<Message> {
    let Some(spec) = spec else {
        return slot.take().map_or_else(Task::none, |s| gone(s, closing));
    };
    match slot {
        Some(s) if s.output == spec.output => {
            s.card = spec.card;
            if s.region == spec.region {
                return Task::none();
            }
            s.region.clone_from(&spec.region);
            region_task(s.id, &spec.region)
        }
        _ => {
            let old = slot.take().map_or_else(Task::none, |s| gone(s, closing));
            let (id, task) = new_layer_surface(LayerShellSettings {
                anchor: Anchor::TOP | Anchor::LEFT,
                layer: Layer::Overlay,
                keyboard_interactivity: spec.keyboard,
                exclusive_zone: -1,
                size: Some((
                    spec.screen.width.ceil() as u32,
                    spec.screen.height.ceil() as u32,
                )),
                margin: (0, 0, 0, 0),
                // A panel's namespace: the compositor does not animate it.
                namespace: super::surfaces::PANEL_NAMESPACE.into(),
                output: Some(spec.output),
            });
            roles.insert(id, (spec.output, super::Role::Panel));
            let region = region_task(id, &spec.region);
            *slot = Some(Strip {
                id,
                output: spec.output,
                region: spec.region,
                card: spec.card,
            });
            Task::batch([old, task, region])
        }
    }
}

impl App {
    /// Whether surface `id` is a floating card's.
    pub(crate) fn floats_on(&self, id: SurfaceId) -> bool {
        let f = &self.floating;
        f.pins
            .iter()
            .filter_map(|p| p.strip.as_ref())
            .chain(f.scroll.iter().filter_map(|s| s.strip.as_ref()))
            .any(|s| s.id == id)
    }

    /// The floating cards' surfaces, their cards and what they show, for the render threads.
    pub(crate) fn floating_cards(
        &self,
    ) -> Vec<(SurfaceId, crate::render::Card, Option<crate::render::Shown>)> {
        let f = &self.floating;
        f.pins
            .iter()
            .filter_map(|p| {
                let s = p.strip.as_ref()?;
                Some((s.id, s.card, Some(crate::render::Shown::Pin(p.n))))
            })
            .chain(f.scroll.as_ref().and_then(|sc| {
                let s = sc.strip.as_ref()?;
                Some((s.id, s.card, Some(crate::render::Shown::Scrolling)))
            }))
            .collect()
    }

    /// The floating cards' surfaces follow the state after every update that touches surfaces:
    /// one for each pin and for the scrolling capture while its card shows; a pin or capture
    /// whose screen went goes with it.
    pub(crate) fn sync_floating(&mut self) -> Task<Message> {
        let look = self.card_look();
        let ended = self.scroll_refused();
        let App {
            floating,
            outputs,
            roles,
            closing_panels,
            ..
        } = self;
        let screen = |id: OutputId| outputs.iter().find(|o| o.id == id).map(|o| o.size);
        let mut tasks = Vec::new();
        let mut i = 0;
        while i < floating.pins.len() {
            let p = &mut floating.pins[i];
            let Some(size) = screen(p.output) else {
                if let Some(s) = p.strip.take() {
                    tasks.push(gone(s, closing_panels));
                }
                floating.pins.remove(i);
                continue;
            };
            let region = if p.through {
                let c = controls_at(p.rect.w);
                region_of(Rect::new(p.rect.x + c.x, p.rect.y + c.y, c.w, c.h))
            } else {
                region_of(p.rect)
            };
            let spec = Spec {
                output: p.output,
                screen: size,
                card: crate::render::Card {
                    rect: p.rect,
                    radius: Surface::Card.radius(),
                    fill: [0.0; 4],
                    blur: false,
                    closing: false,
                    lift: None,
                },
                region: vec![region],
                keyboard: KeyboardInteractivity::OnDemand,
            };
            tasks.push(follow(&mut p.strip, Some(spec), roles, closing_panels));
            i += 1;
        }
        if let Some(sc) = floating.scroll.as_mut() {
            let size = screen(sc.output);
            // Its screen gone, the session locked or the screen shared: it ends, saying why.
            let why = match (size, ended) {
                (None, _) => Some("its screen is gone"),
                (_, Some(why)) if !sc.saving => Some(why),
                _ => None,
            };
            if why.is_some() {
                sc.stop.cancel();
            }
            let size = size.filter(|_| why.is_none());
            let spec = size.filter(|_| !sc.saving).map(|size| Spec {
                output: sc.output,
                screen: size,
                card: crate::render::Card {
                    rect: sc.card,
                    radius: Surface::Sheet.radius(),
                    fill: look.0,
                    blur: look.1,
                    closing: false,
                    lift: None,
                },
                region: vec![region_of(sc.card)],
                // Esc and Enter once it is clicked; until then the keys stay with the window
                // being scrolled (`floating_input`).
                keyboard: KeyboardInteractivity::OnDemand,
            });
            tasks.push(follow(&mut sc.strip, spec, roles, closing_panels));
            if let Some(why) = why {
                floating.scroll = None;
                tasks.push(Task::done(Message::Failed(
                    "Scrolling capture ended".into(),
                    why.into(),
                )));
            }
        }
        Task::batch(tasks)
    }

    /// Why a scrolling capture under way ends now: the session locked, or the screen shared
    /// with an app, mirrored or recorded. Not Hyprland's `screencast`, which the capture's own
    /// screen copying starts (its screenshare sessions count every client that copies the
    /// screen for over a second).
    fn scroll_refused(&self) -> Option<&'static str> {
        if self.live.locked {
            Some("the session was locked")
        } else if !self.privacy.screen.is_empty()
            || self.hypr.mirrored
            || self.hypr.recording.is_some()
        {
            Some("the screen is being shared")
        } else {
            None
        }
    }

    /// A pointer or key event on a floating card's surface: a pin is moved, sized, closed or
    /// copied here; what its view's controls take goes to them.
    pub(crate) fn floating_input(
        &mut self,
        id: SurfaceId,
        event: &Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Task<Message> {
        use keyboard::Event as K;
        use mouse::Event as M;
        // The surface's view marks itself for what changes only it (a control's look).
        self.touched = Touched::NONE;
        let screen = |app: &App, o: OutputId| app.output(o).map(|o| o.size);
        let Some(i) = self
            .floating
            .pins
            .iter()
            .position(|p| p.strip.as_ref().is_some_and(|s| s.id == id))
        else {
            // The scrolling capture's card, once clicked: Esc cancels, Enter saves.
            if let Event::Keyboard(K::KeyPressed {
                key: keyboard::Key::Named(named),
                ..
            }) = event
            {
                return match named {
                    keyboard::key::Named::Escape => self.scroll_cancel(),
                    keyboard::key::Named::Enter => self.scroll_save(),
                    _ => Task::none(),
                };
            }
            if matches!(event, Event::Keyboard(_)) {
                return Task::none();
            }
            return self.view_input(id, event, at);
        };
        let Some(size) = screen(self, self.floating.pins[i].output) else {
            return Task::none();
        };
        let point = at.map(|a| (a.x, a.y));
        let p = &mut self.floating.pins[i];
        let n = p.n;
        let moved = Touched::SURFACES | Touched::PANELS;
        match event {
            Event::Mouse(M::CursorMoved { .. } | M::CursorEntered) => {
                if let (Some((gx, gy)), Some((x, y))) = (p.grab, point) {
                    p.rect = whole(kept_on(Rect::new(x - gx, y - gy, p.rect.w, p.rect.h), size));
                    self.touched = moved;
                    return Task::none();
                }
                let on = point.is_some_and(|a| contains(p.rect, a));
                if on != p.pointer {
                    p.pointer = on;
                    self.touched = Touched::PANELS;
                }
            }
            Event::Mouse(M::CursorLeft) => {
                if p.pointer {
                    p.pointer = false;
                    self.touched = Touched::PANELS;
                }
            }
            Event::Mouse(M::ButtonPressed(mouse::Button::Left)) => {
                if let Some((x, y)) = point
                    && !p.through
                    && contains(p.rect, (x, y))
                    && !contains(controls_at(p.rect.w), (x - p.rect.x, y - p.rect.y))
                {
                    p.grab = Some((x - p.rect.x, y - p.rect.y));
                    return Task::none();
                }
            }
            Event::Mouse(M::ButtonReleased(mouse::Button::Left)) if p.grab.is_some() => {
                p.grab = None;
                return Task::none();
            }
            Event::Mouse(M::WheelScrolled { delta }) => {
                if let Some(a) = point.filter(|_| !p.through) {
                    p.rect = sized(p.rect, *delta, a, size);
                    self.touched = moved;
                }
                return Task::none();
            }
            Event::Keyboard(K::Entered | K::Left) => {
                p.keys = matches!(event, Event::Keyboard(K::Entered));
                self.touched = Touched::PANELS;
                return Task::none();
            }
            Event::Keyboard(K::KeyPressed {
                key: keyboard::Key::Named(keyboard::key::Named::Escape),
                ..
            }) => return self.unpin(n),
            Event::Keyboard(K::KeyPressed {
                key: keyboard::Key::Character(c),
                modifiers,
                ..
            }) if modifiers.control() && c.eq_ignore_ascii_case("c") => {
                return self.copy_pin(n);
            }
            // Its other keys do nothing (a view's unused keys go to the open panel's handler).
            Event::Keyboard(_) => return Task::none(),
            _ => {}
        }
        self.view_input(id, event, at)
    }

    /// `event` for the view on surface `id` (its controls' hover and press).
    fn view_input(
        &mut self,
        id: SurfaceId,
        event: &Event,
        at: Option<kestrel_runtime::Point>,
    ) -> Task<Message> {
        Task::batch(
            self.panel_host
                .input(id, event, at)
                .into_iter()
                .map(Task::done),
        )
    }

    /// The picture file `file` pinned on top: read off the UI thread (`pinned`).
    pub(crate) fn pin_file(&mut self, file: String) -> Task<Message> {
        self.touched = Touched::NONE;
        // A pin is never larger than its screen: a larger picture (a scrolling capture is
        // tens of thousands of rows, past what a GPU texture holds) is made that size once.
        let most = self.outputs.iter().fold((1u32, 1u32), |(w, h), o| {
            (
                w.max(o.size.width.ceil() as u32),
                h.max(o.size.height.ceil() as u32),
            )
        });
        Task::perform(
            async move {
                let path = file.clone();
                let read = tokio::task::spawn_blocking(move || {
                    let mut img = image::open(&path)
                        .map_err(|e| format!("{path}: {e}"))?
                        .to_rgba8();
                    let (w, h) = img.dimensions();
                    if w > most.0 || h > most.1 {
                        let k = (f64::from(most.0) / f64::from(w))
                            .min(f64::from(most.1) / f64::from(h));
                        let (tw, th) = (
                            ((f64::from(w) * k).round() as u32).max(1),
                            ((f64::from(h) * k).round() as u32).max(1),
                        );
                        img = image::imageops::resize(
                            &img,
                            tw,
                            th,
                            image::imageops::FilterType::Triangle,
                        );
                    }
                    let (w, h) = img.dimensions();
                    crate::ui::picture_rgba(w, h, img.into_raw())
                        .ok_or_else(|| "the picture is empty".to_string())
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()));
                crate::panels::capture::Read(file, read)
            },
            |r| Message::Panel(capture(Capture::Pinned(r))),
        )
    }

    /// A picture read for a pin: pinned over where it was taken (the last region shot, at its
    /// size), else centred on the focused screen, fitted into half of it.
    pub(crate) fn pinned(&mut self, r: crate::panels::capture::Read) -> Task<Message> {
        let crate::panels::capture::Read(file, read) = r;
        let picture = match read {
            Ok(p) => p,
            Err(why) => return Task::done(Message::Failed("Not pinned".into(), why)),
        };
        let (w, h) = (picture.width() as f32, picture.height() as f32);
        let in_place = self
            .floating
            .last_shot
            .as_ref()
            .filter(|(path, ..)| path.as_os_str() == file.as_str())
            .and_then(|(_, monitor, a)| {
                let o = self.outputs.iter().find(|o| &o.name == monitor)?;
                Some((o.id, o.size, Rect::new(a.x, a.y, a.w, a.h)))
            });
        let (output, size, rect) = match in_place {
            Some(p) => p,
            None => {
                let o = match self.focused() {
                    Ok(o) => o,
                    Err(why) => return Task::done(Message::Failed("Not pinned".into(), why)),
                };
                let s = o.size;
                let (mw, mh) = min_size();
                let k = (s.width / 2.0 / w)
                    .min(s.height / 2.0 / h)
                    .min(1.0)
                    .max((mw / w).max(mh / h));
                let (pw, ph) = (w * k, h * k);
                let rect = Rect::new((s.width - pw) / 2.0, (s.height - ph) / 2.0, pw, ph);
                (o.id, s, rect)
            }
        };
        let f = &mut self.floating;
        f.next += 1;
        f.pins.push(Pin {
            n: f.next,
            picture,
            output,
            rect: whole(kept_on(rect, size)),
            through: false,
            pointer: false,
            keys: false,
            grab: None,
            strip: None,
        });
        self.touched = Touched::SURFACES | Touched::PANELS;
        Task::none()
    }

    /// Pin `n` closed.
    pub(crate) fn unpin(&mut self, n: u64) -> Task<Message> {
        let Some(i) = self.floating.pins.iter().position(|p| p.n == n) else {
            return Task::none();
        };
        let p = self.floating.pins.remove(i);
        self.touched = Touched::SURFACES | Touched::PANELS;
        p.strip
            .map_or_else(Task::none, |s| gone(s, &mut self.closing_panels))
    }

    /// Pin `n`'s pointer passes through it to what is under it, or no longer.
    pub(crate) fn pass_through(&mut self, n: u64) -> Task<Message> {
        if let Some(p) = self.floating.pins.iter_mut().find(|p| p.n == n) {
            p.through = !p.through;
            p.grab = None;
        }
        self.touched = Touched::SURFACES | Touched::PANELS;
        Task::none()
    }

    /// Pin `n`'s picture copied (as a PNG, off the UI thread).
    fn copy_pin(&mut self, n: u64) -> Task<Message> {
        let Some(picture) = self
            .floating
            .pins
            .iter()
            .find(|p| p.n == n)
            .map(|p| p.picture.clone())
        else {
            return Task::none();
        };
        Task::perform(
            async move {
                let png = tokio::task::spawn_blocking(move || {
                    picture
                        .encode_png()
                        .map_err(|e| format!("the picture could not be encoded: {e}"))
                })
                .await
                .unwrap_or_else(|e| Err(e.to_string()))?;
                services::clipboard::copy(&["image/png"], png)
                    .await
                    .map_err(|_| "the clipboard did not take it".to_string())
            },
            |r| match r {
                Ok(()) => Message::Batch(Vec::new()),
                Err(why) => Message::Failed("Not copied".into(), why),
            },
        )
    }

    /// The scrolling capture of the part `area` of screen `monitor` (`screen` its logical
    /// size) starts; one under way ends first.
    pub(crate) fn scroll_start(
        &mut self,
        monitor: String,
        area: Area,
        screen: (f32, f32),
    ) -> Task<Message> {
        let ended = self.scroll_cancel();
        let fail = |why: String| Task::done(Message::Failed("No scrolling capture".into(), why));
        let Some(output) = self
            .outputs
            .iter()
            .find(|o| o.name == monitor)
            .map(|o| o.id)
        else {
            return Task::batch([ended, fail(format!("the screen {monitor} is gone"))]);
        };
        let Some(card) = scroll_card(area, screen) else {
            return Task::batch([
                ended,
                fail("the part leaves no room beside it for its Cancel and Save".into()),
            ]);
        };
        let stop = match Stop::new() {
            Ok(s) => s,
            Err(why) => return Task::batch([ended, fail(why)]),
        };
        let f = &mut self.floating;
        f.next += 1;
        let n = f.next;
        let part = (
            area.x.round() as i32,
            area.y.round() as i32,
            area.w.round() as i32,
            area.h.round() as i32,
        );
        let follow = services::screenshot::scrolling(monitor, part, stop.clone());
        f.scroll = Some(Scroll {
            n,
            stop,
            output,
            card,
            going: None,
            saving: false,
            strip: None,
        });
        self.touched = Touched::SURFACES | Touched::PANELS;
        Task::batch([
            ended,
            Task::stream(follow).map(move |s| Message::Panel(capture(Capture::Scrolled(n, s)))),
        ])
    }

    /// How scrolling capture `n` goes; its picture, once saved, goes the way every screenshot
    /// goes (copied, saved, its card: `shot_taken`).
    pub(crate) fn scrolled(&mut self, n: u64, s: Scrolled) -> Task<Message> {
        let Some(sc) = self.floating.scroll.as_mut().filter(|sc| sc.n == n) else {
            self.touched = Touched::NONE;
            return Task::none();
        };
        match s {
            Scrolled::Going {
                width,
                height,
                lost,
                full,
            } => {
                sc.going = Some((width, height, lost, full));
                self.touched = Touched::PANELS;
                Task::none()
            }
            Scrolled::Done(shot) => {
                let ended = self.scroll_drop();
                Task::batch([ended, super::capture::saved_shot(shot)])
            }
            Scrolled::Failed(why) => {
                let ended = self.scroll_drop();
                Task::batch([
                    ended,
                    Task::done(Message::Failed("No scrolling capture".into(), why)),
                ])
            }
        }
    }

    /// The scrolling capture's Save: its card goes now, the picture follows (`scrolled`).
    pub(crate) fn scroll_save(&mut self) -> Task<Message> {
        if let Some(sc) = self.floating.scroll.as_mut() {
            sc.stop.save();
            sc.saving = true;
        }
        self.touched = Touched::SURFACES | Touched::PANELS;
        Task::none()
    }

    /// The scrolling capture under way ends with nothing.
    pub(crate) fn scroll_cancel(&mut self) -> Task<Message> {
        if let Some(sc) = self.floating.scroll.as_ref() {
            sc.stop.cancel();
        }
        self.scroll_drop()
    }

    /// The scrolling capture's state and card go.
    fn scroll_drop(&mut self) -> Task<Message> {
        let Some(sc) = self.floating.scroll.take() else {
            return Task::none();
        };
        self.touched = Touched::SURFACES | Touched::PANELS;
        sc.strip
            .map_or_else(Task::none, |s| gone(s, &mut self.closing_panels))
    }
}

/// `r` sized by a scroll at `(ax, ay)` (up: larger), around that point: a touchpad's pixels
/// move its bottom edge as far, a wheel's notch is a tenth; never smaller than its controls
/// need nor larger than its screen `s`.
fn sized(r: Rect, delta: mouse::ScrollDelta, (ax, ay): (f32, f32), s: Size) -> Rect {
    let k = match delta {
        mouse::ScrollDelta::Lines { y, .. } => NOTCH.powf(y),
        mouse::ScrollDelta::Pixels { y, .. } => (r.h + y) / r.h.max(1.0),
    };
    let (mw, mh) = min_size();
    let least = (mw / r.w).max(mh / r.h);
    let most = (s.width / r.w).min(s.height / r.h).max(least);
    let k = k.clamp(least, most);
    let out = Rect::new(ax - (ax - r.x) * k, ay - (ay - r.y) * k, r.w * k, r.h * k);
    whole(kept_on(out, s))
}

/// Pin `n`'s view: its picture whole at its size, its edge (the keyboard's while it has it),
/// and its controls while the pointer is on it or it lets the pointer through.
pub(crate) fn pin_view(app: &App, n: u64) -> View {
    let Some(p) = app.floating.pins.iter().find(|p| p.n == n) else {
        return kestrel_ui::el();
    };
    let s = app.scheme;
    let edge = if p.keys { tok::KEY_EDGE } else { tok::OUTLINE };
    let shape = Shape::Of(Surface::Card);
    let mut v = kestrel_ui::el()
        .w_full()
        .h_full()
        .child(
            kestrel_ui::image(p.picture.clone())
                .w_full()
                .h_full()
                .shaped(shape),
        )
        .child(
            kestrel_ui::el()
                .layer()
                .shaped(shape)
                .border(tok::HAIR, rgba(s.ink.scale_alpha(edge))),
        );
    if p.pointer || p.through {
        let toggle = ui::segments(
            s,
            Height::Control,
            vec![(
                Seg::Glyph(Icon::Mouse),
                p.through,
                capture(Capture::PassThrough(n)),
            )],
        );
        let close = ui::glyph_button(
            s,
            Icon::X,
            Height::Control,
            Some(capture(Capture::Unpin(n))),
        );
        let controls = ui::row(Space::Tight)
            .key("controls")
            .inset(Space::Tight, Space::Tight)
            .center_cross()
            .shaped(Shape::Sized(Height::Row))
            .fill(rgba(s.menu()))
            .child(toggle)
            .child(close);
        v = v.child(
            ui::row(Space::None)
                .layer()
                .inset(Space::Related, Space::Related)
                .start_cross()
                .child(kestrel_ui::el().grow())
                .child(controls),
        );
    }
    v
}

/// The scrolling capture's card: the picture's size so far (or why nothing is added), then
/// Cancel and Save.
pub(crate) fn scroll_view(app: &App) -> View {
    let Some(sc) = app.floating.scroll.as_ref() else {
        return kestrel_ui::el();
    };
    let s = app.scheme;
    let lead = match sc.going {
        Some((_, _, true, _)) => ui::text_cut(s, "Too far to join", Role::Body, Ink::Primary),
        Some((_, _, _, true)) => ui::text_cut(s, "At its size limit", Role::Body, Ink::Primary),
        Some((w, h, ..)) => ui::figures(s, &ui::fmt::dimensions(w, h), Role::Body, Ink::Primary),
        None => kestrel_ui::el(),
    };
    let ready = sc.going.is_some_and(|(_, h, ..)| h > 0);
    // The hairline sheet's edge, as Command's and the banner's (its card has none of its own).
    ui::row(Space::Related)
        .w_full()
        .h_full()
        .inset(Space::Tight, Space::Tight)
        .center_cross()
        .shaped(Shape::Of(Surface::Sheet))
        .border(tok::HAIR, rgba(s.ink.scale_alpha(tok::OUTLINE)))
        .child(
            ui::row(Space::None)
                .grow()
                .inset(Space::Related, Space::None)
                .child(lead),
        )
        .child(ui::button(
            s,
            "Cancel",
            Kind::Ghost,
            None,
            true,
            capture(Capture::ScrollCancel),
        ))
        .child(ui::button(
            s,
            "Save",
            Kind::Primary,
            None,
            ready,
            capture(Capture::ScrollSave),
        ))
}

#[cfg(test)]
impl App {
    /// A pin of `picture` with the pointer and the keyboard on it, and a scrolling capture
    /// going and then lost, for the screen pictures (`screens`): each its name, its view and
    /// its card's size. Taken out again after.
    pub(crate) fn floating_shots(
        &mut self,
        picture: crate::ui::Picture,
    ) -> Vec<(String, View, (f32, f32))> {
        let (w, h) = (picture.width() as f32, picture.height() as f32);
        self.floating.pins.push(Pin {
            n: 1,
            picture,
            output: OutputId::for_tests(0),
            rect: Rect::new(0.0, 0.0, w, h),
            through: false,
            pointer: true,
            keys: true,
            grab: None,
            strip: None,
        });
        let (sw, sh) = scroll_size();
        let Ok(stop) = Stop::new() else {
            self.floating = Floating::default();
            return Vec::new();
        };
        self.floating.scroll = Some(Scroll {
            n: 2,
            stop,
            output: OutputId::for_tests(0),
            card: Rect::new(0.0, 0.0, sw, sh),
            going: Some((1200, 4380, false, false)),
            saving: false,
            strip: None,
        });
        let mut out = vec![
            ("capture-pin".to_string(), pin_view(self, 1), (w, h)),
            ("capture-scrolling".to_string(), scroll_view(self), (sw, sh)),
        ];
        if let Some(s) = self.floating.scroll.as_mut() {
            s.going = Some((1200, 4380, true, false));
        }
        out.push((
            "capture-scrolling-lost".to_string(),
            scroll_view(self),
            (sw, sh),
        ));
        self.floating = Floating::default();
        out
    }
}
