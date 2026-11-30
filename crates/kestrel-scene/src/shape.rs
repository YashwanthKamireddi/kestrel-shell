//! Material shapes: rounded polygons (cookie, clover, sunny, flower ...) and the morph from one
//! into another.
//!
//! The geometry is a port of androidx `graphics-shapes` (`RoundedPolygon`, `RoundedCorner`,
//! `Feature`, `Morph`, `MeasuredPolygon`, `FeatureMapping`, `FloatMapping`), Copyright The
//! Android Open Source Project, Apache License 2.0
//! (<https://www.apache.org/licenses/LICENSE-2.0>), by way of end-4's QML port
//! (rounded-polygon-qmljs, Apache-2.0). The shape definitions are that port's
//! `material-shapes.js` (Material 3's shape set). Changes from the QML port, back to the androidx behaviour: a
//! corner's feature is its middle cubic (`size / 2` in integer arithmetic; the port's float
//! division matched no corner, so its morphs never paired corners up), the length measure covers
//! the whole curve (`1..=segments`), and feature mappings are inserted in sorted order (the
//! port's `findIndex` put every new one first). Cubic bounds are the approximate (control
//! point) bounds the port's `normalized()` uses.
//!
//! Shapes live in the unit square (y down). A [`ShapeMorph`] pairs two shapes' outlines cubic
//! by cubic once; drawing it at any progress (springs overshoot past 1) is a linear blend of the
//! pairs.

use std::collections::HashMap;
use std::ops::{Add, Div, Mul, Sub};
use std::sync::{Arc, Mutex, OnceLock};

const DISTANCE_EPSILON: f32 = 1e-4;
const ANGLE_EPSILON: f32 = 1e-6;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Pt {
    pub x: f32,
    pub y: f32,
}

const fn pt(x: f32, y: f32) -> Pt {
    Pt { x, y }
}

impl Add for Pt {
    type Output = Pt;
    fn add(self, o: Pt) -> Pt {
        pt(self.x + o.x, self.y + o.y)
    }
}

impl Sub for Pt {
    type Output = Pt;
    fn sub(self, o: Pt) -> Pt {
        pt(self.x - o.x, self.y - o.y)
    }
}

impl Mul<f32> for Pt {
    type Output = Pt;
    fn mul(self, k: f32) -> Pt {
        pt(self.x * k, self.y * k)
    }
}

impl Div<f32> for Pt {
    type Output = Pt;
    fn div(self, k: f32) -> Pt {
        pt(self.x / k, self.y / k)
    }
}

impl Pt {
    fn len(self) -> f32 {
        self.x.hypot(self.y)
    }

    fn dot(self, o: Pt) -> f32 {
        self.x * o.x + self.y * o.y
    }

    fn clockwise(self, o: Pt) -> bool {
        self.x * o.y - self.y * o.x > 0.0
    }

    fn dir(self) -> Pt {
        self / self.len()
    }

    fn rot90(self) -> Pt {
        pt(-self.y, self.x)
    }

    fn lerp(a: Pt, b: Pt, t: f32) -> Pt {
        pt(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t)
    }

    /// Turned `degrees` about `centre` (positive: clockwise on screen, y down).
    fn rotated(self, degrees: f32, centre: Pt) -> Pt {
        let (s, c) = degrees.to_radians().sin_cos();
        let d = self - centre;
        pt(d.x * c - d.y * s, d.x * s + d.y * c) + centre
    }
}

fn convex(prev: Pt, cur: Pt, next: Pt) -> bool {
    (cur - prev).clockwise(next - cur)
}

fn lerp(a: f32, b: f32, t: f32) -> f32 {
    (1.0 - t) * a + t * b
}

fn positive_modulo(v: f32, m: f32) -> f32 {
    ((v % m) + m) % m
}

/// A cubic Bézier: anchor 0, control 0, control 1, anchor 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cubic(pub [f32; 8]);

impl Cubic {
    fn new(a0: Pt, c0: Pt, c1: Pt, a1: Pt) -> Self {
        Cubic([a0.x, a0.y, c0.x, c0.y, c1.x, c1.y, a1.x, a1.y])
    }

    pub fn a0(&self) -> Pt {
        pt(self.0[0], self.0[1])
    }

    pub fn c0(&self) -> Pt {
        pt(self.0[2], self.0[3])
    }

    pub fn c1(&self) -> Pt {
        pt(self.0[4], self.0[5])
    }

    pub fn a1(&self) -> Pt {
        pt(self.0[6], self.0[7])
    }

    fn point(&self, t: f32) -> Pt {
        let u = 1.0 - t;
        self.a0() * (u * u * u)
            + self.c0() * (3.0 * t * u * u)
            + self.c1() * (3.0 * t * t * u)
            + self.a1() * (t * t * t)
    }

    fn zero_length(&self) -> bool {
        (self.0[0] - self.0[6]).abs() < DISTANCE_EPSILON
            && (self.0[1] - self.0[7]).abs() < DISTANCE_EPSILON
    }

    /// Bounds of its anchors and controls (min x, min y, max x, max y).
    fn bounds(&self) -> [f32; 4] {
        let xs = [self.0[0], self.0[2], self.0[4], self.0[6]];
        let ys = [self.0[1], self.0[3], self.0[5], self.0[7]];
        [
            xs.iter().copied().fold(f32::MAX, f32::min),
            ys.iter().copied().fold(f32::MAX, f32::min),
            xs.iter().copied().fold(f32::MIN, f32::max),
            ys.iter().copied().fold(f32::MIN, f32::max),
        ]
    }

    fn split(&self, t: f32) -> (Cubic, Cubic) {
        let u = 1.0 - t;
        let p = self.point(t);
        let (a0, c0, c1, a1) = (self.a0(), self.c0(), self.c1(), self.a1());
        (
            Cubic::new(
                a0,
                a0 * u + c0 * t,
                a0 * (u * u) + c0 * (2.0 * u * t) + c1 * (t * t),
                p,
            ),
            Cubic::new(
                p,
                c0 * (u * u) + c1 * (2.0 * u * t) + a1 * (t * t),
                c1 * u + a1 * t,
                a1,
            ),
        )
    }

    fn map(&self, f: &impl Fn(Pt) -> Pt) -> Cubic {
        Cubic::new(f(self.a0()), f(self.c0()), f(self.c1()), f(self.a1()))
    }

    fn line(p0: Pt, p1: Pt) -> Cubic {
        Cubic::new(
            p0,
            Pt::lerp(p0, p1, 1.0 / 3.0),
            Pt::lerp(p0, p1, 2.0 / 3.0),
            p1,
        )
    }

    fn arc(centre: Pt, p0: Pt, p1: Pt) -> Cubic {
        let d0 = (p0 - centre).dir();
        let d1 = (p1 - centre).dir();
        let (r0, r1) = (d0.rot90(), d1.rot90());
        let clockwise = r0.dot(p1 - centre) >= 0.0;
        let cosa = d0.dot(d1);
        if cosa > 0.999 {
            return Cubic::line(p0, p1);
        }
        let k = (p0 - centre).len() * 4.0 / 3.0
            * ((2.0 * (1.0 - cosa)).sqrt() - (1.0 - cosa * cosa).sqrt())
            / (1.0 - cosa)
            * if clockwise { 1.0 } else { -1.0 };
        Cubic::new(p0, p0 + r0 * k, p1 - r1 * k, p1)
    }
}

/// How a corner is rounded: its radius and how much of the neighbouring sides the curve may
/// use to blend in (smoothing, 0..1).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rounding {
    pub radius: f32,
    pub smoothing: f32,
}

const SHARP: Rounding = Rounding {
    radius: 0.0,
    smoothing: 0.0,
};

const fn round(radius: f32) -> Rounding {
    Rounding {
        radius,
        smoothing: 0.0,
    }
}

const fn smooth(radius: f32, smoothing: f32) -> Rounding {
    Rounding { radius, smoothing }
}

/// One rounded vertex `p1` between `p0` and `p2`.
struct RoundedCorner {
    p1: Pt,
    d1: Pt,
    d2: Pt,
    radius: f32,
    smoothing: f32,
    expected_round_cut: f32,
}

impl RoundedCorner {
    fn new(p0: Pt, p1: Pt, p2: Pt, rounding: Rounding) -> Self {
        let (v01, v21) = (p0 - p1, p2 - p1);
        let (d01, d21) = (v01.len(), v21.len());
        if d01 > 0.0 && d21 > 0.0 {
            let (d1, d2) = (v01 / d01, v21 / d21);
            let cos = d1.dot(d2);
            let sin = (1.0 - cos * cos).sqrt();
            let expected_round_cut = if sin > 1e-3 {
                rounding.radius * (cos + 1.0) / sin
            } else {
                0.0
            };
            Self {
                p1,
                d1,
                d2,
                radius: rounding.radius,
                smoothing: rounding.smoothing,
                expected_round_cut,
            }
        } else {
            Self {
                p1,
                d1: Pt::default(),
                d2: Pt::default(),
                radius: 0.0,
                smoothing: 0.0,
                expected_round_cut: 0.0,
            }
        }
    }

    fn expected_cut(&self) -> f32 {
        (1.0 + self.smoothing) * self.expected_round_cut
    }

    fn cubics(&self, p0: Pt, p2: Pt, cut0: f32, cut1: f32) -> Vec<Cubic> {
        let allowed = cut0.min(cut1);
        if self.expected_round_cut < DISTANCE_EPSILON
            || allowed < DISTANCE_EPSILON
            || self.radius < DISTANCE_EPSILON
        {
            return vec![Cubic::line(self.p1, self.p1)];
        }
        let round_cut = allowed.min(self.expected_round_cut);
        let s0 = self.actual_smoothing(cut0);
        let s1 = self.actual_smoothing(cut1);
        let r = self.radius * round_cut / self.expected_round_cut;
        let centre_distance = (r * r + round_cut * round_cut).sqrt();
        let centre = self.p1 + ((self.d1 + self.d2) / 2.0).dir() * centre_distance;
        let i0 = self.p1 + self.d1 * round_cut;
        let i2 = self.p1 + self.d2 * round_cut;
        let f0 = flanking(round_cut, s0, self.p1, p0, i0, i2, centre, r);
        let f2 = {
            let c = flanking(round_cut, s1, self.p1, p2, i2, i0, centre, r);
            Cubic::new(c.a1(), c.c1(), c.c0(), c.a0())
        };
        vec![f0, Cubic::arc(centre, f0.a1(), f2.a0()), f2]
    }

    fn actual_smoothing(&self, allowed: f32) -> f32 {
        if allowed > self.expected_cut() {
            self.smoothing
        } else if allowed > self.expected_round_cut {
            self.smoothing * (allowed - self.expected_round_cut)
                / (self.expected_cut() - self.expected_round_cut)
        } else {
            0.0
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn flanking(
    round_cut: f32,
    smoothing: f32,
    corner: Pt,
    side_start: Pt,
    hit: Pt,
    other_hit: Pt,
    centre: Pt,
    r: f32,
) -> Cubic {
    let side = (side_start - corner).dir();
    let curve_start = corner + side * (round_cut * (1.0 + smoothing));
    let p = Pt::lerp(hit, (hit + other_hit) / 2.0, smoothing);
    let curve_end = centre + (p - centre).dir() * r;
    let tangent = (curve_end - centre).rot90();
    let anchor_end = line_intersection(side_start, side, curve_end, tangent).unwrap_or(hit);
    let anchor_start = (curve_start + anchor_end * 2.0) / 3.0;
    Cubic::new(curve_start, anchor_start, anchor_end, curve_end)
}

fn line_intersection(p0: Pt, d0: Pt, p1: Pt, d1: Pt) -> Option<Pt> {
    let r = d1.rot90();
    let den = d0.dot(r);
    if den.abs() < DISTANCE_EPSILON {
        return None;
    }
    let num = (p1 - p0).dot(r);
    if den.abs() < DISTANCE_EPSILON * num.abs() {
        return None;
    }
    Some(p0 + d0 * (num / den))
}

/// A piece of an outline: a straight edge, or a corner (convex or not) and its cubics.
#[derive(Clone, Debug)]
struct Feature {
    cubics: Vec<Cubic>,
    /// `None` for an edge.
    convex: Option<bool>,
}

/// A closed outline of rounded corners and the edges between them.
#[derive(Clone, Debug)]
pub struct Polygon {
    features: Vec<Feature>,
    pub centre: Pt,
    pub cubics: Vec<Cubic>,
}

impl Polygon {
    fn new(features: Vec<Feature>, centre: Pt) -> Self {
        let cubics = cubic_list(&features, centre);
        Self {
            features,
            centre,
            cubics,
        }
    }

    fn map(&self, f: impl Fn(Pt) -> Pt) -> Self {
        let features = self
            .features
            .iter()
            .map(|ft| Feature {
                cubics: ft.cubics.iter().map(|c| c.map(&f)).collect(),
                convex: ft.convex,
            })
            .collect();
        Polygon::new(features, f(self.centre))
    }

    fn rotated(&self, degrees: f32) -> Self {
        self.map(|p| p.rotated(degrees, Pt::default()))
    }

    fn scaled(&self, sx: f32, sy: f32) -> Self {
        self.map(|p| pt(p.x * sx, p.y * sy))
    }

    fn bounds(&self) -> [f32; 4] {
        self.cubics.iter().fold(
            [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
            |[a, b, c, d], cubic| {
                let [x0, y0, x1, y1] = cubic.bounds();
                [a.min(x0), b.min(y0), c.max(x1), d.max(y1)]
            },
        )
    }

    /// Fitted into the unit square, centred.
    fn normalized(&self) -> Self {
        let [l, t, r, b] = self.bounds();
        let (w, h) = (r - l, b - t);
        let side = w.max(h);
        let (ox, oy) = ((side - w) / 2.0 - l, (side - h) / 2.0 - t);
        self.map(|p| pt((p.x + ox) / side, (p.y + oy) / side))
    }

    fn from_vertices(
        vertices: &[Pt],
        rounding: Rounding,
        per_vertex: Option<&[Rounding]>,
        centre: Option<Pt>,
    ) -> Self {
        let n = vertices.len();
        let corners: Vec<RoundedCorner> = (0..n)
            .map(|i| {
                let r = per_vertex
                    .and_then(|p| p.get(i))
                    .copied()
                    .unwrap_or(rounding);
                RoundedCorner::new(
                    vertices[(i + n - 1) % n],
                    vertices[i],
                    vertices[(i + 1) % n],
                    r,
                )
            })
            .collect();
        // For each side, how much of each end's cut fits: (of the round cut, of the smoothing).
        let adjust: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                let (a, b) = (&corners[i], &corners[(i + 1) % n]);
                let round = a.expected_round_cut + b.expected_round_cut;
                let cut = a.expected_cut() + b.expected_cut();
                let side = (vertices[i] - vertices[(i + 1) % n]).len();
                if round > side {
                    (side / round, 0.0)
                } else if cut > side {
                    (1.0, (side - round) / (cut - round))
                } else {
                    (1.0, 1.0)
                }
            })
            .collect();
        let rounded: Vec<Vec<Cubic>> = (0..n)
            .map(|i| {
                let c = &corners[i];
                let allowed = |delta: usize| {
                    let (round, cut) = adjust[(i + n - 1 + delta) % n];
                    c.expected_round_cut * round + (c.expected_cut() - c.expected_round_cut) * cut
                };
                c.cubics(
                    vertices[(i + n - 1) % n],
                    vertices[(i + 1) % n],
                    allowed(0),
                    allowed(1),
                )
            })
            .collect();
        let mut features = Vec::with_capacity(2 * n);
        for i in 0..n {
            let (prev, next) = ((i + n - 1) % n, (i + 1) % n);
            features.push(Feature {
                cubics: rounded[i].clone(),
                convex: Some(convex(vertices[prev], vertices[i], vertices[next])),
            });
            let end = rounded[i].last().map_or(vertices[i], Cubic::a1);
            let start = rounded[next].first().map_or(vertices[next], Cubic::a0);
            features.push(Feature {
                cubics: vec![Cubic::line(end, start)],
                convex: None,
            });
        }
        let centre =
            centre.unwrap_or_else(|| vertices.iter().fold(Pt::default(), |s, v| s + *v) / n as f32);
        Polygon::new(features, centre)
    }

    fn regular(n: usize, radius: f32, centre: Pt, rounding: Rounding) -> Self {
        let vertices: Vec<Pt> = (0..n)
            .map(|i| {
                let a = std::f32::consts::PI / n as f32 * 2.0 * i as f32;
                pt(a.cos(), a.sin()) * radius + centre
            })
            .collect();
        Polygon::from_vertices(&vertices, rounding, None, Some(centre))
    }

    fn circle(n: usize) -> Self {
        let r = 1.0 / (std::f32::consts::PI / n as f32).cos();
        Polygon::regular(n, r, Pt::default(), round(1.0))
    }

    fn rectangle(w: f32, h: f32, rounding: Rounding, per_vertex: Option<&[Rounding]>) -> Self {
        let (l, t, r, b) = (-w / 2.0, -h / 2.0, w / 2.0, h / 2.0);
        Polygon::from_vertices(
            &[pt(r, b), pt(l, b), pt(l, t), pt(r, t)],
            rounding,
            per_vertex,
            Some(Pt::default()),
        )
    }

    fn star(n: usize, inner: f32, rounding: Rounding) -> Self {
        let step = std::f32::consts::PI / n as f32;
        let vertices: Vec<Pt> = (0..2 * n)
            .map(|i| {
                let r = if i % 2 == 0 { 1.0 } else { inner };
                let a = step * i as f32;
                pt(a.cos() * r, a.sin() * r)
            })
            .collect();
        Polygon::from_vertices(&vertices, rounding, None, Some(Pt::default()))
    }

    /// `points` repeated `reps` times about the unit square's centre (`customPolygon`).
    fn custom(points: &[(f32, f32, Rounding)], reps: usize) -> Self {
        let centre = pt(0.5, 0.5);
        let mut vertices = Vec::with_capacity(points.len() * reps);
        let mut roundings = Vec::with_capacity(points.len() * reps);
        for i in 0..points.len() * reps {
            let (x, y, r) = points[i % points.len()];
            let turn = (i / points.len()) as f32 * 360.0 / reps as f32;
            vertices.push(pt(x, y).rotated(turn, centre));
            roundings.push(r);
        }
        Polygon::from_vertices(&vertices, SHARP, Some(&roundings), Some(centre))
    }
}

/// The features' cubics in order, zero-length ones dropped, the first corner split in its
/// middle so the outline starts there, and the last end snapped onto the first start.
fn cubic_list(features: &[Feature], centre: Pt) -> Vec<Cubic> {
    let mut result = Vec::new();
    let mut first: Option<Cubic> = None;
    let mut last: Option<Cubic> = None;
    let (split_start, split_end) = match features.first() {
        Some(f) if f.cubics.len() == 3 => {
            let (a, b) = f.cubics[1].split(0.5);
            (Some(vec![f.cubics[0], a]), Some(vec![b, f.cubics[2]]))
        }
        _ => (None, None),
    };
    for i in 0..=features.len() {
        let cubics: &[Cubic] = if i == 0 && split_end.is_some() {
            split_end.as_deref().unwrap_or_default()
        } else if i == features.len() {
            match &split_start {
                Some(s) => s,
                None => break,
            }
        } else {
            &features[i].cubics
        };
        for c in cubics {
            if !c.zero_length() {
                if let Some(l) = last {
                    result.push(l);
                }
                last = Some(*c);
                if first.is_none() {
                    first = Some(*c);
                }
            } else if let Some(l) = last.as_mut() {
                l.0[6] = c.0[6];
                l.0[7] = c.0[7];
            }
        }
    }
    match (first, last) {
        (Some(f), Some(mut l)) => {
            l.0[6] = f.0[0];
            l.0[7] = f.0[1];
            result.push(l);
        }
        _ => result.push(Cubic::new(centre, centre, centre, centre)),
    }
    result
}

// ── Measuring and matching outlines (androidx PolygonMeasure, FeatureMapping, Morph) ──────────

/// A cubic's length, approximated by three chords.
fn measure(c: &Cubic) -> f32 {
    closest_progress(c, f32::INFINITY).1
}

/// Where along `c` its length reaches `threshold` (as `t`), and the length measured.
fn closest_progress(c: &Cubic, threshold: f32) -> (f32, f32) {
    const SEGMENTS: usize = 3;
    let (mut total, mut remainder, mut prev) = (0.0, threshold, c.a0());
    for i in 1..=SEGMENTS {
        let progress = i as f32 / SEGMENTS as f32;
        let p = c.point(progress);
        let segment = (p - prev).len();
        if segment >= remainder {
            return (
                progress - (1.0 - remainder / segment) / SEGMENTS as f32,
                threshold,
            );
        }
        remainder -= segment;
        total += segment;
        prev = p;
    }
    (1.0, total)
}

#[derive(Clone, Copy, Debug)]
struct Measured {
    cubic: Cubic,
    start: f32,
    end: f32,
}

impl Measured {
    fn cut(&self, at: f32) -> (Measured, Measured) {
        let at = at.clamp(self.start.min(self.end), self.start.max(self.end));
        let relative = (at - self.start) / (self.end - self.start);
        let t = closest_progress(&self.cubic, relative * measure(&self.cubic)).0;
        let (a, b) = self.cubic.split(t);
        (
            Measured {
                cubic: a,
                start: self.start,
                end: at,
            },
            Measured {
                cubic: b,
                start: at,
                end: self.end,
            },
        )
    }
}

/// A corner's place along the outline (0..1), whether it is convex, and the point it is
/// matched by (the middle of its two ends).
#[derive(Clone, Copy, Debug)]
struct Placed {
    progress: f32,
    convex: bool,
    at: Pt,
}

struct MeasuredPolygon {
    corners: Vec<Placed>,
    cubics: Vec<Measured>,
}

impl MeasuredPolygon {
    fn from_parts(corners: Vec<Placed>, cubics: &[Cubic], progress: &[f32]) -> Self {
        let mut measured = Vec::with_capacity(cubics.len());
        let mut start = 0.0;
        for (i, c) in cubics.iter().enumerate() {
            if progress[i + 1] - progress[i] > DISTANCE_EPSILON {
                measured.push(Measured {
                    cubic: *c,
                    start,
                    end: progress[i + 1],
                });
                start = progress[i + 1];
            }
        }
        if let Some(last) = measured.last_mut() {
            last.end = 1.0;
        }
        Self {
            corners,
            cubics: measured,
        }
    }

    fn of(polygon: &Polygon) -> Self {
        let mut cubics = Vec::new();
        let mut corner_at: Vec<(usize, bool, Pt)> = Vec::new();
        for f in &polygon.features {
            for (j, c) in f.cubics.iter().enumerate() {
                if let Some(convex) = f.convex
                    && j == f.cubics.len() / 2
                {
                    let a = f.cubics[0].a0();
                    let b = f.cubics[f.cubics.len() - 1].a1();
                    corner_at.push((cubics.len(), convex, (a + b) / 2.0));
                }
                cubics.push(*c);
            }
        }
        let mut measures = Vec::with_capacity(cubics.len() + 1);
        measures.push(0.0);
        for c in &cubics {
            let last = *measures.last().unwrap_or(&0.0);
            measures.push(last + measure(c));
        }
        let total = measures
            .last()
            .copied()
            .unwrap_or(1.0)
            .max(f32::MIN_POSITIVE);
        let progress: Vec<f32> = measures.iter().map(|m| m / total).collect();
        let corners = corner_at
            .into_iter()
            .map(|(ix, convex, at)| Placed {
                progress: positive_modulo((progress[ix] + progress[ix + 1]) / 2.0, 1.0),
                convex,
                at,
            })
            .collect();
        Self::from_parts(corners, &cubics, &progress)
    }

    /// The same outline starting at `cut` (its progress shifted so `cut` is 0).
    fn cut_and_shift(&self, cut: f32) -> Self {
        if cut < DISTANCE_EPSILON || self.cubics.is_empty() {
            return Self {
                corners: self.corners.clone(),
                cubics: self.cubics.clone(),
            };
        }
        let target = self
            .cubics
            .iter()
            .position(|c| cut >= c.start && cut <= c.end)
            .unwrap_or(self.cubics.len() - 1);
        let (b1, b2) = self.cubics[target].cut(cut);
        let n = self.cubics.len();
        let mut cubics = vec![b2.cubic];
        for i in 1..n {
            cubics.push(self.cubics[(i + target) % n].cubic);
        }
        cubics.push(b1.cubic);
        let mut progress = Vec::with_capacity(n + 2);
        for i in 0..n + 2 {
            if i == 0 {
                progress.push(0.0);
            } else if i == n + 1 {
                progress.push(1.0);
            } else {
                let ix = (target + i - 1) % n;
                progress.push(positive_modulo(self.cubics[ix].end - cut, 1.0));
            }
        }
        let corners = self
            .corners
            .iter()
            .map(|c| Placed {
                progress: positive_modulo(c.progress - cut, 1.0),
                ..*c
            })
            .collect();
        Self::from_parts(corners, &cubics, &progress)
    }
}

fn in_range(p: f32, from: f32, to: f32) -> bool {
    if to >= from {
        p >= from && p <= to
    } else {
        p >= from || p <= to
    }
}

/// A piecewise-linear map between two outlines' progress (androidx `DoubleMapper`).
struct Mapper {
    source: Vec<f32>,
    target: Vec<f32>,
}

impl Mapper {
    fn map(&self, x: f32) -> f32 {
        linear_map(&self.source, &self.target, x)
    }

    fn map_back(&self, x: f32) -> f32 {
        linear_map(&self.target, &self.source, x)
    }
}

fn linear_map(xs: &[f32], ys: &[f32], x: f32) -> f32 {
    let n = xs.len();
    let start = (0..n)
        .find(|&i| in_range(x, xs[i], xs[(i + 1) % n]))
        .unwrap_or(0);
    let end = (start + 1) % n;
    let size_x = positive_modulo(xs[end] - xs[start], 1.0);
    let size_y = positive_modulo(ys[end] - ys[start], 1.0);
    let along = if size_x < 0.001 {
        0.5
    } else {
        positive_modulo(x - xs[start], 1.0) / size_x
    };
    positive_modulo(ys[start] + size_y * along, 1.0)
}

fn progress_distance(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(1.0 - d)
}

/// Pairs the two outlines' corners, nearest first, keeping the pairs in the same order round
/// both outlines (androidx `featureMapper`).
fn feature_mapper(c1: &[Placed], c2: &[Placed]) -> Mapper {
    let mut pairs: Vec<(f32, usize, usize)> = Vec::new();
    for (i, a) in c1.iter().enumerate() {
        for (j, b) in c2.iter().enumerate() {
            if a.convex == b.convex {
                let d = a.at - b.at;
                pairs.push((d.dot(d), i, j));
            }
        }
    }
    pairs.sort_by(|a, b| a.0.total_cmp(&b.0));
    let mapping: Vec<(f32, f32)> = match pairs.len() {
        0 => vec![(0.0, 0.0), (0.5, 0.5)],
        1 => {
            let (p1, p2) = (c1[pairs[0].1].progress, c2[pairs[0].2].progress);
            vec![(p1, p2), ((p1 + 0.5) % 1.0, (p2 + 0.5) % 1.0)]
        }
        _ => {
            let mut mapping: Vec<(f32, f32)> = Vec::new();
            let (mut used1, mut used2) = (vec![false; c1.len()], vec![false; c2.len()]);
            for &(_, i, j) in &pairs {
                if used1[i] || used2[j] {
                    continue;
                }
                let (p1, p2) = (c1[i].progress, c2[j].progress);
                let at = mapping.partition_point(|m| m.0 < p1);
                if mapping.get(at).is_some_and(|m| m.0 == p1) {
                    continue;
                }
                let n = mapping.len();
                if n >= 1 {
                    let (b1, b2) = mapping[(at + n - 1) % n];
                    let (a1, a2) = mapping[at % n];
                    if progress_distance(p1, b1) < DISTANCE_EPSILON
                        || progress_distance(p1, a1) < DISTANCE_EPSILON
                        || progress_distance(p2, b2) < DISTANCE_EPSILON
                        || progress_distance(p2, a2) < DISTANCE_EPSILON
                    {
                        continue;
                    }
                    if n > 1 && !in_range(p2, b2, a2) {
                        continue;
                    }
                }
                mapping.insert(at, (p1, p2));
                used1[i] = true;
                used2[j] = true;
            }
            mapping
        }
    };
    Mapper {
        source: mapping.iter().map(|m| m.0).collect(),
        target: mapping.iter().map(|m| m.1).collect(),
    }
}

/// Two outlines cut into the same number of cubics, paired up: drawing the pairs blended at
/// `t` is the shape `t` of the way from one to the other.
#[derive(Debug)]
pub struct ShapeMorph {
    pub pairs: Vec<(Cubic, Cubic)>,
    pub from_centre: Pt,
    pub to_centre: Pt,
}

impl ShapeMorph {
    fn new(p1: &Polygon, p2: &Polygon) -> Self {
        let m1 = MeasuredPolygon::of(p1);
        let m2 = MeasuredPolygon::of(p2);
        let mapper = feature_mapper(&m1.corners, &m2.corners);
        let cut2 = mapper.map(0.0);
        let m2 = m2.cut_and_shift(cut2);
        let mut pairs = Vec::new();
        let (mut i1, mut i2) = (0, 0);
        let mut b1 = m1.cubics.get(i1).copied();
        i1 += 1;
        let mut b2 = m2.cubics.get(i2).copied();
        i2 += 1;
        while let (Some(c1), Some(c2)) = (b1, b2) {
            let e1 = if i1 == m1.cubics.len() { 1.0 } else { c1.end };
            let e2 = if i2 == m2.cubics.len() {
                1.0
            } else {
                mapper.map_back(positive_modulo(c2.end + cut2, 1.0))
            };
            let min = e1.min(e2);
            let (seg1, next1) = if e1 > min + ANGLE_EPSILON {
                let (a, b) = c1.cut(min);
                (a, Some(b))
            } else {
                let n = m1.cubics.get(i1).copied();
                i1 += 1;
                (c1, n)
            };
            let (seg2, next2) = if e2 > min + ANGLE_EPSILON {
                let (a, b) = c2.cut(positive_modulo(mapper.map(min) - cut2, 1.0));
                (a, Some(b))
            } else {
                let n = m2.cubics.get(i2).copied();
                i2 += 1;
                (c2, n)
            };
            pairs.push((seg1.cubic, seg2.cubic));
            b1 = next1;
            b2 = next2;
        }
        Self {
            pairs,
            from_centre: p1.centre,
            to_centre: p2.centre,
        }
    }

    /// The outline at `t` (0: the first shape, 1: the second; past either end it extrapolates,
    /// as a spring's overshoot does), each cubic as its eight coordinates in the unit square;
    /// the last one ends exactly where the first starts.
    pub fn cubics_at(&self, t: f32, mut each: impl FnMut([f32; 8])) {
        let n = self.pairs.len();
        let mut first = [0.0; 2];
        for (i, (a, b)) in self.pairs.iter().enumerate() {
            let mut c = [0.0; 8];
            for (k, v) in c.iter_mut().enumerate() {
                *v = lerp(a.0[k], b.0[k], t);
            }
            if i == 0 {
                first = [c[0], c[1]];
            }
            if i == n - 1 {
                c[6] = first[0];
                c[7] = first[1];
            }
            each(c);
        }
    }

    /// The point a turn spins about at `t`: the shapes' own centres (not the unit square's:
    /// an odd shape fitted into the square sits off its middle).
    pub fn centre_at(&self, t: f32) -> (f32, f32) {
        let c = Pt::lerp(self.from_centre, self.to_centre, t);
        (c.x, c.y)
    }
}

// ── The shapes (material-shapes.js) ────────────────────────────────────────────────────────

/// The Material 3 Expressive shapes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shape {
    Circle,
    Square,
    Slanted,
    Arch,
    Fan,
    Arrow,
    SemiCircle,
    Oval,
    Pill,
    Triangle,
    Diamond,
    ClamShell,
    Pentagon,
    Gem,
    Sunny,
    VerySunny,
    Cookie4,
    Cookie6,
    Cookie7,
    Cookie9,
    Cookie12,
    Ghostish,
    Clover4,
    Clover8,
    Burst,
    SoftBurst,
    Boom,
    SoftBoom,
    Flower,
    Puffy,
    PuffyDiamond,
    PixelCircle,
    PixelTriangle,
    Bun,
    Heart,
}

impl Shape {
    pub const ALL: [Shape; 35] = [
        Shape::Circle,
        Shape::Square,
        Shape::Slanted,
        Shape::Arch,
        Shape::Fan,
        Shape::Arrow,
        Shape::SemiCircle,
        Shape::Oval,
        Shape::Pill,
        Shape::Triangle,
        Shape::Diamond,
        Shape::ClamShell,
        Shape::Pentagon,
        Shape::Gem,
        Shape::Sunny,
        Shape::VerySunny,
        Shape::Cookie4,
        Shape::Cookie6,
        Shape::Cookie7,
        Shape::Cookie9,
        Shape::Cookie12,
        Shape::Ghostish,
        Shape::Clover4,
        Shape::Clover8,
        Shape::Burst,
        Shape::SoftBurst,
        Shape::Boom,
        Shape::SoftBoom,
        Shape::Flower,
        Shape::Puffy,
        Shape::PuffyDiamond,
        Shape::PixelCircle,
        Shape::PixelTriangle,
        Shape::Bun,
        Shape::Heart,
    ];

    /// Its outline in the unit square, built once.
    pub fn polygon(self) -> &'static Polygon {
        static ALL: OnceLock<Vec<Polygon>> = OnceLock::new();
        &ALL.get_or_init(|| Shape::ALL.iter().map(|s| s.build()).collect())[self as usize]
    }

    fn build(self) -> Polygon {
        const R15: Rounding = round(0.15);
        const R20: Rounding = round(0.2);
        const R30: Rounding = round(0.3);
        const R50: Rounding = round(0.5);
        const R100: Rounding = round(1.0);
        let c = Polygon::custom;
        let p = match self {
            Shape::Circle => Polygon::circle(10).rotated(45.0),
            Shape::Square => Polygon::rectangle(1.0, 1.0, R30, None),
            Shape::Slanted => c(
                &[
                    (0.926, 0.970, smooth(0.189, 0.811)),
                    (-0.021, 0.967, smooth(0.187, 0.057)),
                ],
                2,
            ),
            Shape::Arch => Polygon::rectangle(1.0, 1.0, SHARP, Some(&[R20, R20, R100, R100])),
            Shape::Fan => c(
                &[
                    (1.004, 1.000, smooth(0.148, 0.417)),
                    (0.000, 1.000, round(0.151)),
                    (0.000, -0.003, round(0.148)),
                    (0.978, 0.020, round(0.803)),
                ],
                1,
            ),
            Shape::Arrow => c(
                &[
                    (1.225, 1.060, round(0.211)),
                    (0.500, 0.892, round(0.313)),
                    (-0.216, 1.050, round(0.207)),
                    (0.499, -0.160, smooth(0.215, 1.0)),
                ],
                1,
            ),
            Shape::SemiCircle => Polygon::rectangle(1.6, 1.0, SHARP, Some(&[R20, R20, R100, R100])),
            Shape::Oval => Polygon::circle(8)
                .rotated(-90.0)
                .scaled(1.0, 0.64)
                .rotated(135.0),
            Shape::Pill => c(
                &[
                    (0.428, -0.001, round(0.426)),
                    (0.961, 0.039, round(0.426)),
                    (1.001, 0.428, SHARP),
                    (1.000, 0.609, R100),
                ],
                2,
            )
            .rotated(180.0),
            Shape::Triangle => Polygon::regular(3, 1.0, pt(0.5, 0.5), R20).rotated(30.0),
            Shape::Diamond => c(
                &[
                    (0.500, 1.096, smooth(0.151, 0.524)),
                    (0.040, 0.500, round(0.159)),
                ],
                2,
            ),
            Shape::ClamShell => c(
                &[
                    (0.829, 0.841, round(0.159)),
                    (0.171, 0.841, round(0.159)),
                    (-0.020, 0.500, round(0.140)),
                ],
                2,
            ),
            Shape::Pentagon => c(
                &[
                    (0.828, 0.970, round(0.169)),
                    (0.172, 0.970, round(0.169)),
                    (-0.030, 0.365, round(0.164)),
                    (0.500, -0.009, round(0.172)),
                    (1.030, 0.365, round(0.164)),
                ],
                1,
            ),
            Shape::Gem => c(
                &[
                    (1.005, 0.792, round(0.208)),
                    (0.5, 1.023, smooth(0.241, 0.778)),
                    (-0.005, 0.792, round(0.208)),
                    (0.073, 0.258, round(0.228)),
                    (0.5, 0.000, smooth(0.241, 0.778)),
                    (0.927, 0.258, round(0.228)),
                ],
                1,
            ),
            Shape::Sunny => Polygon::star(8, 0.8, R15).rotated(45.0),
            Shape::VerySunny => c(
                &[(0.500, 1.080, round(0.085)), (0.358, 0.843, round(0.085))],
                8,
            )
            .rotated(-45.0),
            Shape::Cookie4 => c(
                &[(1.237, 1.236, round(0.258)), (0.500, 0.918, round(0.233))],
                4,
            ),
            Shape::Cookie6 => c(
                &[(0.723, 0.884, round(0.394)), (0.500, 1.099, round(0.398))],
                6,
            ),
            Shape::Cookie7 => Polygon::star(7, 0.75, R50)
                .normalized()
                .rotated(5.0 * 360.0 / 28.0),
            Shape::Cookie9 => Polygon::star(9, 0.8, R50).rotated(30.0),
            Shape::Cookie12 => Polygon::star(12, 0.8, R50).rotated(30.0),
            Shape::Ghostish => c(
                &[
                    (1.000, 1.140, smooth(0.254, 0.106)),
                    (0.575, 0.906, round(0.253)),
                    (0.425, 0.906, round(0.253)),
                    (0.000, 1.140, smooth(0.254, 0.106)),
                    (0.000, 0.000, R100),
                    (0.500, 0.000, R100),
                    (1.000, 0.000, R100),
                ],
                1,
            ),
            Shape::Clover4 => c(
                &[
                    (1.099, 0.725, round(0.476)),
                    (0.725, 1.099, round(0.476)),
                    (0.500, 0.926, SHARP),
                ],
                4,
            ),
            Shape::Clover8 => c(&[(0.758, 1.101, round(0.209)), (0.500, 0.964, SHARP)], 8),
            Shape::Burst => c(
                &[(0.592, 0.842, round(0.006)), (0.500, 1.006, round(0.006))],
                12,
            )
            .rotated(-60.0),
            Shape::SoftBurst => c(
                &[(0.193, 0.277, round(0.053)), (0.176, 0.055, round(0.053))],
                10,
            )
            .rotated(180.0),
            Shape::Boom => c(
                &[(0.457, 0.296, round(0.007)), (0.500, -0.051, round(0.007))],
                15,
            )
            .rotated(120.0),
            Shape::SoftBoom => c(
                &[
                    (0.733, 0.454, SHARP),
                    (0.839, 0.437, round(0.532)),
                    (0.949, 0.449, smooth(0.439, 1.0)),
                    (0.998, 0.478, round(0.174)),
                    (0.998, 0.522, round(0.174)),
                    (0.949, 0.551, smooth(0.439, 1.0)),
                    (0.839, 0.563, round(0.532)),
                    (0.733, 0.546, SHARP),
                ],
                16,
            )
            .rotated(45.0)
            .rotated(-360.0 / 16.0),
            Shape::Flower => c(
                &[
                    (0.370, 0.187, SHARP),
                    (0.416, 0.049, round(0.381)),
                    (0.479, 0.001, round(0.095)),
                    (0.521, 0.001, round(0.095)),
                    (0.584, 0.049, round(0.381)),
                    (0.630, 0.187, SHARP),
                ],
                8,
            )
            .rotated(135.0),
            Shape::Puffy => c(
                &[
                    (1.003, 0.563, round(0.255)),
                    (0.940, 0.656, round(0.126)),
                    (0.881, 0.654, SHARP),
                    (0.926, 0.711, round(0.660)),
                    (0.914, 0.851, round(0.660)),
                    (0.777, 0.998, round(0.360)),
                    (0.722, 0.872, SHARP),
                    (0.717, 0.934, round(0.574)),
                    (0.670, 1.035, round(0.426)),
                    (0.545, 1.040, round(0.405)),
                    (0.500, 0.947, SHARP),
                    (0.500, 1.0 - 0.053, SHARP),
                    (1.0 - 0.545, 1.0 + 0.040, round(0.405)),
                    (1.0 - 0.670, 1.0 + 0.035, round(0.426)),
                    (1.0 - 0.717, 1.0 - 0.066, round(0.574)),
                    (1.0 - 0.722, 1.0 - 0.128, SHARP),
                    (1.0 - 0.777, 1.0 - 0.002, round(0.360)),
                    (1.0 - 0.914, 1.0 - 0.149, round(0.660)),
                    (1.0 - 0.926, 1.0 - 0.289, round(0.660)),
                    (1.0 - 0.881, 1.0 - 0.346, SHARP),
                    (1.0 - 0.940, 1.0 - 0.344, round(0.126)),
                    (-0.003, 1.0 - 0.437, round(0.255)),
                ],
                2,
            )
            .scaled(1.0, 0.742),
            Shape::PuffyDiamond => c(
                &[
                    (0.870, 0.130, round(0.146)),
                    (0.818, 0.357, SHARP),
                    (1.000, 0.332, round(0.853)),
                    (1.000, 1.0 - 0.332, round(0.853)),
                    (0.818, 1.0 - 0.357, SHARP),
                ],
                4,
            )
            .rotated(90.0),
            Shape::PixelCircle => c(
                &[
                    (1.000, 0.704, SHARP),
                    (0.926, 0.704, SHARP),
                    (0.926, 0.852, SHARP),
                    (0.843, 0.852, SHARP),
                    (0.843, 0.935, SHARP),
                    (0.704, 0.935, SHARP),
                    (0.704, 1.000, SHARP),
                    (0.500, 1.000, SHARP),
                    (1.0 - 0.704, 1.000, SHARP),
                    (1.0 - 0.704, 0.935, SHARP),
                    (1.0 - 0.843, 0.935, SHARP),
                    (1.0 - 0.843, 0.852, SHARP),
                    (1.0 - 0.926, 0.852, SHARP),
                    (1.0 - 0.926, 0.704, SHARP),
                    (0.000, 0.704, SHARP),
                ],
                2,
            ),
            Shape::PixelTriangle => c(
                &[
                    (0.888, 1.0 - 0.439, SHARP),
                    (0.789, 1.0 - 0.439, SHARP),
                    (0.789, 1.0 - 0.344, SHARP),
                    (0.675, 1.0 - 0.344, SHARP),
                    (0.674, 1.0 - 0.265, SHARP),
                    (0.560, 1.0 - 0.265, SHARP),
                    (0.560, 1.0 - 0.170, SHARP),
                    (0.421, 1.0 - 0.170, SHARP),
                    (0.421, 1.0 - 0.087, SHARP),
                    (0.287, 1.0 - 0.087, SHARP),
                    (0.287, 1.0 - 0.000, SHARP),
                    (0.113, 1.0 - 0.000, SHARP),
                    (0.110, 0.500, SHARP),
                    (0.113, 0.000, SHARP),
                    (0.287, 0.000, SHARP),
                    (0.287, 0.087, SHARP),
                    (0.421, 0.087, SHARP),
                    (0.421, 0.170, SHARP),
                    (0.560, 0.170, SHARP),
                    (0.560, 0.265, SHARP),
                    (0.674, 0.265, SHARP),
                    (0.675, 0.344, SHARP),
                    (0.789, 0.344, SHARP),
                    (0.789, 0.439, SHARP),
                    (0.888, 0.439, SHARP),
                ],
                1,
            ),
            Shape::Bun => c(
                &[
                    (0.796, 0.500, SHARP),
                    (0.853, 0.518, R100),
                    (0.992, 0.631, R100),
                    (0.968, 1.000, R100),
                    (0.032, 1.0 - 0.000, R100),
                    (0.008, 1.0 - 0.369, R100),
                    (0.147, 1.0 - 0.482, R100),
                    (0.204, 1.0 - 0.500, SHARP),
                ],
                2,
            ),
            Shape::Heart => c(
                &[
                    (0.782, 0.611, SHARP),
                    (0.499, 0.946, round(0.0)),
                    (0.2175, 0.611, SHARP),
                    (-0.064, 0.276, R100),
                    (0.208, -0.066, round(0.958)),
                    (0.500, 0.268, round(0.016)),
                    (0.792, -0.066, round(0.958)),
                    (1.064, 0.276, R100),
                ],
                1,
            ),
        };
        p.normalized()
    }
}

/// The morph from `from` to `to`, built once per pair and shared (matching two outlines is the
/// costly part; a morph never changes afterwards).
pub fn morph(from: Shape, to: Shape) -> Arc<ShapeMorph> {
    type Morphs = HashMap<(Shape, Shape), Arc<ShapeMorph>>;
    static CACHE: OnceLock<Mutex<Morphs>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    let mut cache = cache
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    cache
        .entry((from, to))
        .or_insert_with(|| Arc::new(ShapeMorph::new(from.polygon(), to.polygon())))
        .clone()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shape_fills_the_unit_square() {
        for s in Shape::ALL {
            let [l, t, r, b] = s.polygon().bounds();
            assert!(l > -1e-3 && t > -1e-3 && r < 1.001 && b < 1.001, "{s:?}");
            assert!((r - l).max(b - t) > 0.999, "{s:?}");
        }
    }

    #[test]
    fn a_morph_starts_on_one_shape_and_ends_on_the_other() {
        let m = morph(Shape::Cookie12, Shape::Clover4);
        let mut start = Vec::new();
        m.cubics_at(0.0, |c| start.push(c));
        let mut end = Vec::new();
        m.cubics_at(1.0, |c| end.push(c));
        // Every drawn point lies on its own shape's outline box.
        let inside = |cs: &[[f32; 8]], s: Shape| {
            let [l, t, r, b] = s.polygon().bounds();
            cs.iter().all(|c| {
                c[0] >= l - 1e-3 && c[0] <= r + 1e-3 && c[1] >= t - 1e-3 && c[1] <= b + 1e-3
            })
        };
        assert!(inside(&start, Shape::Cookie12) && inside(&end, Shape::Clover4));
        assert!(start.len() >= Shape::Cookie12.polygon().cubics.len() / 2);
    }
}
