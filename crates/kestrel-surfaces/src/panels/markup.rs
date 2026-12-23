//! The screenshot editor (markup), as macOS's Markup, GNOME's annotations and KDE Spectacle's:
//! a screenshot opened from the island's card ("Edit"), drawn on with a pen, arrows, boxes, a
//! highlighter, words, pixelation, and cropped; then copied, saved over its file (or as a new
//! one in Pictures/Screenshots) or closed. A panel in the middle of the screen, whole on its
//! first frame like every panel.
//!
//! The marks are vectors in the picture's own pixels (`kestrel_scene::ink`) until the picture
//! is exported (`ink::compose`, off the UI thread). They are drawn on the panel's render thread
//! (`Content::Ink`): a pointer move while drawing appends one point and wakes that thread, and
//! nothing else (no view is built, nothing laid out: `App::markup_input`); the render thread
//! repaints the pixels around the stroke's tip.
//!
//! What the view shows is laid out from named measures here, so the pointer's place on the
//! picture is worked out from the same numbers (`Geometry`), never from a guess. Its toolbar is
//! the kit's segmented controls and its foot the one dialog foot (D7: the approved layout kept,
//! only its controls changed).
#![deny(clippy::disallowed_methods)]

use std::path::PathBuf;
use std::sync::Arc;

use kestrel_scene::ink::{self, Ink, Mark, P};

use crate::theme::{self, Color, Height, Role, Space, Surface, tok};
use crate::ui::{Icon, Kit, Picture, Seg, Shape};

/// The editor's padding (a panel's) and the room between its toolbar, picture and foot.
const PAD: f32 = Space::Inset.px();
const GAP: f32 = Space::Inset.px();
/// The toolbar's and the foot's height.
const BAR_H: f32 = Height::Control.px();

/// The narrowest the editor is: its toolbar's room.
const MIN_W: f32 = 640.0;
/// The lowest the picture's room is (a thin strip of a screenshot still gets room to write on).
const MIN_H: f32 = 240.0;
/// How much of the screen the editor may take, each way.
const SCREEN_SHARE: f32 = 0.86;

/// Line widths for a thin and a thick line, in the screen's logical pixels (the picture's pixels
/// are these times its scale).
const PEN: [f32; 2] = [3.0, 6.0];
const HIGHLIGHT: [f32; 2] = [16.0, 28.0];
/// Words' size, thin and thick.
const WORDS: [f32; 2] = [20.0, 32.0];
/// Pixelation's squares, thin and thick.
const BLOCK: [f32; 2] = [10.0, 18.0];
/// The least a crop keeps, each way (picture pixels).
const MIN_CROP: u32 = 4;

/// What the pointer does on the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Tool {
    #[default]
    Pen,
    Arrow,
    Rect,
    Highlight,
    Text,
    Pixelate,
    Crop,
}

/// The tools in the toolbar's order, with their icon and name.
const TOOLS: [(Tool, Icon, &str); 7] = [
    (Tool::Pen, Icon::Pencil, "pen"),
    (Tool::Arrow, Icon::ArrowOutward, "arrow"),
    (Tool::Rect, Icon::Square, "box"),
    (Tool::Highlight, Icon::Highlighter, "highlighter"),
    (Tool::Text, Icon::Type, "text"),
    (Tool::Pixelate, Icon::Blur, "pixelate"),
    (Tool::Crop, Icon::CropMarks, "crop"),
];

/// The colours marks can be: the shell's own red, yellow and green, its accent, white and
/// black. An accent that reads as one of the others (no colour in the wallpaper: near white; a
/// red wallpaper's red) gives its place to the shell's blue, so no two swatches look alike.
pub fn palette(s: theme::Scheme) -> [Color; 6] {
    let near = |a: Color, b: Color| (a.r - b.r).abs() + (a.g - b.g).abs() + (a.b - b.b).abs() < 0.3;
    let own = if [s.bad, s.warn, s.good, s.ink]
        .iter()
        .any(|c| near(*c, s.accent))
    {
        s.info
    } else {
        s.accent
    };
    [s.bad, s.warn, s.good, own, s.ink, s.base]
}

/// A crop: x, y, width, height in the picture's pixels.
pub type Crop = (u32, u32, u32, u32);

/// One state of the picture's edits: what undo and redo step between.
#[derive(Clone, Debug, Default)]
struct Snap {
    marks: Vec<Arc<Mark>>,
    crop: Option<Crop>,
}

/// A picture read for editing, with what it is shown at (made off the UI thread: `load`).
#[derive(Clone)]
pub struct Loaded {
    pub file: PathBuf,
    /// Its file is one of Pictures/Screenshots: Save writes over it.
    pub in_shots: bool,
    /// The picture at its own size (what is exported, and what pixelation averages).
    pub full: Picture,
    /// The picture at the size it is shown (resampled once, so it is sharp).
    pub shown: Picture,
    /// Shown pixels per picture pixel.
    pub k: f32,
    /// The picture's room in the editor (logical pixels).
    pub room: (f32, f32),
    /// Picture pixels per logical pixel of the screen it was taken on (its scale).
    pub unit: f32,
}

impl std::fmt::Debug for Loaded {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Loaded")
            .field("file", &self.file)
            .field("size", &(self.full.width(), self.full.height()))
            .finish_non_exhaustive()
    }
}

/// Words being typed on the picture.
#[derive(Clone, Debug)]
pub struct Typing {
    /// Where their line starts (top-left, picture pixels).
    pub at: P,
    pub value: String,
}

/// A picture being edited.
pub struct Editing {
    pub file: PathBuf,
    pub in_shots: bool,
    full: Picture,
    shown: Picture,
    /// The marks, shared with the render thread.
    pub ink: Arc<Ink>,
    k: f32,
    room: (f32, f32),
    unit: f32,
    /// Every state so far, and which one is shown (undo steps back, redo forward).
    history: Vec<Snap>,
    at: usize,
    pub tool: Tool,
    /// Which of `palette`'s colours.
    pub colour: usize,
    pub thick: bool,
    /// The pointer is held down drawing a mark.
    pub drawing: bool,
    pub typing: Option<Typing>,
}

#[derive(Default)]
pub struct State {
    pub editing: Option<Editing>,
}

#[derive(Clone, Debug)]
pub enum Message {
    Tool(Tool),
    Colour(usize),
    Thick(bool),
    Undo,
    Redo,
    /// The words being typed now read this.
    Typed(String),
    /// Enter in the words: they are put on the picture.
    TypedDone,
    Copy,
    /// Saved over its file (one of Pictures/Screenshots), else as a new one there.
    Save,
    /// Saved as a new file in Pictures/Screenshots, the old one kept.
    SaveNew,
}

/// `file` read and fitted into a screen `screen` big (logical pixels) whose scale is `unit`.
/// Blocking: off the UI thread.
pub fn load(file: PathBuf, screen: (f32, f32), unit: f32) -> Result<Loaded, String> {
    let img = image::open(&file)
        .map_err(|e| format!("{}: {e}", file.display()))?
        .to_rgba8();
    let (w, h) = img.dimensions();
    let unit = unit.max(0.5);
    let k = fit((w, h), room_on(screen), unit);
    let (sw, sh) = (
        ((w as f32 * k).round() as u32).max(1),
        ((h as f32 * k).round() as u32).max(1),
    );
    let small = image::imageops::resize(&img, sw, sh, image::imageops::FilterType::Triangle);
    let in_shots = file.parent().is_some_and(|d| d == shots_dir());
    let full = crate::ui::picture_rgba(w, h, img.into_raw()).ok_or("too big to edit")?;
    let shown = crate::ui::picture_rgba(sw, sh, small.into_raw()).ok_or("too big to edit")?;
    Ok(Loaded {
        file,
        in_shots,
        full,
        k: sw as f32 / w.max(1) as f32,
        shown,
        room: (
            (sw as f32).max(MIN_W - 2.0 * tok::PANEL_PAD),
            (sh as f32).max(MIN_H),
        ),
        unit,
    })
}

/// Where kestrel's screenshots are saved.
pub fn shots_dir() -> PathBuf {
    crate::services::xdg::user_dir("PICTURES").join("Screenshots")
}

/// The room the picture may take on a screen `screen` big (logical pixels): the editor at most
/// `SCREEN_SHARE` of it, less its padding, toolbar and actions.
fn room_on(screen: (f32, f32)) -> (f32, f32) {
    let chrome = 2.0 * PAD + 2.0 * (BAR_H + GAP);
    (
        (screen.0 * SCREEN_SHARE - 2.0 * PAD).max(1.0),
        ((screen.1 - tok::BAR) * SCREEN_SHARE - chrome).max(1.0),
    )
}

/// How many shown pixels a picture pixel is: the picture `size` fitted into `room`, never
/// larger than its own size on the screen it was taken on (`unit` picture pixels a point).
pub fn fit(size: (u32, u32), room: (f32, f32), unit: f32) -> f32 {
    let (w, h) = (size.0.max(1) as f32, size.1.max(1) as f32);
    (room.0 / w).min(room.1 / h).min(1.0 / unit.max(0.1))
}

/// How near a crop's corner a press takes its handle, in screen pixels.
const HANDLE_GRAB: f32 = 14.0;

/// The corner of `c` across from the nearest one `p` is within `reach` of (picture pixels),
/// if any: the nearest, as a small crop has several corners in reach.
fn opposite_corner(c: Crop, p: P, reach: f32) -> Option<P> {
    let (x0, y0) = (c.0 as f32, c.1 as f32);
    let (x1, y1) = (x0 + c.2 as f32, y0 + c.3 as f32);
    let far = |(cx, cy): P| (p.0 - cx).abs().max((p.1 - cy).abs());
    [
        ((x0, y0), (x1, y1)),
        ((x1, y0), (x0, y1)),
        ((x0, y1), (x1, y0)),
        ((x1, y1), (x0, y0)),
    ]
    .into_iter()
    .filter(|(corner, _)| far(*corner) <= reach)
    .min_by(|a, b| far(a.0).total_cmp(&far(b.0)))
    .map(|(_, across)| across)
}

/// The crop drawn from `a` to `b` (picture pixels), kept inside `within` (the part shown
/// now): none if it keeps less than `MIN_CROP` pixels a side.
pub fn crop_of(a: P, b: P, within: Crop) -> Option<Crop> {
    let (wx, wy, ww, wh) = within;
    let r = ink::span(a, b);
    let x0 = (r[0].round().max(wx as f32) as u32).min(wx + ww);
    let y0 = (r[1].round().max(wy as f32) as u32).min(wy + wh);
    let x1 = (r[2].round().max(0.0) as u32).clamp(x0, wx + ww);
    let y1 = (r[3].round().max(0.0) as u32).clamp(y0, wy + wh);
    (x1 - x0 >= MIN_CROP && y1 - y0 >= MIN_CROP).then_some((x0, y0, x1 - x0, y1 - y0))
}

/// Where things are in the editor, in the panel's own coordinates: the one source for drawing
/// it and for where the pointer is on the picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Geometry {
    /// The picture's room's top-left, and its size.
    pub room: (f32, f32, f32, f32),
    /// Where the picture's own (0, 0) is, and shown pixels per picture pixel.
    pub origin: (f32, f32),
    pub k: f32,
    /// The part shown (the crop, or all of it), picture pixels.
    pub part: Crop,
}

impl Geometry {
    /// For a picture `size` big shown at `k` in a room `room` big, cut to `crop`.
    pub fn new(size: (u32, u32), k: f32, room: (f32, f32), crop: Option<Crop>) -> Geometry {
        let part = crop.unwrap_or((0, 0, size.0, size.1));
        let (rx, ry) = (PAD, PAD + BAR_H + GAP);
        // The part centred in the room, at the same scale as the whole (a crop is not zoomed:
        // what was drawn stays the size it was drawn).
        let (pw, ph) = (part.2 as f32 * k, part.3 as f32 * k);
        let left = ((room.0 - pw) / 2.0).round();
        let top = ((room.1 - ph) / 2.0).round();
        Geometry {
            room: (rx, ry, room.0, room.1),
            origin: (rx + left - part.0 as f32 * k, ry + top - part.1 as f32 * k),
            k,
            part,
        }
    }

    /// The panel's point (`x`, `y`) on the picture (picture pixels).
    pub fn to_picture(self, (x, y): (f32, f32)) -> P {
        ((x - self.origin.0) / self.k, (y - self.origin.1) / self.k)
    }

    /// A picture point on the panel.
    pub fn to_panel(self, (x, y): P) -> (f32, f32) {
        (self.origin.0 + x * self.k, self.origin.1 + y * self.k)
    }

    /// Whether the panel's point is on the part of the picture shown.
    pub fn on_picture(&self, at: (f32, f32)) -> bool {
        let (x, y) = self.to_picture(at);
        let (px, py, pw, ph) = self.part;
        x >= px as f32 && y >= py as f32 && x < (px + pw) as f32 && y < (py + ph) as f32
    }

    /// The part shown, on the panel: x, y, width, height.
    pub fn shown(&self) -> (f32, f32, f32, f32) {
        let (x, y) = self.to_panel((self.part.0 as f32, self.part.1 as f32));
        (
            x,
            y,
            self.part.2 as f32 * self.k,
            self.part.3 as f32 * self.k,
        )
    }
}

impl Editing {
    pub fn new(l: Loaded) -> Editing {
        let ink = Ink::new(l.full.width(), l.full.height(), Some(l.full.clone()));
        Editing {
            file: l.file,
            in_shots: l.in_shots,
            full: l.full,
            shown: l.shown,
            ink,
            k: l.k,
            room: l.room,
            unit: l.unit,
            history: vec![Snap::default()],
            at: 0,
            tool: Tool::Pen,
            colour: 0,
            thick: false,
            drawing: false,
            typing: None,
        }
    }

    pub fn size(&self) -> (u32, u32) {
        (self.full.width(), self.full.height())
    }

    pub fn crop(&self) -> Option<Crop> {
        self.history[self.at].crop
    }

    /// Where things are now. With the crop tool chosen the whole picture shows, the crop a
    /// frame on it with handles at its corners (macOS's Markup), so it can be drawn again or
    /// moved by a corner; with any other tool, the cropped part alone.
    pub fn geometry(&self) -> Geometry {
        let shown = if self.tool == Tool::Crop {
            None
        } else {
            self.crop()
        };
        Geometry::new(self.size(), self.k, self.room, shown)
    }

    /// The marks drawn now: the shown state's, and while the crop tool is chosen its crop as a
    /// frame (dimmed round, handles at the corners).
    fn show(&mut self) {
        let mut marks = self.history[self.at].marks.clone();
        if self.tool == Tool::Crop
            && let Some((x, y, w, h)) = self.crop()
        {
            marks.push(Arc::new(Mark::Crop {
                from: (x as f32, y as f32),
                to: ((x + w) as f32, (y + h) as f32),
            }));
        }
        self.ink.set(marks);
    }

    /// A tool chosen: what shows follows it (the crop's frame with the crop tool).
    pub fn set_tool(&mut self, t: Tool) {
        self.tool = t;
        self.show();
    }

    /// The editor's width and height.
    pub fn width(&self) -> f32 {
        self.room.0 + 2.0 * PAD
    }

    pub fn height(&self) -> f32 {
        self.room.1 + 2.0 * PAD + 2.0 * (BAR_H + GAP)
    }

    pub fn can_undo(&self) -> bool {
        self.at > 0
    }

    pub fn can_redo(&self) -> bool {
        self.at + 1 < self.history.len()
    }

    /// A new state after the shown one (what was undone past it is gone).
    fn push(&mut self, snap: Snap) {
        self.history.truncate(self.at + 1);
        self.history.push(snap);
        self.at += 1;
        self.show();
    }

    fn step(&mut self, to: usize) {
        if to < self.history.len() && to != self.at {
            self.at = to;
            self.show();
        }
    }

    /// `mark` drawn: kept.
    fn add(&mut self, mark: Mark) {
        let mut snap = self.history[self.at].clone();
        snap.marks.push(Arc::new(mark));
        self.push(snap);
    }

    /// A line's width in picture pixels for this tool.
    fn width_for(&self, widths: [f32; 2]) -> f32 {
        widths[usize::from(self.thick)] * self.unit
    }

    /// What the pointer pressed at `p` (picture pixels) starts drawing with the tool, in
    /// `color`: none for words (typed, not drawn).
    pub fn begin(&mut self, p: P, color: [f32; 4]) -> bool {
        let mark = match self.tool {
            Tool::Pen => Mark::Pen {
                points: vec![p],
                color,
                width: self.width_for(PEN),
            },
            Tool::Highlight => Mark::Highlight {
                points: vec![p],
                color,
                width: self.width_for(HIGHLIGHT),
            },
            Tool::Arrow => Mark::Arrow {
                from: p,
                to: p,
                color,
                width: self.width_for(PEN),
            },
            Tool::Rect => Mark::Rect {
                from: p,
                to: p,
                color,
                width: self.width_for(PEN),
            },
            Tool::Pixelate => Mark::Pixelate {
                from: p,
                to: p,
                block: self.width_for(BLOCK),
            },
            // On a corner of the crop there is (its handle): drawn again from the corner across,
            // this one following the pointer; else a new crop from here.
            Tool::Crop => {
                let from = self
                    .crop()
                    .and_then(|c| opposite_corner(c, p, HANDLE_GRAB / self.k.max(0.01)))
                    .unwrap_or(p);
                Mark::Crop { from, to: p }
            }
            Tool::Text => return false,
        };
        self.ink.begin(mark);
        self.drawing = true;
        true
    }

    /// The pointer let go: the mark kept (a crop applied).
    pub fn finish(&mut self) {
        self.drawing = false;
        let Some(mark) = self.ink.finish() else {
            return;
        };
        match mark {
            Mark::Crop { from, to } => {
                let g = self.geometry();
                match crop_of(from, to, g.part) {
                    Some(c) => {
                        let mut snap = self.history[self.at].clone();
                        snap.crop = Some(c);
                        self.push(snap);
                    }
                    // Too small to keep: the dimming goes.
                    None => self.show(),
                }
            }
            m if m.is_visible() => self.add(m),
            _ => self.show(),
        }
    }

    /// The words typed so far put on the picture (if any), in `color`.
    pub fn end_typing(&mut self, color: [f32; 4]) {
        let Some(t) = self.typing.take() else {
            return;
        };
        if t.value.trim().is_empty() {
            return;
        }
        let run = theme::text::run(t.value, self.width_for(WORDS), theme::SEMIBOLD);
        self.add(Mark::Text {
            at: t.at,
            run: Arc::new(run),
            color,
        });
    }

    /// Words start at `p` (picture pixels): the field shows there.
    pub fn start_typing(&mut self, p: P) {
        self.typing = Some(Typing {
            at: p,
            value: String::new(),
        });
    }

    /// Where the field for the words being typed is on the panel: x, y, width, height (to the
    /// room's right edge, at least a row wide).
    pub fn typing_box(&self) -> Option<(f32, f32, f32, f32)> {
        let t = self.typing.as_ref()?;
        let g = self.geometry();
        let (x, y) = g.to_panel(t.at);
        let (rx, _, rw, _) = g.room;
        let run = theme::text::run("", self.width_for(WORDS) * g.k, theme::SEMIBOLD);
        Some((x, y, (rx + rw - x).max(Height::Row.px()), run.line_height()))
    }

    /// Whether the panel's point is on the words being typed.
    pub fn on_typing(&self, (px, py): (f32, f32)) -> bool {
        self.typing_box()
            .is_some_and(|(x, y, w, h)| px >= x && py >= y && px < x + w && py < y + h)
    }

    /// What is exported: the picture, its marks and its crop.
    pub fn export(&self) -> (Picture, Vec<Arc<Mark>>, Option<Crop>) {
        let s = &self.history[self.at];
        (self.full.clone(), s.marks.clone(), s.crop)
    }
}

/// A message's change to the editor that needs nothing beyond it (undo, redo, the tool and its
/// colour and width, typing). The rest (Copy, Save) is the shell's (`App::markup_message`).
pub fn update(e: &mut Editing, m: &Message, colour: [f32; 4]) {
    match m {
        Message::Tool(t) => {
            e.end_typing(colour);
            e.set_tool(*t);
        }
        Message::Colour(i) => e.colour = (*i).min(palette_len() - 1),
        Message::Thick(on) => e.thick = *on,
        Message::Undo => {
            e.typing = None;
            if e.can_undo() {
                e.step(e.at - 1);
            }
        }
        Message::Redo => {
            e.typing = None;
            if e.can_redo() {
                e.step(e.at + 1);
            }
        }
        Message::Typed(v) => {
            if let Some(t) = e.typing.as_mut() {
                t.value.clone_from(v);
            }
        }
        Message::TypedDone => e.end_typing(colour),
        Message::Copy | Message::Save | Message::SaveNew => {}
    }
}

const fn palette_len() -> usize {
    6
}

/// The editor: the toolbar, the picture with its marks, and what can be done with it.
#[expect(
    clippy::disallowed_methods,
    reason = "the editor is as wide as its picture's room (Geometry)"
)]
pub fn core_view(
    p: &crate::panels::State,
    cx: &crate::panels::cx::Cx<'_>,
) -> crate::ui::core::View {
    use kestrel_ui::el;
    let Some(e) = &p.markup.editing else {
        return el();
    };
    let s = cx.scheme;
    crate::ui::stack(Space::Inset)
        .w(e.width())
        .inset(Space::Inset, Space::Inset)
        .child(toolbar(s, e))
        .child(canvas(s, e))
        .child(actions(s, e))
}

fn msg(m: Message) -> crate::panels::Message {
    super::Message::Markup(m)
}

/// A mark in a segment: a colour's swatch, or a line's width as a dot that wide, `px` across.
#[expect(
    clippy::disallowed_methods,
    reason = "a swatch and a width's dot are drawn at their own size"
)]
fn dot(px: f32, fill: Color, edge: Option<Color>) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    let d = kestrel_ui::el()
        .size(px, px)
        .shaped(Shape::Pill)
        .fill(rgba(fill));
    match edge {
        Some(c) => d.border(tok::HAIR, rgba(c)),
        None => d,
    }
}

/// The tools, the colours, the two widths (the kit's segmented controls), and undo and redo.
fn toolbar(s: theme::Scheme, e: &Editing) -> crate::ui::core::View {
    use kestrel_ui::el;
    let tools = crate::ui::segments(
        s,
        Height::Control,
        TOOLS
            .iter()
            .map(|(t, i, _)| (Seg::Glyph(*i), e.tool == *t, msg(Message::Tool(*t))))
            .collect(),
    )
    .key("tools");
    // A swatch is a body icon's size, its edge the hairline's so black and white show.
    let swatch = Role::Body.icon();
    let colours = crate::ui::segments(
        s,
        Height::Control,
        palette(s)
            .iter()
            .enumerate()
            .map(|(i, c)| {
                (
                    Seg::Mark(Box::new(dot(
                        swatch,
                        *c,
                        Some(s.ink.scale_alpha(tok::OUTLINE)),
                    ))),
                    e.colour == i,
                    msg(Message::Colour(i)),
                )
            })
            .collect(),
    )
    .key("colours");
    // The widths as dots twice the pen's line, thin and thick.
    let widths = crate::ui::segments(
        s,
        Height::Control,
        [false, true]
            .into_iter()
            .map(|thick| {
                (
                    Seg::Mark(Box::new(dot(2.0 * PEN[usize::from(thick)], s.ink, None))),
                    e.thick == thick,
                    msg(Message::Thick(thick)),
                )
            })
            .collect(),
    )
    .key("widths");
    let history = |key: &str, i: Icon, on: bool, m: Message| {
        crate::ui::glyph_button(s, i, Height::Control, on.then(|| msg(m))).key(key)
    };
    crate::ui::row(Space::Inset)
        .w_full()
        .tall(Height::Control)
        .center_cross()
        .child(tools)
        .child(colours)
        .child(widths)
        .child(el().grow())
        .child(history("undo", Icon::Undo, e.can_undo(), Message::Undo))
        .child(history("redo", Icon::Redo, e.can_redo(), Message::Redo))
}

/// The picture's room: the part shown with its marks over it, and the words being typed.
#[expect(
    clippy::disallowed_methods,
    reason = "the picture's room and its part are sized by the picture (Geometry)"
)]
fn canvas(s: theme::Scheme, e: &Editing) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    use kestrel_ui::el;
    let g = e.geometry();
    let (rx, ry, rw, rh) = g.room;
    let (sx, sy, sw, sh) = g.shown();
    let (full_w, full_h) = (e.shown.width() as f32, e.shown.height() as f32);
    // The picture's (0, 0) inside the part's box.
    let (ox, oy) = (g.origin.0 - sx, g.origin.1 - sy);
    let whole = e.crop().is_none() && (sw - rw).abs() < 1.0 && (sh - rh).abs() < 1.0;
    let mut picture = kestrel_ui::image(e.shown.clone())
        .key("picture")
        .layer()
        .at(ox, oy)
        .size(full_w, full_h);
    // Filling the room, it takes the room's corners.
    if whole {
        picture = picture.shaped(Shape::On(Surface::Panel));
    }
    let part = el()
        .key("part")
        .layer()
        .at(sx - rx, sy - ry)
        .size(sw, sh)
        .clip()
        .child(picture)
        .child(
            kestrel_ui::ink(e.ink.clone())
                .key("marks")
                .layer()
                .at(ox, oy)
                .size(full_w, full_h),
        );
    let mut room = el()
        .key("room")
        .size(rw, rh)
        .shaped(Shape::On(Surface::Panel))
        .clip()
        .fill(rgba(s.ink.scale_alpha(tok::FILL)))
        .child(part);
    if let Some(t) = &e.typing {
        room = room.child(words(s, e, &g, t));
    }
    room
}

/// The field the words are typed in, where they will be, in their size and colour (the words'
/// own size on the picture, not a role: they are part of the picture).
#[expect(
    clippy::disallowed_methods,
    reason = "the words' field is where and as large as the words on the picture"
)]
fn words(s: theme::Scheme, e: &Editing, g: &Geometry, t: &Typing) -> crate::ui::core::View {
    use crate::ui::core::rgba;
    let Some((x, y, w, h)) = e.typing_box() else {
        return kestrel_ui::el();
    };
    let (rx, ry, ..) = g.room;
    let colour = palette(s)[e.colour.min(palette_len() - 1)];
    let run = theme::text::run("", e.width_for(WORDS) * g.k, theme::SEMIBOLD);
    let field = kestrel_ui::field(
        &t.value,
        run.clone(),
        "Text",
        kestrel_ui::FieldLook {
            text: rgba(colour),
            placeholder: rgba(colour.scale_alpha(tok::DISABLED)),
            caret: rgba(colour),
            selection: rgba(s.accent.scale_alpha(tok::SELECTION)),
        },
        |o: &mut crate::ui::core::Outbox, v: String| o.messages.push(msg(Message::Typed(v))),
    )
    .on_submit(crate::ui::core::send(msg(Message::TypedDone)))
    .focus_on_arrival()
    .w_full();
    kestrel_ui::el()
        .key("typing")
        .layer()
        .at(x - rx, y - ry)
        .size(w, h)
        .child(field)
}

/// The one dialog foot: the part's size and the secondary actions (Copy, Save as new) lead;
/// Close, then Save, the one primary, at the trailing end.
fn actions(s: theme::Scheme, e: &Editing) -> crate::ui::core::View {
    use crate::ui::control::Kind;
    use kestrel_ui::el;
    // What is saved: the crop when there is one (the crop tool shows the whole picture).
    let (_, _, w, h) = e.crop().unwrap_or((0, 0, e.size().0, e.size().1));
    let mut lead = vec![
        el().inset(Space::Tight, Space::None)
            .child(crate::ui::figures(
                s,
                &crate::ui::fmt::dimensions(w, h),
                Role::Body,
                theme::Ink::Secondary,
            )),
        // Their keys beside them, as Close's Esc (`app::markup`: Ctrl+C, Ctrl+S).
        crate::ui::button(
            s,
            "Copy",
            Kind::Tonal,
            Some("Ctrl C"),
            true,
            msg(Message::Copy),
        ),
    ];
    // Its file is kestrel's own screenshot: saved over, or as a new one beside it.
    if e.in_shots {
        lead.push(crate::ui::button(
            s,
            "Save as new",
            Kind::Tonal,
            None,
            true,
            msg(Message::SaveNew),
        ));
    }
    crate::ui::foot(
        lead,
        Some(crate::ui::cancel(s, "Close", crate::panels::Message::Close)),
        Some(crate::ui::button(
            s,
            "Save",
            Kind::Primary,
            Some("Ctrl S"),
            true,
            msg(Message::Save),
        )),
    )
    .tall(Height::Control)
}

/// Esc in the editor: words being typed go on the picture, in the colour chosen (true); else
/// it closes (false). The registry's way back (`registry::Spec::back`).
pub fn back(st: &mut State, s: crate::theme::Scheme) -> bool {
    let Some(e) = st.editing.as_mut() else {
        return false;
    };
    if e.typing.is_none() {
        return false;
    }
    let all = palette(s);
    let c = all[e.colour.min(all.len() - 1)];
    e.end_typing([c.r, c.g, c.b, c.a]);
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_fits_its_room_and_is_never_shown_larger_than_it_was() {
        // A 2880×1800 screen at scale 1.5 in a 1300×700 room: the height decides.
        let k = fit((2880, 1800), (1300.0, 700.0), 1.5);
        assert!((k - 700.0 / 1800.0).abs() < 1e-6);
        // A small part of a scale-2 screen: shown at its size on that screen, not blown up.
        assert!((fit((200, 100), (1300.0, 700.0), 2.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_crop_is_kept_inside_what_is_shown_and_never_tiny() {
        let all = (0, 0, 400, 300);
        assert_eq!(
            crop_of((10.4, 20.6), (100.0, 80.0), all),
            Some((10, 21, 90, 59))
        );
        // Drawn either way round.
        assert_eq!(
            crop_of((100.0, 80.0), (10.4, 20.6), all),
            Some((10, 21, 90, 59))
        );
        // Past the edges: held inside what is shown (a crop of a crop).
        assert_eq!(
            crop_of((-50.0, -50.0), (500.0, 500.0), (20, 30, 100, 50)),
            Some((20, 30, 100, 50))
        );
        assert_eq!(crop_of((10.0, 10.0), (12.0, 80.0), all), None);
    }

    #[test]
    fn the_pointer_lands_where_the_picture_is_drawn() {
        let g = Geometry::new((400, 200), 0.5, (300.0, 150.0), None);
        // 200×100 shown, centred in the room.
        let (x, y, w, h) = g.shown();
        assert_eq!((w, h), (200.0, 100.0));
        assert_eq!(x, g.room.0 + 50.0);
        assert_eq!(y, g.room.1 + 25.0);
        assert_eq!(g.to_picture((x, y)), (0.0, 0.0));
        assert_eq!(g.to_picture((x + 100.0, y + 50.0)), (200.0, 100.0));
        assert!(g.on_picture((x + 1.0, y + 1.0)));
        assert!(!g.on_picture((x - 1.0, y)));
        // Cropped, the part is centred at the same scale, and still maps to its own pixels.
        let c = Geometry::new((400, 200), 0.5, (300.0, 150.0), Some((100, 50, 100, 60)));
        let (cx, cy, cw, ch) = c.shown();
        assert_eq!((cw, ch), (50.0, 30.0));
        assert_eq!(c.to_picture((cx, cy)), (100.0, 50.0));
        assert!(!c.on_picture((cx - 1.0, cy)));
        let p = c.to_panel((150.0, 80.0));
        assert_eq!(c.to_picture(p), (150.0, 80.0));
    }

    #[test]
    fn a_crops_corner_is_taken_by_its_handle() {
        let full = crate::ui::picture_rgba(40, 20, vec![255; 40 * 20 * 4]).expect("picture");
        let mut e = Editing::new(Loaded {
            file: PathBuf::from("/tmp/x.png"),
            in_shots: false,
            full: full.clone(),
            shown: full,
            k: 1.0,
            room: (40.0, 20.0),
            unit: 1.0,
        });
        let red = [1.0, 0.0, 0.0, 1.0];
        e.set_tool(Tool::Crop);
        e.begin((2.0, 2.0), red);
        e.ink.extend((30.0, 15.0));
        e.finish();
        assert_eq!(e.crop(), Some((2, 2, 28, 13)));
        // The whole picture shows with the crop tool, the crop a frame on it.
        assert_eq!(e.geometry().part, (0, 0, 40, 20));
        assert_eq!(e.ink.marks().len(), 1, "the crop's frame");
        // Its bottom-right corner taken and moved out: from its top-left still.
        e.begin((29.0, 14.0), red);
        e.ink.extend((36.0, 18.0));
        e.finish();
        assert_eq!(e.crop(), Some((2, 2, 34, 16)));
        // Another tool: the cropped part alone, no frame.
        e.set_tool(Tool::Pen);
        assert_eq!(e.geometry().part, (2, 2, 34, 16));
        assert!(e.ink.marks().is_empty());
    }

    #[test]
    fn undo_and_redo_step_through_marks_and_crops() {
        let full = crate::ui::picture_rgba(40, 20, vec![255; 40 * 20 * 4]).expect("picture");
        let mut e = Editing::new(Loaded {
            file: PathBuf::from("/tmp/x.png"),
            in_shots: false,
            full: full.clone(),
            shown: full,
            k: 1.0,
            room: (40.0, 20.0),
            unit: 1.0,
        });
        let red = [1.0, 0.0, 0.0, 1.0];
        assert!(e.begin((1.0, 1.0), red));
        e.ink.extend((10.0, 10.0));
        e.finish();
        assert_eq!(e.ink.marks().len(), 1);
        e.tool = Tool::Crop;
        e.begin((2.0, 2.0), red);
        e.ink.extend((30.0, 15.0));
        e.finish();
        assert_eq!(e.crop(), Some((2, 2, 28, 13)));
        update(&mut e, &Message::Undo, red);
        assert_eq!(e.crop(), None);
        assert_eq!(e.ink.marks().len(), 1);
        update(&mut e, &Message::Undo, red);
        assert!(e.ink.marks().is_empty());
        assert!(!e.can_undo());
        update(&mut e, &Message::Redo, red);
        assert_eq!(e.ink.marks().len(), 1);
        // Something new after an undo: what was undone is gone.
        e.tool = Tool::Arrow;
        e.begin((1.0, 1.0), red);
        e.ink.extend((20.0, 5.0));
        e.finish();
        assert!(!e.can_redo());
        assert_eq!(e.ink.marks().len(), 2);
        // A click with a shape tool draws nothing.
        e.tool = Tool::Rect;
        e.begin((5.0, 5.0), red);
        e.finish();
        assert_eq!(e.ink.marks().len(), 2);
    }
}
