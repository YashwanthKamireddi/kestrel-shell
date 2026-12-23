//! Marks drawn over a picture (the screenshot editor, `panels::markup`): pen strokes, arrows,
//! boxes, highlights, words, pixelated parts and a crop being chosen, kept as vectors in the
//! picture's own pixels until the picture is exported ([`compose`]). One drawing serves the
//! screen and the export, so what is saved is what was seen.
//!
//! An [`Ink`] is shared by the logic thread and a render thread (`Content::Ink`). The logic
//! thread appends a point per pointer move (`extend`: a push under a short lock, then a wake of
//! the render thread) and does nothing else for it; the render thread takes a copy of the marks
//! (their points shared, not copied) and draws only what changed since it last drew
//! (`changed_since`), so a stroke repaints the pixels around its newest point, not the picture
//! (as Procreate's and Krita's canvases repaint the dirty rectangle of a stroke).

use std::collections::VecDeque;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use tiny_skia::{
    BlendMode, Color, FillRule, LineCap, LineJoin, Mask, Paint, PathBuilder, Pixmap, Shader,
    Stroke, Transform,
};

use crate::text::{Painter, TextRun};

/// A point in the picture's own pixels.
pub type P = (f32, f32);

/// A box in the picture's pixels: left, top, right, bottom.
pub type Area = [f32; 4];

/// How strong a highlight's colour is (a marker's ink over the picture).
pub const HIGHLIGHT_ALPHA: f32 = 0.38;
/// How dark the picture is outside a crop being chosen.
const CROP_DIM: f32 = 0.55;
/// A crop's edge, in screen pixels (drawn at that width whatever the scale).
const CROP_EDGE: f32 = 1.5;
/// A crop's corner handle, on screen (px).
const CROP_HANDLE: f32 = 8.0;
/// Points of a stroke closer than this to the one before (picture pixels) add nothing.
const MIN_STEP: f32 = 1.0;
/// Changes remembered for `changed_since` (a render thread a few frames behind still repaints
/// only what changed); past this it repaints everything.
const LOG: usize = 256;

/// One mark. Colours are straight RGBA, 0..1; widths and sizes in the picture's pixels.
#[derive(Clone, Debug)]
pub enum Mark {
    /// A freehand line, smoothed through its points ([`smooth`]).
    Pen {
        points: Vec<P>,
        color: [f32; 4],
        width: f32,
    },
    /// A marker's broad stroke, the picture showing through it ([`HIGHLIGHT_ALPHA`]).
    Highlight {
        points: Vec<P>,
        color: [f32; 4],
        width: f32,
    },
    /// A straight arrow from `from`, its head at `to`.
    Arrow {
        from: P,
        to: P,
        color: [f32; 4],
        width: f32,
    },
    /// A box's outline between two corners.
    Rect {
        from: P,
        to: P,
        color: [f32; 4],
        width: f32,
    },
    /// Words, their line's top-left at `at` (the run's size is in the picture's pixels).
    Text {
        at: P,
        run: Arc<TextRun>,
        color: [f32; 4],
    },
    /// A part of the picture in squares of `block` pixels, each the average of what it covers:
    /// what is there can no longer be read.
    Pixelate { from: P, to: P, block: f32 },
    /// A crop being chosen: the picture outside it darkened, its edge drawn. Only ever drawn
    /// while it is chosen, never kept.
    Crop { from: P, to: P },
}

/// The box from two corners in any order.
pub fn span(a: P, b: P) -> Area {
    [a.0.min(b.0), a.1.min(b.1), a.0.max(b.0), a.1.max(b.1)]
}

fn grow(a: Area, by: f32) -> Area {
    [a[0] - by, a[1] - by, a[2] + by, a[3] + by]
}

fn union(a: Area, b: Area) -> Area {
    if a[2] <= a[0] || a[3] <= a[1] {
        return b;
    }
    if b[2] <= b[0] || b[3] <= b[1] {
        return a;
    }
    [
        a[0].min(b[0]),
        a[1].min(b[1]),
        a[2].max(b[2]),
        a[3].max(b[3]),
    ]
}

const NOTHING: Area = [0.0; 4];

fn points_area(points: &[P]) -> Area {
    points
        .iter()
        .fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, p| {
            [a[0].min(p.0), a[1].min(p.1), a[2].max(p.0), a[3].max(p.1)]
        })
}

impl Mark {
    /// What it can touch, in the picture's pixels (a pixel of anti-aliasing included).
    pub fn area(&self, size: (u32, u32)) -> Area {
        match self {
            Mark::Pen { points, width, .. } | Mark::Highlight { points, width, .. } => {
                if points.is_empty() {
                    return NOTHING;
                }
                grow(points_area(points), reach(*width))
            }
            Mark::Arrow {
                from, to, width, ..
            } => grow(span(*from, *to), head(*width).0 + 2.0),
            Mark::Rect {
                from, to, width, ..
            } => grow(span(*from, *to), width / 2.0 + 2.0),
            Mark::Text { at, run, .. } => {
                let (w, h) = crate::text::measure(run);
                // Glyphs may reach a little past the line's box (an italic, a descender).
                grow([at.0, at.1, at.0 + w, at.1 + h], run.size * 0.25)
            }
            Mark::Pixelate { from, to, .. } => grow(span(*from, *to), 1.0),
            Mark::Crop { .. } => [0.0, 0.0, size.0 as f32, size.1 as f32],
        }
    }

    /// The pointer moved on to `p` while it is drawn: a stroke takes the point, a shape its
    /// second corner. Returns what changed on the picture, if anything.
    fn reach(&mut self, p: P, size: (u32, u32)) -> Option<Area> {
        match self {
            Mark::Pen { points, width, .. } | Mark::Highlight { points, width, .. } => {
                if let Some(last) = points.last()
                    && (last.0 - p.0).hypot(last.1 - p.1) < MIN_STEP
                {
                    return None;
                }
                points.push(p);
                // What the new point changes of the smoothed path (`smooth`): from the midpoint
                // before the last point but one (where the old end's line started) to the new
                // point.
                let n = points.len();
                let from = if n >= 3 {
                    let (a, b) = (points[n - 3], points[n - 2]);
                    ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0)
                } else {
                    points[0]
                };
                Some(grow(points_area(&[from, points[n - 2], p]), reach(*width)))
            }
            Mark::Arrow { to, .. }
            | Mark::Rect { to, .. }
            | Mark::Pixelate { to, .. }
            | Mark::Crop { to, .. } => {
                if *to == p {
                    return None;
                }
                let before = self.area(size);
                if let Mark::Arrow { to, .. }
                | Mark::Rect { to, .. }
                | Mark::Pixelate { to, .. }
                | Mark::Crop { to, .. } = self
                {
                    *to = p;
                }
                Some(union(before, self.area(size)))
            }
            Mark::Text { .. } => None,
        }
    }

    /// Whether it shows anything (a click with a shape tool makes nothing).
    pub fn is_visible(&self) -> bool {
        match self {
            Mark::Pen { points, .. } | Mark::Highlight { points, .. } => !points.is_empty(),
            Mark::Arrow { from, to, .. } => (from.0 - to.0).hypot(from.1 - to.1) >= 2.0,
            Mark::Rect { from, to, .. }
            | Mark::Pixelate { from, to, .. }
            | Mark::Crop { from, to } => {
                (from.0 - to.0).abs() >= 2.0 && (from.1 - to.1).abs() >= 2.0
            }
            Mark::Text { run, .. } => !run.text.trim().is_empty(),
        }
    }
}

/// How far a stroke `width` wide reaches past its points: half its width (a square end's corner
/// a little more) and a pixel of anti-aliasing.
fn reach(width: f32) -> f32 {
    width * 0.75 + 2.0
}

/// A piece of a smoothed stroke ([`smooth`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Piece {
    Move(P),
    /// A quadratic curve through its control point to its end.
    Quad(P, P),
    Line(P),
}

/// The smooth path through a stroke's points: quadratic curves from midpoint to midpoint with
/// each point as the control (the midpoint method of tldraw's and Excalidraw's freehand lines
/// before perfect-freehand, and of most paint apps): no corners at the pointer's samples, the
/// first and last points kept, nothing behind the pointer moved by a new point but the last
/// piece.
pub fn smooth(points: &[P]) -> Vec<Piece> {
    let Some(&first) = points.first() else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(points.len() + 1);
    out.push(Piece::Move(first));
    if points.len() == 2 {
        out.push(Piece::Line(points[1]));
        return out;
    }
    for w in points.windows(2).skip(1) {
        let (c, next) = (w[0], w[1]);
        out.push(Piece::Quad(c, ((c.0 + next.0) / 2.0, (c.1 + next.1) / 2.0)));
    }
    if let Some(&last) = points.last().filter(|_| points.len() > 2) {
        // The first piece: a line to the first midpoint, so the stroke starts at its first
        // point.
        let m = (
            (points[0].0 + points[1].0) / 2.0,
            (points[0].1 + points[1].1) / 2.0,
        );
        out.insert(1, Piece::Line(m));
        out.push(Piece::Line(last));
    }
    out
}

/// An arrow's head for a line `width` wide: how long it is and how far it reaches either side.
fn head(width: f32) -> (f32, f32) {
    let len = (width * 4.5).max(10.0);
    (len, len * 0.55)
}

/// Shared by the logic thread and the render thread (see the module docs).
pub struct Ink {
    size: (u32, u32),
    /// The picture under the marks, for what pixelation averages.
    base: Option<Arc<Pixmap>>,
    inner: Mutex<Inner>,
    rev: AtomicU64,
    /// Wakes the render thread drawing it (set by that thread when it takes it on).
    wake: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

#[derive(Default)]
struct Inner {
    marks: Vec<Arc<Mark>>,
    live: Option<Mark>,
    /// What each recent revision changed.
    log: VecDeque<(u64, Area)>,
}

impl std::fmt::Debug for Ink {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Ink")
            .field("size", &self.size)
            .field("rev", &self.revision())
            .finish_non_exhaustive()
    }
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Ink {
    /// Marks over a `width` × `height` picture, `base` (for pixelation).
    pub fn new(width: u32, height: u32, base: Option<Arc<Pixmap>>) -> Arc<Ink> {
        Arc::new(Ink {
            size: (width.max(1), height.max(1)),
            base,
            inner: Mutex::new(Inner::default()),
            rev: AtomicU64::new(1),
            wake: Mutex::new(None),
        })
    }

    /// The picture's size, in its pixels.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// Counts every change: a frame drawn at one revision shows everything up to it.
    pub fn revision(&self) -> u64 {
        self.rev.load(Ordering::Acquire)
    }

    /// The marks kept (the one being drawn is not among them).
    pub fn marks(&self) -> Vec<Arc<Mark>> {
        lock(&self.inner).marks.clone()
    }

    /// Whether a mark is being drawn.
    pub fn drawing(&self) -> bool {
        lock(&self.inner).live.is_some()
    }

    /// The marks kept are `marks` now (undo, redo, a mark added): all drawn again.
    pub fn set(&self, marks: Vec<Arc<Mark>>) {
        let mut inner = lock(&self.inner);
        inner.marks = marks;
        inner.live = None;
        let all = [0.0, 0.0, self.size.0 as f32, self.size.1 as f32];
        self.changed(&mut inner, all);
        drop(inner);
        self.wake();
    }

    /// Starts drawing `mark` (the pointer pressed).
    pub fn begin(&self, mark: Mark) {
        let mut inner = lock(&self.inner);
        let mut area = mark.area(self.size);
        if let Some(old) = inner.live.replace(mark) {
            area = union(area, old.area(self.size));
        }
        self.changed(&mut inner, area);
        drop(inner);
        self.wake();
    }

    /// The pointer moved on to `p` while drawing: its point appended (the only work a pointer
    /// move does on the logic thread), the render thread woken if that changed anything.
    pub fn extend(&self, p: P) {
        let mut inner = lock(&self.inner);
        let size = self.size;
        let Some(area) = inner.live.as_mut().and_then(|m| m.reach(p, size)) else {
            return;
        };
        self.changed(&mut inner, area);
        drop(inner);
        self.wake();
    }

    /// The pointer let go: the mark drawn, taken out of the drawing (the caller keeps it, with
    /// `set`). Nothing changes on screen until then: it is drawn last either way.
    pub fn finish(&self) -> Option<Mark> {
        lock(&self.inner).live.take()
    }

    /// The mark being drawn goes (Esc, a crop applied).
    pub fn cancel(&self) {
        let mut inner = lock(&self.inner);
        let Some(old) = inner.live.take() else {
            return;
        };
        let area = old.area(self.size);
        self.changed(&mut inner, area);
        drop(inner);
        self.wake();
    }

    fn changed(&self, inner: &mut Inner, area: Area) {
        let rev = self.rev.fetch_add(1, Ordering::AcqRel) + 1;
        inner.log.push_back((rev, area));
        while inner.log.len() > LOG {
            inner.log.pop_front();
        }
    }

    fn wake(&self) {
        let w = lock(&self.wake).clone();
        if let Some(w) = w {
            w();
        }
    }

    /// The render thread drawing it is woken by `wake` when it changes.
    pub(crate) fn attach(&self, wake: Arc<dyn Fn() + Send + Sync>) {
        *lock(&self.wake) = Some(wake);
    }

    /// What changed since revision `since` (picture pixels), if it is still known; `None`:
    /// all of it may have.
    pub fn changed_since(&self, since: u64) -> Option<Area> {
        let inner = lock(&self.inner);
        let oldest = inner.log.front().map_or(u64::MAX, |(r, _)| *r);
        if since + 1 < oldest && since < self.revision() {
            return None;
        }
        Some(
            inner
                .log
                .iter()
                .filter(|(r, _)| *r > since)
                .fold(NOTHING, |a, (_, b)| union(a, *b)),
        )
    }

    /// Draws the marks into `pixmap`, the picture's pixels mapped by `tf` (a scale and a
    /// place), at `opacity`, only inside `mask` and skipping marks wholly outside `visible`
    /// (in `pixmap`'s pixels).
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn paint(
        &self,
        pixmap: &mut Pixmap,
        mask: Option<&Mask>,
        tf: Transform,
        opacity: f32,
        visible: Area,
        painter: &mut Painter,
        pb: &mut Option<PathBuilder>,
    ) {
        // A copy taken under the lock (the points of a kept mark are shared, not copied), so
        // the logic thread is never held while this draws.
        let (marks, live) = {
            let inner = lock(&self.inner);
            (inner.marks.clone(), inner.live.clone())
        };
        let pen = Pen {
            tf,
            opacity,
            size: self.size,
            base: self.base.as_deref(),
        };
        for m in marks.iter().map(AsRef::as_ref).chain(live.as_ref()) {
            let a = m.area(self.size);
            let on = [
                a[0] * tf.sx + tf.tx,
                a[1] * tf.sy + tf.ty,
                a[2] * tf.sx + tf.tx,
                a[3] * tf.sy + tf.ty,
            ];
            if on[2] < visible[0] || on[0] > visible[2] || on[3] < visible[1] || on[1] > visible[3]
            {
                continue;
            }
            pen.mark(pixmap, mask, painter, pb, m);
        }
    }
}

/// How marks are drawn into one target.
struct Pen<'a> {
    tf: Transform,
    opacity: f32,
    size: (u32, u32),
    base: Option<&'a Pixmap>,
}

fn paint(c: [f32; 4], alpha: f32) -> Option<Paint<'static>> {
    Some(Paint {
        shader: Shader::SolidColor(Color::from_rgba(
            c[0].clamp(0.0, 1.0),
            c[1].clamp(0.0, 1.0),
            c[2].clamp(0.0, 1.0),
            (c[3] * alpha).clamp(0.0, 1.0),
        )?),
        blend_mode: BlendMode::SourceOver,
        anti_alias: true,
        force_hq_pipeline: false,
    })
}

fn stroke(width: f32, cap: LineCap) -> Stroke {
    Stroke {
        width,
        line_cap: cap,
        line_join: LineJoin::Round,
        ..Stroke::default()
    }
}

impl Pen<'_> {
    fn mark(
        &self,
        pixmap: &mut Pixmap,
        mask: Option<&Mask>,
        painter: &mut Painter,
        pb: &mut Option<PathBuilder>,
        m: &Mark,
    ) {
        let tf = self.tf;
        match m {
            Mark::Pen {
                points,
                color,
                width,
            } => self.line(
                pixmap,
                mask,
                pb,
                points,
                *color,
                1.0,
                *width,
                LineCap::Round,
            ),
            Mark::Highlight {
                points,
                color,
                width,
            } => self.line(
                pixmap,
                mask,
                pb,
                points,
                *color,
                HIGHLIGHT_ALPHA,
                *width,
                LineCap::Square,
            ),
            Mark::Arrow {
                from,
                to,
                color,
                width,
            } => {
                let (dx, dy) = (to.0 - from.0, to.1 - from.1);
                let len = dx.hypot(dy);
                if len < 1.0 {
                    return;
                }
                let (ux, uy) = (dx / len, dy / len);
                let (hl, hw) = head(*width);
                // A short arrow is mostly head: the head shrinks to two thirds of it.
                let k = (len * 0.66 / hl).min(1.0);
                let (hl, hw) = (hl * k, hw * k);
                let Some(p) = paint(*color, self.opacity) else {
                    return;
                };
                // The shaft ends inside the head, so its round end never shows past it.
                let end = (to.0 - ux * hl * 0.6, to.1 - uy * hl * 0.6);
                let mut b = pb.take().unwrap_or_default();
                b.move_to(from.0, from.1);
                b.line_to(end.0, end.1);
                if let Some(path) = b.finish() {
                    pixmap.stroke_path(&path, &p, &stroke(*width, LineCap::Round), tf, mask);
                    b = path.clear();
                } else {
                    b = PathBuilder::new();
                }
                let back = (to.0 - ux * hl, to.1 - uy * hl);
                b.move_to(to.0, to.1);
                b.line_to(back.0 - uy * hw, back.1 + ux * hw);
                b.line_to(back.0 + uy * hw, back.1 - ux * hw);
                b.close();
                if let Some(path) = b.finish() {
                    pixmap.fill_path(&path, &p, FillRule::Winding, tf, mask);
                    // Its corners softened, as the shaft's end is round.
                    pixmap.stroke_path(&path, &p, &stroke(*width * 0.5, LineCap::Round), tf, mask);
                    *pb = Some(path.clear());
                }
            }
            Mark::Rect {
                from,
                to,
                color,
                width,
            } => {
                let a = span(*from, *to);
                let Some(r) = tiny_skia::Rect::from_ltrb(a[0], a[1], a[2], a[3]) else {
                    return;
                };
                let Some(p) = paint(*color, self.opacity) else {
                    return;
                };
                let mut b = pb.take().unwrap_or_default();
                b.push_rect(r);
                if let Some(path) = b.finish() {
                    pixmap.stroke_path(&path, &p, &stroke(*width, LineCap::Round), tf, mask);
                    *pb = Some(path.clear());
                }
            }
            Mark::Text { at, run, color } => {
                let [r, g, b, a] = *color;
                painter.draw(
                    run,
                    (at.0 * tf.sx + tf.tx, at.1 * tf.sy + tf.ty),
                    tf.sx,
                    [r, g, b, a * self.opacity],
                    pixmap,
                    mask,
                );
            }
            Mark::Pixelate { from, to, block } => self.pixelate(pixmap, mask, *from, *to, *block),
            Mark::Crop { from, to } => {
                let a = span(*from, *to);
                let (w, h) = (self.size.0 as f32, self.size.1 as f32);
                let (Some(all), Some(inner)) = (
                    tiny_skia::Rect::from_xywh(0.0, 0.0, w, h),
                    tiny_skia::Rect::from_ltrb(a[0], a[1], a[2], a[3]),
                ) else {
                    return;
                };
                let mut b = pb.take().unwrap_or_default();
                b.push_rect(all);
                b.push_rect(inner);
                if let Some(path) = b.finish() {
                    if let Some(p) = paint([0.0, 0.0, 0.0, CROP_DIM], self.opacity) {
                        pixmap.fill_path(&path, &p, FillRule::EvenOdd, tf, mask);
                    }
                    b = path.clear();
                } else {
                    b = PathBuilder::new();
                }
                b.push_rect(inner);
                // As wide on screen whatever the picture's scale.
                let k = tf.sx.abs().max(f32::EPSILON);
                // Its corners' handles, a square each as big on screen at any scale: a corner
                // is taken there and the crop drawn again from the corner across (markup's
                // `begin`).
                let h = CROP_HANDLE / k;
                for (cx, cy) in [(a[0], a[1]), (a[2], a[1]), (a[0], a[3]), (a[2], a[3])] {
                    if let Some(r) = tiny_skia::Rect::from_xywh(cx - h / 2.0, cy - h / 2.0, h, h) {
                        b.push_rect(r);
                    }
                }
                if let Some(path) = b.finish() {
                    if let Some(p) = paint([1.0; 4], self.opacity) {
                        pixmap.stroke_path(
                            &path,
                            &p,
                            &Stroke {
                                width: CROP_EDGE / k,
                                ..Stroke::default()
                            },
                            tf,
                            mask,
                        );
                    }
                    *pb = Some(path.clear());
                }
                // The handles filled, over the edge.
                let mut hb = PathBuilder::new();
                for (cx, cy) in [(a[0], a[1]), (a[2], a[1]), (a[0], a[3]), (a[2], a[3])] {
                    if let Some(r) = tiny_skia::Rect::from_xywh(cx - h / 2.0, cy - h / 2.0, h, h) {
                        hb.push_rect(r);
                    }
                }
                if let (Some(path), Some(p)) = (hb.finish(), paint([1.0; 4], self.opacity)) {
                    pixmap.fill_path(&path, &p, FillRule::Winding, tf, mask);
                }
            }
        }
    }

    /// A stroke through `points`, smoothed, in `color` at `alpha` (the whole stroke at once,
    /// so where it crosses itself is no darker).
    #[allow(clippy::too_many_arguments)]
    fn line(
        &self,
        pixmap: &mut Pixmap,
        mask: Option<&Mask>,
        pb: &mut Option<PathBuilder>,
        points: &[P],
        color: [f32; 4],
        alpha: f32,
        width: f32,
        cap: LineCap,
    ) {
        let Some(p) = paint(color, alpha * self.opacity) else {
            return;
        };
        let mut b = pb.take().unwrap_or_default();
        if let [only] = points {
            // A dot: a click without a move.
            b.push_circle(only.0, only.1, width / 2.0);
            if let Some(path) = b.finish() {
                pixmap.fill_path(&path, &p, FillRule::Winding, self.tf, mask);
                *pb = Some(path.clear());
            }
            return;
        }
        for piece in smooth(points) {
            match piece {
                Piece::Move(a) => b.move_to(a.0, a.1),
                Piece::Line(a) => b.line_to(a.0, a.1),
                Piece::Quad(c, a) => b.quad_to(c.0, c.1, a.0, a.1),
            }
        }
        match b.finish() {
            Some(path) => {
                pixmap.stroke_path(&path, &p, &stroke(width, cap), self.tf, mask);
                *pb = Some(path.clear());
            }
            None => *pb = Some(PathBuilder::new()),
        }
    }

    /// The part between `from` and `to` in squares of `block` picture pixels on the picture's
    /// own grid (so they stay put while the part is drawn bigger), each its average colour.
    fn pixelate(&self, pixmap: &mut Pixmap, mask: Option<&Mask>, from: P, to: P, block: f32) {
        let a = span(from, to);
        let (w, h) = self.size;
        let clamp = |v: f32, hi: u32| v.clamp(0.0, hi as f32);
        let (x0, y0, x1, y1) = (
            clamp(a[0], w),
            clamp(a[1], h),
            clamp(a[2], w),
            clamp(a[3], h),
        );
        let block = block.max(2.0);
        let mut by = (y0 / block).floor() * block;
        while by < y1 {
            let mut bx = (x0 / block).floor() * block;
            while bx < x1 {
                // The square, cut to the part.
                let (cx0, cy0) = (bx.max(x0), by.max(y0));
                let (cx1, cy1) = ((bx + block).min(x1), (by + block).min(y1));
                if cx1 > cx0 && cy1 > cy0 {
                    let c = self.average(bx, by, block);
                    if let (Some(r), Some(p)) = (
                        tiny_skia::Rect::from_ltrb(cx0, cy0, cx1, cy1),
                        paint(c, self.opacity),
                    ) {
                        pixmap.fill_rect(r, &p, self.tf, mask);
                    }
                }
                bx += block;
            }
            by += block;
        }
    }

    /// The average colour of the picture's square at (`x`, `y`), `block` wide (grey without a
    /// picture).
    fn average(&self, x: f32, y: f32, block: f32) -> [f32; 4] {
        let Some(base) = self.base else {
            return [0.5, 0.5, 0.5, 1.0];
        };
        let (w, h) = (base.width(), base.height());
        let x0 = (x.max(0.0) as u32).min(w);
        let y0 = (y.max(0.0) as u32).min(h);
        let x1 = ((x + block).max(0.0) as u32).min(w);
        let y1 = ((y + block).max(0.0) as u32).min(h);
        let (mut sum, mut n) = ([0u64; 4], 0u64);
        let data = base.data();
        for row in y0..y1 {
            let start = ((row * w + x0) * 4) as usize;
            let end = ((row * w + x1) * 4) as usize;
            for px in data[start..end].as_chunks::<4>().0 {
                for (s, v) in sum.iter_mut().zip(px) {
                    *s += u64::from(*v);
                }
                n += 1;
            }
        }
        if n == 0 {
            return [0.5, 0.5, 0.5, 1.0];
        }
        // Premultiplied sums: the colour is the sum over the alpha's.
        let a = sum[3] as f32 / n as f32 / 255.0;
        if a <= 0.0 {
            return [0.0; 4];
        }
        let c = |i: usize| (sum[i] as f32 / n as f32 / 255.0 / a).min(1.0);
        [c(0), c(1), c(2), a]
    }
}

/// The picture with its marks drawn on it at its own size, then cut to `crop` (x, y, width,
/// height in its pixels; none: whole): what is copied and saved. Off the UI thread.
pub fn compose(
    base: &Pixmap,
    marks: &[Arc<Mark>],
    crop: Option<(u32, u32, u32, u32)>,
) -> Option<Pixmap> {
    let mut out = base.clone();
    let pen = Pen {
        tf: Transform::identity(),
        opacity: 1.0,
        size: (base.width(), base.height()),
        base: Some(base),
    };
    let mut painter = Painter::default();
    let mut pb = Some(PathBuilder::new());
    for m in marks {
        // A crop being chosen is never part of the picture.
        if !matches!(m.as_ref(), Mark::Crop { .. }) {
            pen.mark(&mut out, None, &mut painter, &mut pb, m);
        }
    }
    let Some((x, y, w, h)) = crop else {
        return Some(out);
    };
    let x = x.min(out.width().saturating_sub(1));
    let y = y.min(out.height().saturating_sub(1));
    let w = w.clamp(1, out.width() - x);
    let h = h.clamp(1, out.height() - y);
    let mut cut = Pixmap::new(w, h)?;
    let stride = out.width() as usize * 4;
    let row = w as usize * 4;
    for r in 0..h as usize {
        let from = (y as usize + r) * stride + x as usize * 4;
        cut.data_mut()[r * row..(r + 1) * row].copy_from_slice(&out.data()[from..from + row]);
    }
    Some(cut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_smoothed_stroke_keeps_its_ends_and_curves_through_midpoints() {
        assert!(smooth(&[]).is_empty());
        assert_eq!(smooth(&[(1.0, 1.0)]), vec![Piece::Move((1.0, 1.0))]);
        assert_eq!(
            smooth(&[(0.0, 0.0), (4.0, 0.0)]),
            vec![Piece::Move((0.0, 0.0)), Piece::Line((4.0, 0.0))]
        );
        let pts = [(0.0, 0.0), (10.0, 0.0), (10.0, 10.0), (20.0, 10.0)];
        let s = smooth(&pts);
        assert_eq!(s.first(), Some(&Piece::Move((0.0, 0.0))));
        assert_eq!(s[1], Piece::Line((5.0, 0.0)));
        // Each inner point is a control point; the curve ends between it and the next.
        assert_eq!(s[2], Piece::Quad((10.0, 0.0), (10.0, 5.0)));
        assert_eq!(s[3], Piece::Quad((10.0, 10.0), (15.0, 10.0)));
        assert_eq!(s.last(), Some(&Piece::Line((20.0, 10.0))));
        // Only the curve's last pieces depend on the newest point: what is behind stays.
        let more = smooth(&[
            (0.0, 0.0),
            (10.0, 0.0),
            (10.0, 10.0),
            (20.0, 10.0),
            (30.0, 0.0),
        ]);
        assert_eq!(&more[..4], &s[..4]);
    }

    #[test]
    fn points_closer_than_a_pixel_add_nothing_and_damage_follows_the_tip() {
        let ink = Ink::new(100, 100, None);
        ink.begin(Mark::Pen {
            points: vec![(10.0, 10.0)],
            color: [1.0; 4],
            width: 4.0,
        });
        let r = ink.revision();
        ink.extend((10.3, 10.2));
        assert_eq!(ink.revision(), r, "a jitter under a pixel is no change");
        ink.extend((50.0, 50.0));
        ink.extend((52.0, 51.0));
        let a = ink.changed_since(r + 1).expect("known");
        // The last move changed only the stroke's tail, not where it started.
        assert!(a[0] > 20.0 && a[1] > 20.0, "{a:?}");
        assert!(a[2] >= 52.0 + 4.0 && a[3] >= 51.0 + 4.0, "{a:?}");
        let mark = ink.finish().expect("drawn");
        let Mark::Pen { points, .. } = mark else {
            panic!("a pen stroke");
        };
        assert_eq!(points.len(), 3);
        assert!(ink.changed_since(1).is_some(), "every change still known");
        assert!(
            ink.changed_since(0).is_none(),
            "before the first: all of it"
        );
    }

    /// Opaque `w` × `h` pixels of one colour.
    fn plain(w: u32, h: u32, c: [u8; 4]) -> Pixmap {
        let mut p = Pixmap::new(w, h).expect("size");
        for px in p.data_mut().as_chunks_mut::<4>().0 {
            *px = c;
        }
        p
    }

    fn at(p: &Pixmap, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * p.width() + x) * 4) as usize;
        p.data()[i..i + 4].try_into().expect("a pixel")
    }

    #[test]
    fn export_draws_the_marks_at_the_pictures_size_then_crops() {
        let base = plain(40, 30, [0, 0, 255, 255]);
        let red = [1.0, 0.0, 0.0, 1.0];
        let marks = vec![
            Arc::new(Mark::Rect {
                from: (10.0, 10.0),
                to: (30.0, 20.0),
                color: red,
                width: 2.0,
            }),
            // Never part of the picture.
            Arc::new(Mark::Crop {
                from: (0.0, 0.0),
                to: (5.0, 5.0),
            }),
        ];
        let out = compose(&base, &marks, None).expect("composed");
        assert_eq!((out.width(), out.height()), (40, 30));
        assert_eq!(at(&out, 10, 15), [255, 0, 0, 255], "the box's edge");
        assert_eq!(at(&out, 20, 15), [0, 0, 255, 255], "inside the box");
        assert_eq!(at(&out, 2, 2), [0, 0, 255, 255], "no crop dimming");
        let cut = compose(&base, &marks, Some((10, 10, 21, 11))).expect("cut");
        assert_eq!((cut.width(), cut.height()), (21, 11));
        assert_eq!(
            at(&cut, 0, 5),
            [255, 0, 0, 255],
            "the edge, now at the cut's side"
        );
        // A crop past the picture is held inside it.
        let edge = compose(&base, &[], Some((35, 25, 50, 50))).expect("cut");
        assert_eq!((edge.width(), edge.height()), (5, 5));
    }

    #[test]
    fn pixelation_averages_each_square_of_the_picture() {
        // Left half black, right half white: a square across the middle is grey.
        let mut base = plain(8, 4, [0, 0, 0, 255]);
        for y in 0..4 {
            for x in 4..8 {
                let i = ((y * 8 + x) * 4) as usize;
                base.data_mut()[i..i + 4].copy_from_slice(&[255, 255, 255, 255]);
            }
        }
        let marks = vec![Arc::new(Mark::Pixelate {
            from: (2.0, 0.0),
            to: (6.0, 4.0),
            block: 8.0,
        })];
        let out = compose(&base, &marks, None).expect("composed");
        let grey = at(&out, 3, 1);
        assert!(grey[0].abs_diff(128) <= 2, "{grey:?}");
        assert_eq!(at(&out, 1, 1), [0, 0, 0, 255], "outside the part");
    }
}
