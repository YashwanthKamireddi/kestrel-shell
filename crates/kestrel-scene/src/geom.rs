//! Rectangles: layer geometry in (fractional) pixels, and whole-pixel areas for clips and damage.

/// A layer's box in pixels: origin and size, fractional while it moves.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Self {
        Self { x, y, w, h }
    }

    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && y >= self.y && x < self.x + self.w && y < self.y + self.h
    }
}

/// Whole pixels, half-open: `x0..x1` × `y0..y1`. Clips and damage are in these units.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Px {
    pub x0: i32,
    pub y0: i32,
    pub x1: i32,
    pub y1: i32,
}

impl Px {
    pub const EMPTY: Px = Px {
        x0: 0,
        y0: 0,
        x1: 0,
        y1: 0,
    };

    pub const fn new(x0: i32, y0: i32, x1: i32, y1: i32) -> Self {
        Self { x0, y0, x1, y1 }
    }

    /// Every pixel `r` touches, plus `margin` pixels around it (anti-aliased edges spill).
    pub fn around(r: Rect, margin: i32) -> Self {
        Self {
            x0: r.x.floor() as i32 - margin,
            y0: r.y.floor() as i32 - margin,
            x1: (r.x + r.w).ceil() as i32 + margin,
            y1: (r.y + r.h).ceil() as i32 + margin,
        }
    }

    /// `r` with its edges rounded to the nearest pixel: a clip edge lands on a pixel boundary.
    pub fn rounded(r: Rect) -> Self {
        Self {
            x0: r.x.round() as i32,
            y0: r.y.round() as i32,
            x1: (r.x + r.w).round() as i32,
            y1: (r.y + r.h).round() as i32,
        }
    }

    pub fn is_empty(&self) -> bool {
        self.x0 >= self.x1 || self.y0 >= self.y1
    }

    pub fn width(&self) -> i32 {
        (self.x1 - self.x0).max(0)
    }

    pub fn height(&self) -> i32 {
        (self.y1 - self.y0).max(0)
    }

    pub fn area(&self) -> i64 {
        i64::from(self.width()) * i64::from(self.height())
    }

    /// The overlap, or [`Px::EMPTY`].
    pub fn intersect(&self, o: &Px) -> Px {
        let r = Px {
            x0: self.x0.max(o.x0),
            y0: self.y0.max(o.y0),
            x1: self.x1.min(o.x1),
            y1: self.y1.min(o.y1),
        };
        if r.is_empty() { Px::EMPTY } else { r }
    }

    /// The smallest area holding both (an empty one adds nothing).
    pub fn union(&self, o: &Px) -> Px {
        if self.is_empty() {
            return *o;
        }
        if o.is_empty() {
            return *self;
        }
        Px {
            x0: self.x0.min(o.x0),
            y0: self.y0.min(o.y0),
            x1: self.x1.max(o.x1),
            y1: self.y1.max(o.y1),
        }
    }

    pub fn overlaps(&self, o: &Px) -> bool {
        !self.intersect(o).is_empty()
    }

    pub fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x0 && y >= self.y0 && x < self.x1 && y < self.y1
    }

    pub fn to_rect(self) -> Rect {
        Rect::new(
            self.x0 as f32,
            self.y0 as f32,
            self.width() as f32,
            self.height() as f32,
        )
    }

    pub fn to_int_rect(self) -> Option<tiny_skia::IntRect> {
        tiny_skia::IntRect::from_ltrb(self.x0, self.y0, self.x1, self.y1)
    }
}

/// Adds `r` to a damage list, merging it with every area it overlaps, so the list never
/// repaints a pixel twice. More than `cap` areas collapse into their bounding box (a redraw of
/// many small scattered pieces costs more than one larger one). Never allocates past the
/// list's capacity.
pub fn add_damage(list: &mut Vec<Px>, mut r: Px, cap: usize) {
    if r.is_empty() {
        return;
    }
    let mut i = 0;
    while i < list.len() {
        if list[i].overlaps(&r) {
            r = r.union(&list[i]);
            list.swap_remove(i);
            i = 0;
        } else {
            i += 1;
        }
    }
    if list.len() >= cap {
        for d in list.drain(..) {
            r = r.union(&d);
        }
    }
    list.push(r);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlapping_damage_merges_and_separate_stays_apart() {
        let mut d = Vec::new();
        add_damage(&mut d, Px::new(0, 0, 10, 10), 8);
        add_damage(&mut d, Px::new(50, 50, 60, 60), 8);
        assert_eq!(d.len(), 2);
        add_damage(&mut d, Px::new(5, 5, 20, 20), 8);
        assert_eq!(d.len(), 2);
        assert!(d.contains(&Px::new(0, 0, 20, 20)));
        // A bridge joins all three.
        add_damage(&mut d, Px::new(15, 15, 55, 55), 8);
        assert_eq!(d, vec![Px::new(0, 0, 60, 60)]);
    }

    #[test]
    fn too_many_areas_collapse() {
        let mut d = Vec::new();
        for i in 0..5 {
            add_damage(&mut d, Px::new(i * 10, 0, i * 10 + 5, 5), 4);
        }
        assert_eq!(d, vec![Px::new(0, 0, 45, 5)]);
    }
}
