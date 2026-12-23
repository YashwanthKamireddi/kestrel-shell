//! Choosing a part of the screen for a screenshot or a recording, kestrel's own (in place of
//! slurp and hyprshot). Over the live screen, as macOS's (Cmd+Shift+4) and slurp do it: what
//! is under the shade stays live, so switching workspaces while choosing shows the new one at
//! once and its windows can be picked (a frozen picture, as GNOME's, kept showing the old
//! workspace after a switch: the shell looked frozen, a report 2026-11-24), and it opens
//! without capturing the screen first. The picture is taken once the picker is gone from the
//! screen (`App::shoot_area`). A drag marks a region, or the window under the pointer lights
//! up and a click takes it; Esc cancels. Everything outside the choice is shaded, the choice
//! has an accent outline and its size in pixels under it.
//!
//! The same picker picks a colour (`colour`): there the screen is frozen, since the colour
//! must be exactly what was on it.
//!
//! It is a panel (`PanelKind::Picker`) covering its whole screen, so it shows on its first
//! frame like every panel; the app handles its pointer and keys itself (`App::picker_input`).

pub mod colour;

use crate::services::hyprland;
use crate::theme::{Color, tok};

/// What is chosen: a dragged region, or a window.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Region,
    Window,
}

/// What the choice is for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Purpose {
    /// A screenshot: copied, and saved too unless `copy_only`.
    Shot { copy_only: bool },
    /// A recording, with the sound of this PipeWire node if any.
    Record { audio: Option<String> },
    /// The text in the part chosen, read and copied (`kestrel pick text`).
    Text,
    /// The QR code in the part chosen, read and copied (`kestrel pick qr`).
    Qr,
    /// The part followed while the user scrolls it, joined into one screenshot (`app::floating`).
    Scroll,
    /// What an app may share (the screen-share portal's question `id`, `ipc::answer`): a
    /// window (a click on it), a region (a drag) or the whole screen (a click where no window
    /// is). `windows`: the portal's handle for each window, by Hyprland address; `token`: the
    /// app may share it again without asking.
    Share {
        id: u64,
        windows: Vec<(u64, u32)>,
        token: bool,
    },
    /// A screenshot an app asked for (the screenshot portal's question `id`,
    /// `services::screenshot_portal`): saved, and the file is the answer; nothing copied.
    Portal { id: u64 },
}

/// A box on the screen, in logical pixels from its top-left corner.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Area {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Area {
    fn contains(&self, (x, y): (f32, f32)) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }

    /// Clipped to a screen `w` × `h`; none when nothing of it is left.
    fn on_screen(self, (w, h): (f32, f32)) -> Option<Area> {
        let x0 = self.x.max(0.0);
        let y0 = self.y.max(0.0);
        let x1 = (self.x + self.w).min(w);
        let y1 = (self.y + self.h).min(h);
        (x1 > x0 && y1 > y0).then_some(Area {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        })
    }
}

/// What the picker opens with: what it is for, on which screen, and what can be picked there.
pub struct Ready {
    pub mode: Mode,
    pub purpose: Purpose,
    /// The output ("eDP-1").
    pub monitor: String,
    /// The compositor's state read just now: where the windows are (positions change without
    /// an event, so the shell's copy can be stale) and where the screen sits.
    pub hypr: Option<hyprland::State>,
    /// A screenshot asked for over one of kestrel's own panels: the screen taken with the
    /// panel on it, before the picker takes the panel's place (`Picking::frozen`).
    pub frozen: Option<crate::services::screenshot::Shot>,
    /// `frozen` shows a private panel (Command, a prompt: `App::panel_private`), so the picker
    /// showing it is private too (`Picking::private`).
    pub private: bool,
}

impl std::fmt::Debug for Ready {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ready")
            .field("mode", &self.mode)
            .field("monitor", &self.monitor)
            .field("frozen", &self.frozen.as_ref().map(|s| (s.width, s.height)))
            .finish_non_exhaustive()
    }
}

/// A choice under way.
pub struct Picking {
    pub mode: Mode,
    pub purpose: Purpose,
    /// The output ("eDP-1").
    pub monitor: String,
    /// The screen's logical size.
    pub screen: (f32, f32),
    /// Its top-left corner in the compositor's layout (a recording's place is given in it).
    pub origin: (f32, f32),
    /// Its buffer pixels per logical pixel (for the size shown under the choice).
    pub scale: f32,
    /// The screen as it was with a panel of kestrel's open, when the screenshot was asked for
    /// over it: shown under the choice and cut from, since the picker takes the panel's place
    /// (the launcher could not be in a screenshot: it closed for the picker, a report
    /// 2026-11-25). Otherwise none: the choice is over the live screen.
    pub frozen: Option<std::sync::Arc<kestrel_scene::tiny_skia::Pixmap>>,
    /// `frozen` shows a private panel as the user saw it: the picker is on the private layer, out of
    /// screen shares, as that panel was (`App::panel_private`).
    pub private: bool,
    /// The windows that can be picked, the one in front first, clipped to the screen, with
    /// their Hyprland addresses.
    windows: Vec<(Area, String)>,
    /// Where the drag started, while the button is held.
    anchor: Option<(f32, f32)>,
    /// Where the pointer is (none until it moves over the picker).
    pointer: Option<(f32, f32)>,
    /// Hyprland's state could not be read when the picker opened: no windows to snap to, said
    /// at the bottom (snapping just didn't work, unsaid: QA 2026-12-05), until a later read.
    blind: bool,
    /// The part of this screen last chosen (`State::last_of`): R takes it again.
    pub last: Option<Area>,
}

impl Picking {
    /// From the screen's logical size and the compositor's state.
    pub fn new(ready: Ready, screen: (f32, f32)) -> Picking {
        let mut p = Picking {
            mode: ready.mode,
            purpose: ready.purpose,
            monitor: ready.monitor,
            screen,
            origin: (0.0, 0.0),
            scale: 1.0,
            frozen: None,
            private: ready.private,
            windows: Vec::new(),
            anchor: None,
            pointer: None,
            blind: false,
            last: None,
        };
        match &ready.hypr {
            Some(h) => p.follow(h),
            None => {
                log::error!("picker: Hyprland's state can't be read; no windows to snap to");
                p.blind = true;
            }
        }
        p
    }

    /// The compositor's state changed (a workspace switched under the picker, a window
    /// moved): what can be picked follows it.
    pub fn follow(&mut self, hypr: &hyprland::State) {
        self.blind = false;
        self.origin = hypr
            .origins
            .iter()
            .find(|(n, _)| *n == self.monitor)
            .map_or(self.origin, |(_, o)| *o);
        self.scale = hypr
            .scales
            .iter()
            .find(|(n, _)| *n == self.monitor)
            .map_or(self.scale, |(_, s)| *s);
        self.windows = windows(hypr, &self.monitor, self.screen);
    }

    /// What is chosen now: the region being dragged (none before the drag), or the window
    /// under the pointer. On whole logical pixels (the picture is cut on the nearest buffer
    /// pixels, `pixels`).
    pub fn chosen(&self) -> Option<Area> {
        let area = match self.mode {
            Mode::Region => {
                let ((ax, ay), (px, py)) = (self.anchor?, self.pointer?);
                Area {
                    x: ax.min(px),
                    y: ay.min(py),
                    w: (ax - px).abs(),
                    h: (ay - py).abs(),
                }
            }
            Mode::Window if self.dragged() => {
                let ((ax, ay), (px, py)) = (self.anchor?, self.pointer?);
                Area {
                    x: ax.min(px),
                    y: ay.min(py),
                    w: (ax - px).abs(),
                    h: (ay - py).abs(),
                }
            }
            Mode::Window => {
                let at = self.pointer?;
                match self.windows.iter().find(|(w, _)| w.contains(at)) {
                    Some((w, _)) => *w,
                    // Sharing, a click where no window is shares the whole screen: shown so.
                    None if self.sharing() => Area {
                        x: 0.0,
                        y: 0.0,
                        w: self.screen.0,
                        h: self.screen.1,
                    },
                    None => return None,
                }
            }
        };
        let snap = f32::round;
        let x = snap(area.x);
        let y = snap(area.y);
        Area {
            x,
            y,
            w: snap(area.x + area.w) - x,
            h: snap(area.y + area.h) - y,
        }
        .on_screen(self.screen)
    }
}

impl Picking {
    /// It picks what to share (a click on a window, a drag, or the desktop).
    pub fn sharing(&self) -> bool {
        matches!(self.purpose, Purpose::Share { .. })
    }

    /// Sharing, the button held and moved past a click: a region is being drawn.
    fn dragged(&self) -> bool {
        match (self.sharing(), self.anchor, self.pointer) {
            (true, Some((ax, ay)), Some((px, py))) => {
                (ax - px).abs() >= MIN_DRAG || (ay - py).abs() >= MIN_DRAG
            }
            _ => false,
        }
    }

    /// The window under the pointer: its Hyprland address.
    fn window_at(&self) -> Option<&str> {
        let at = self.pointer?;
        self.windows
            .iter()
            .find(|(w, _)| w.contains(at))
            .map(|(_, a)| a.as_str())
    }
}

/// `a` (logical pixels) in the pixels of a picture `scale` times the screen's size: x, y,
/// width, height.
pub fn pixels(a: Area, scale: f32) -> (u32, u32, u32, u32) {
    let px = |v: f32| (v * scale).round().max(0.0) as u32;
    (px(a.x), px(a.y), px(a.w), px(a.h))
}

/// The windows on `monitor` as you see them, the one in front first: a special workspace's
/// shown over it (the scratchpad) before its own workspace's; on each, a fullscreen window
/// alone (it covers the rest), else the floating ones over the tiled, each by when it last had
/// the focus.
fn windows(hypr: &hyprland::State, monitor: &str, screen: (f32, f32)) -> Vec<(Area, String)> {
    let special = hypr
        .special
        .iter()
        .find(|(m, _)| m == monitor)
        .map(|(_, name)| name.as_str());
    fn order(mut on: Vec<&hyprland::Window>) -> Vec<&hyprland::Window> {
        if let Some(full) = on
            .iter()
            .filter(|w| w.fullscreen == 2)
            .min_by_key(|w| w.focus)
        {
            on = vec![*full];
        }
        on.sort_by_key(|w| (!w.floating, w.focus));
        on
    }
    let scratch = special.map(|n| hypr.windows.iter().filter(|w| w.special == n).collect());
    let own = hypr
        .active_on(monitor)
        .map(|ws| hypr.windows.iter().filter(|w| w.workspace == ws).collect());
    scratch
        .into_iter()
        .chain(own)
        .flat_map(order)
        .filter_map(|w| {
            Area {
                x: w.x,
                y: w.y,
                w: w.w,
                h: w.h,
            }
            .on_screen(screen)
            .map(|a| (a, w.address.clone()))
        })
        .collect()
}

/// What the open picker chooses.
pub enum Choosing {
    /// A part of the screen, over the live screen.
    Area(Picking),
    /// A colour, on the screen's frozen picture.
    Colour(colour::Sampling),
}

#[derive(Default)]
pub struct State {
    pub choosing: Option<Choosing>,
    /// The part of each screen last chosen (its name, the part): R takes it again.
    last: Vec<(String, Area)>,
}

impl State {
    /// A part of `monitor` chosen: R takes it again next time (Omarchy's "last region").
    pub fn remember(&mut self, monitor: &str, a: Area) {
        self.last.retain(|(m, _)| m != monitor);
        self.last.push((monitor.to_string(), a));
    }

    /// The part of `monitor` last chosen.
    pub fn last_of(&self, monitor: &str) -> Option<Area> {
        self.last
            .iter()
            .find(|(m, _)| m == monitor)
            .map(|(_, a)| *a)
    }

    /// The app's question this choice answers, if it is one (the screenshot portal's: a part
    /// of the screen or a colour).
    pub fn asked(&self) -> Option<u64> {
        match &self.choosing {
            Some(Choosing::Area(p)) => match p.purpose {
                Purpose::Portal { id } => Some(id),
                _ => None,
            },
            Some(Choosing::Colour(c)) => c.portal,
            None => None,
        }
    }

    pub fn area(&self) -> Option<&Picking> {
        match &self.choosing {
            Some(Choosing::Area(p)) => Some(p),
            _ => None,
        }
    }

    pub fn area_mut(&mut self) -> Option<&mut Picking> {
        match &mut self.choosing {
            Some(Choosing::Area(p)) => Some(p),
            _ => None,
        }
    }

    pub fn colour(&self) -> Option<&colour::Sampling> {
        match &self.choosing {
            Some(Choosing::Colour(c)) => Some(c),
            _ => None,
        }
    }
}

/// What a pointer or key event on the picker comes to.
#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Nothing for the app (its look may have changed: shown at the next commit).
    Stay,
    Cancel,
    /// This part of the screen is chosen.
    Done(Area),
    /// Sharing: this window (its Hyprland address).
    Window(String),
    /// Sharing: the whole screen.
    Screen,
}

/// A region smaller than this either way is a click, not a choice.
const MIN_DRAG: f32 = 4.0;

/// A pointer or key event at `at` (surface coordinates: the screen's).
pub fn input(
    st: &mut State,
    event: &kestrel_runtime::Event,
    at: Option<kestrel_runtime::Point>,
) -> Outcome {
    use kestrel_runtime::keyboard::{self, Key, key::Named};
    use kestrel_runtime::mouse::{self, Button};
    let Some(p) = st.area_mut() else {
        return Outcome::Cancel;
    };
    if let Some(at) = at {
        p.pointer = Some((at.x, at.y));
    }
    if p.sharing() {
        return share_input(p, event);
    }
    match event {
        kestrel_runtime::Event::Mouse(mouse::Event::ButtonPressed(Button::Left)) => match p.mode {
            Mode::Region => {
                p.anchor = p.pointer;
                Outcome::Stay
            }
            Mode::Window => p.chosen().map_or(Outcome::Stay, Outcome::Done),
        },
        kestrel_runtime::Event::Mouse(mouse::Event::ButtonReleased(Button::Left))
            if p.mode == Mode::Region =>
        {
            match p.chosen() {
                Some(a) if a.w >= MIN_DRAG && a.h >= MIN_DRAG => Outcome::Done(a),
                _ => {
                    p.anchor = None;
                    Outcome::Stay
                }
            }
        }
        kestrel_runtime::Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => match key {
            Key::Named(Named::Escape) => Outcome::Cancel,
            Key::Named(Named::Enter) if p.mode == Mode::Window => {
                p.chosen().map_or(Outcome::Stay, Outcome::Done)
            }
            // The part chosen last time, again (a screenshot of the same place: Omarchy's R).
            Key::Character(c) if p.mode == Mode::Region && c.eq_ignore_ascii_case("r") => {
                p.last.map_or(Outcome::Stay, Outcome::Done)
            }
            _ => Outcome::Stay,
        },
        _ => Outcome::Stay,
    }
}

/// Sharing: press and release pick; a drag is a region, a click a window or the screen.
fn share_input(p: &mut Picking, event: &kestrel_runtime::Event) -> Outcome {
    use kestrel_runtime::keyboard::{self, Key, key::Named};
    use kestrel_runtime::mouse::{self, Button};
    match event {
        kestrel_runtime::Event::Mouse(mouse::Event::ButtonPressed(Button::Left)) => {
            p.anchor = p.pointer;
            Outcome::Stay
        }
        kestrel_runtime::Event::Mouse(mouse::Event::ButtonReleased(Button::Left)) => {
            if p.dragged() {
                return match p.chosen() {
                    Some(a) if a.w >= MIN_DRAG && a.h >= MIN_DRAG => Outcome::Done(a),
                    _ => {
                        p.anchor = None;
                        Outcome::Stay
                    }
                };
            }
            p.anchor = None;
            // Drawing part of the screen, a click is not a choice.
            if p.mode == Mode::Region {
                return Outcome::Stay;
            }
            match p.window_at() {
                Some(a) => Outcome::Window(a.to_string()),
                None => Outcome::Screen,
            }
        }
        kestrel_runtime::Event::Keyboard(keyboard::Event::KeyPressed { key, .. }) => match key {
            Key::Named(Named::Escape) => Outcome::Cancel,
            Key::Named(Named::Enter) if p.mode == Mode::Region => Outcome::Stay,
            Key::Named(Named::Enter) => match p.window_at() {
                Some(a) => Outcome::Window(a.to_string()),
                None => Outcome::Screen,
            },
            _ => Outcome::Stay,
        },
        _ => Outcome::Stay,
    }
}

/// The outline's width.
const OUTLINE: f32 = 2.0;
/// The size tag's room under the choice: at least this wide, so a narrow choice keeps it whole.
const TAG_W: f32 = 160.0;

/// The live screen, shaded outside the choice, the choice outlined with its size under it; or
/// the colour picker (`colour::core_view`).
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use crate::ui::core::{figures, rgba};
    use kestrel_ui::el;
    if let Some(c) = p.picker.colour() {
        return colour::core_view(cx.scheme, c);
    }
    let Some(p) = p.picker.area() else {
        return el();
    };
    let s = cx.scheme;
    let (w, h) = p.screen;
    let chosen = p.chosen();
    let shade = rgba(Color::BLACK.scale_alpha(tok::SHADE));
    // Four strips around the choice; with none yet, the top one is empty and the bottom one
    // covers the screen (the same four elements throughout, changed in place).
    let a = chosen.unwrap_or_default();
    // The shade's strips follow the pointer.
    let strip = |key: &str, x: f32, y: f32, sw: f32, sh: f32| {
        el().key(key)
            .layer()
            .at(x, y)
            .size(sw.max(0.0), sh.max(0.0))
            .fill(shade)
    };
    let mut view = el().size(w, h);
    if let Some(f) = &p.frozen {
        view = view.child(kestrel_ui::image(f.clone()).size(w, h));
    }
    let mut view = view
        .child(strip("above", 0.0, 0.0, w, a.y))
        .child(strip("below", 0.0, a.y + a.h, w, h - a.y - a.h))
        .child(strip("left", 0.0, a.y, a.x, a.h))
        .child(strip("right", a.x + a.w, a.y, w - a.x - a.w, a.h));
    // Windows can't be picked (Hyprland's state was not read): why, once, at the bottom (a
    // failed state says why). No instructions: what a click, a drag and Esc do is not written
    // (no hint text, DESIGN-SYSTEM §8).
    if p.blind && p.mode == Mode::Window {
        let tag_h = tok::H_SMALL;
        view = view.child(
            el().key("why")
                .layer()
                .at(0.0, h - tag_h - tok::XL)
                .size(w, tag_h)
                .center()
                .child(
                    kestrel_ui::row()
                        .padding(tok::L, tok::XS)
                        .center_cross()
                        .radius(tok::FULL)
                        .fill(rgba(s.base))
                        .child(crate::ui::core::label(
                            "Hyprland didn’t say where the windows are",
                            crate::theme::text::SMALL,
                            s.ink,
                        )),
                ),
        );
    }
    if let Some(a) = chosen {
        view = view.child(
            el().key("outline")
                .layer()
                .at(a.x - OUTLINE, a.y - OUTLINE)
                .size(a.w + 2.0 * OUTLINE, a.h + 2.0 * OUTLINE)
                .border(OUTLINE, rgba(s.accent)),
        );
        let (_, _, pw, ph) = pixels(a, p.scale);
        let tag_h = tok::H_SMALL;
        // Sharing, a window or the screen is shared whole: its size says nothing; a drawn
        // region shows it.
        if p.sharing() && !p.dragged() {
            return view;
        }
        // Under the choice, or inside its bottom edge when the screen ends there.
        let below = a.y + a.h + OUTLINE + tok::M;
        let y = if below + tag_h <= h {
            below
        } else {
            (a.y + a.h - tag_h - tok::M).max(0.0)
        };
        let tw = a.w.max(TAG_W).min(w);
        let x = (a.x + a.w / 2.0 - tw / 2.0).clamp(0.0, w - tw);
        view = view.child(
            el().key("size")
                .layer()
                .at(x, y)
                .size(tw, tag_h)
                .center()
                .child(
                    kestrel_ui::row()
                        .padding(tok::M, tok::XS)
                        .center_cross()
                        .radius(tok::FULL)
                        .fill(rgba(s.base))
                        .child(figures(
                            format!("{pw} × {ph}"),
                            crate::theme::text::SMALL,
                            s.ink,
                            crate::theme::MEDIUM,
                        )),
                ),
        );
    }
    view
}

#[cfg(test)]
mod tests {
    use super::*;
    use kestrel_runtime::keyboard::{self, Key, Modifiers};

    /// R takes the part of the screen chosen last time on that screen, kept across pickers;
    /// with none yet it does nothing.
    #[test]
    fn r_takes_the_last_region_again() {
        let r = || {
            kestrel_runtime::Event::Keyboard(keyboard::Event::KeyPressed {
                key: Key::Character("r".into()),
                modifiers: Modifiers::empty(),
                text: None,
                repeat: false,
            })
        };
        let open = |st: &mut State| {
            let mut p = Picking::new(
                Ready {
                    mode: Mode::Region,
                    purpose: Purpose::Shot { copy_only: true },
                    monitor: "DP-1".into(),
                    hypr: None,
                    frozen: None,
                    private: false,
                },
                (1920.0, 1080.0),
            );
            p.last = st.last_of("DP-1");
            st.choosing = Some(Choosing::Area(p));
        };
        let mut st = State::default();
        open(&mut st);
        assert_eq!(input(&mut st, &r(), None), Outcome::Stay, "none chosen yet");
        let a = Area {
            x: 10.0,
            y: 20.0,
            w: 300.0,
            h: 200.0,
        };
        st.remember("DP-1", a);
        st.choosing = None;
        open(&mut st);
        assert_eq!(input(&mut st, &r(), None), Outcome::Done(a));
        assert_eq!(st.last_of("HDMI-A-1"), None, "another screen's own");
    }
}
