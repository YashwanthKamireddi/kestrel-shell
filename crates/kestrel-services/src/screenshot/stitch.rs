//! Joining the pictures of a scrolling capture into one: each new view of the part of the
//! screen is placed where its rows overlap what was already captured, and only the rows that
//! reach past it are kept, with the thresholds of the two it comes from:
//! - a row is three numbers, the mean brightness of three bands across it (8-32 %, 34-66 %,
//!   68-92 % of its width: the outer 8 % is scroll bars and window edges);
//! - a view is placed first by its offset from the last one, searched outward from the last
//!   offset, then near where that predicts, then anywhere;
//! - rows the same as the one above (blank space) agree at every offset, so only rows that
//!   differ from their neighbour decide a match;
//! - a sticky header and footer (the top 10 %, the bottom 8 %) are left out of the comparison;
//! - a view that matches nothing changes nothing.
//!
//! Derived from DankMaterialShell's `core/internal/screenshot/stitch.go`, itself after
//! mark-shot's column-sampling stitcher. Their notices (in full: LICENSE-DankMaterialShell
//! and LICENSE-mark-shot beside this file, installed with kestrel's licences):
//!
//! > MIT License
//! >
//! > Copyright (c) 2025 Avenge Media LLC
//! >
//! > Permission is hereby granted, free of charge, to any person obtaining a copy of this
//! > software and associated documentation files (the "Software"), to deal in the Software
//! > without restriction, including without limitation the rights to use, copy, modify,
//! > merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit
//! > persons to whom the Software is furnished to do so, subject to the following conditions:
//! >
//! > The above copyright notice and this permission notice shall be included in all copies or
//! > substantial portions of the Software.
//! >
//! > THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED,
//! > INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR
//! > PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE
//! > FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR
//! > OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
//! > DEALINGS IN THE SOFTWARE.
//!
//! > mark-shot (https://github.com/jswysnemc/mark-shot), licensed MIT OR Apache-2.0, used
//! > here under the Apache License, Version 2.0 (the "License"); you may not use this file
//! > except in compliance with the License. You may obtain a copy of the License at
//! > http://www.apache.org/licenses/LICENSE-2.0. Unless required by applicable law or agreed
//! > to in writing, software distributed under the License is distributed on an "AS IS"
//! > BASIS, WITHOUT WARRANTIES OR CONDITIONS OF ANY KIND, either express or implied. See the
//! > License for the specific language governing permissions and limitations under the
//! > License.
//!
//! Changes made (2026-12-15, kestrel): ported from Go to Rust; pixels read as RGBA rather
//! than BGRA; the canvas capped at 128 MB rather than 256 MB (`MAX_CANVAS_BYTES`); rows added
//! above the picture grow it in place rather than in a second copy; nothing else.

/// The most a picture holds: 128 MB of pixels, and 30 000 rows. With its PNG encoded beside
/// it (up to as large again, for a page that does not compress) that is about the 200 MB the
/// shell's memory is guaranteed (kestrel.service `MemoryMin`), so a long capture does not push
/// the shell itself out to swap. The capture's card says when it is reached.
const MAX_CANVAS_BYTES: usize = 128 << 20;
const MAX_ROWS: usize = 30_000;

/// mark-shot's `StitchConfig{100, 9.0f, 15, 1.0f}`.
const ACCEPT_DIFF: f32 = 9.0;
const APPROX_DIFF: f32 = 1.0;
const MIN_COMPARE: i64 = 50;
const MIN_CANVAS: i64 = 100;
const MIN_APPEND: i64 = 15;
const COARSE_STEP: i64 = 8;
const PREDICT_WINDOW: i64 = 160;
const BAND_SAMPLES: usize = 17;

/// mark-shot's `kDuplicateAvgDiff`, `kDuplicateMaxDiff` and its 18 × 24 grid.
const DUP_AVG_DIFF: f32 = 1.1;
const DUP_MAX_DIFF: f32 = 4.0;
const SIG_COLS: usize = 18;
const SIG_ROWS: usize = 24;

/// Blank rows agree at every offset and must not decide a match.
const ACTIVITY_MIN: f32 = 2.0;
const ROW_MATCH_TOL: f32 = 4.0;
const MIN_ACTIVE: usize = 12;

/// A row's mean brightness in its three bands.
pub(super) type RowCols = [f32; 3];

/// The picture being joined: its rows (straight RGBA) and each row's bands.
pub(super) struct Stitcher {
    width: u32,
    stride: usize,
    /// Byte offsets of the samples in each band.
    offs: [Vec<usize>; 3],
    canvas: Vec<u8>,
    cols: Vec<RowCols>,
    /// Where the last view was placed (rows from the picture's top; negative: above it).
    anchor: i64,
    /// The last view's bands, and how far it moved from the one before.
    last: Vec<RowCols>,
    last_offset: i64,
    max_rows: usize,
    full: bool,
}

/// The brightness of an RGBA pixel at `px[0..3]`.
fn luma(px: &[u8]) -> f32 {
    0.299 * f32::from(px[0]) + 0.587 * f32::from(px[1]) + 0.114 * f32::from(px[2])
}

fn row_diff(a: RowCols, b: RowCols) -> f32 {
    ((a[0] - b[0]).abs() + (a[1] - b[1]).abs() + (a[2] - b[2]).abs()) / 3.0
}

/// The rows a view leaves out of comparisons: a sticky header and footer.
fn ignored(h: i64) -> (i64, i64) {
    if h < 80 {
        return (0, 0);
    }
    ((h / 10).clamp(16, h / 4), (h * 8 / 100).clamp(16, h / 4))
}

/// Which rows differ from the one above them.
fn activity(f: &[RowCols]) -> Vec<bool> {
    let mut active = vec![false; f.len()];
    for i in 1..f.len() {
        active[i] = row_diff(f[i], f[i - 1]) > ACTIVITY_MIN;
    }
    active
}

/// Whether two views' signatures (`Stitcher::signature`) are the same picture: nothing moved.
pub(super) fn duplicate(a: &[f32], b: &[f32]) -> bool {
    if a.len() != b.len() || a.is_empty() {
        return false;
    }
    let (mut sum, mut most) = (0.0f32, 0.0f32);
    for (x, y) in a.iter().zip(b) {
        let d = (x - y).abs();
        sum += d;
        most = most.max(d);
    }
    sum / a.len() as f32 <= DUP_AVG_DIFF && most <= DUP_MAX_DIFF
}

impl Stitcher {
    /// For views `width` pixels wide.
    pub(super) fn new(width: u32) -> Stitcher {
        let px = width as usize;
        let stride = px * 4;
        let bands = [(0.08, 0.32), (0.34, 0.66), (0.68, 0.92)];
        let mut offs: [Vec<usize>; 3] = Default::default();
        for (b, (from, to)) in bands.into_iter().enumerate() {
            let lo = (px as f64 * from) as usize;
            let hi = ((px as f64 * to) as usize).max(lo + 1);
            let n = BAND_SAMPLES.min(hi - lo);
            offs[b] = (0..n).map(|s| (lo + (hi - lo) * s / n) * 4).collect();
        }
        Stitcher {
            width,
            stride,
            offs,
            canvas: Vec::new(),
            cols: Vec::new(),
            anchor: 0,
            last: Vec::new(),
            last_offset: 0,
            max_rows: (MAX_CANVAS_BYTES / stride.max(1)).min(MAX_ROWS),
            full: false,
        }
    }

    pub(super) fn width(&self) -> u32 {
        self.width
    }

    /// Rows joined so far.
    pub(super) fn rows(&self) -> usize {
        self.cols.len()
    }

    /// As long as a picture is kept: nothing more is added.
    pub(super) fn full(&self) -> bool {
        self.full
    }

    /// Each row's bands in a view's pixels.
    pub(super) fn bands(&self, data: &[u8]) -> Vec<RowCols> {
        data.chunks_exact(self.stride)
            .map(|row| {
                let mut c = [0.0; 3];
                for (b, offs) in self.offs.iter().enumerate() {
                    let sum: f32 = offs.iter().map(|&o| luma(&row[o..])).sum();
                    c[b] = sum / offs.len().max(1) as f32;
                }
                c
            })
            .collect()
    }

    /// A view's brightness on an 18 × 24 grid, to tell a view that did not move.
    pub(super) fn signature(&self, data: &[u8]) -> Vec<f32> {
        let rows = data.len() / self.stride.max(1);
        let px = self.width as usize;
        let mut sig = Vec::with_capacity(SIG_COLS * SIG_ROWS);
        for gy in 0..SIG_ROWS {
            let y = (2 * gy + 1) * rows / (2 * SIG_ROWS);
            for gx in 0..SIG_COLS {
                let x = (2 * gx + 1) * px / (2 * SIG_COLS);
                let at = y * self.stride + x * 4;
                if let Some(p) = data.get(at..at + 3) {
                    sig.push(luma(p));
                }
            }
        }
        sig
    }

    /// The view `frame` (its bands `f`) placed and what it adds kept: the rows added, and
    /// whether it was placed (one that matches nothing changes nothing).
    pub(super) fn push(&mut self, frame: &[u8], f: &[RowCols]) -> (usize, bool) {
        if self.full || f.is_empty() {
            return (0, true);
        }
        let h = f.len() as i64;
        if self.cols.is_empty() {
            let n = self.append(frame, f, 0);
            self.anchor = 0;
            self.last = f.to_vec();
            self.last_offset = 0;
            return (n, true);
        }
        let active = activity(f);
        let Some(mut pos) = self.locate(f, &active) else {
            return (0, false);
        };
        let delta = pos - self.anchor;
        let mut added = 0;
        let over = pos + h - self.cols.len() as i64;
        if over >= MIN_APPEND {
            added += self.append(frame, f, (h - over) as usize);
        }
        if -pos >= MIN_APPEND {
            let n = self.prepend(frame, f, (-pos) as usize);
            added += n;
            pos += n as i64;
        }
        self.anchor = pos;
        self.last = f.to_vec();
        self.last_offset = delta;
        (added, true)
    }

    /// The view `frame` added under the picture as a new part: the capture could not follow a
    /// jump, and the view rested where it is.
    pub(super) fn seam(&mut self, frame: &[u8], f: &[RowCols]) -> usize {
        if self.full || f.is_empty() {
            return 0;
        }
        let pos = self.cols.len() as i64;
        let n = self.append(frame, f, 0);
        self.anchor = pos;
        self.last = f.to_vec();
        self.last_offset = 0;
        n
    }

    /// The picture: its rows, `width` wide.
    pub(super) fn into_parts(self) -> (u32, u32, Vec<u8>) {
        (self.width, self.cols.len() as u32, self.canvas)
    }

    fn locate(&self, f: &[RowCols], active: &[bool]) -> Option<i64> {
        let (d, diff) = self.adjacent_offset(f, active);
        let pred = self.anchor + d;
        if diff <= ACCEPT_DIFF && self.verify_at(f, active, pred).1 {
            return Some(pred);
        }
        self.scan(f, active, pred, true)
            .or_else(|| self.scan(f, active, pred, false))
    }

    fn verify_at(&self, f: &[RowCols], active: &[bool], pos: i64) -> (f32, bool) {
        let (diff, count, matches) = self.canvas_diff(f, active, pos);
        let ok = count >= MIN_CANVAS && diff <= ACCEPT_DIFF && matches >= MIN_ACTIVE;
        (diff, ok)
    }

    /// How far the view moved from the last one: offsets searched outward from the last
    /// offset (mark-shot's `predictOffsetIter`), stopping soon after one is close enough.
    fn adjacent_offset(&self, f: &[RowCols], active: &[bool]) -> (i64, f32) {
        let h = f.len() as i64;
        if self.last.len() as i64 != h {
            return (0, 1e9);
        }
        let limit = (h - MIN_COMPARE - 1).max(0);
        let (mut best_d, mut best) = (0i64, 1e9f32);
        let mut countdown = -1i32;
        let mut try_at = |d: i64| -> bool {
            if d < -limit || d > limit {
                return false;
            }
            let (diff, matches) = self.pair_diff(f, active, d);
            if matches >= MIN_ACTIVE && diff < best {
                best = diff;
                best_d = d;
            }
            if best < APPROX_DIFF / 4.0 {
                return true;
            }
            if best < APPROX_DIFF && countdown < 0 {
                countdown = 10;
            }
            if countdown > 0 {
                countdown -= 1;
            }
            countdown == 0
        };
        if !try_at(self.last_offset) {
            let mut k = 1;
            loop {
                let (lo, hi) = (self.last_offset - k, self.last_offset + k);
                if lo < -limit && hi > limit {
                    break;
                }
                if try_at(hi) || try_at(lo) {
                    break;
                }
                k += 1;
            }
        }
        (best_d, best)
    }

    /// The view against the last one moved by `d`: the mean row difference, and how many rows
    /// that differ from their neighbour matched.
    fn pair_diff(&self, f: &[RowCols], active: &[bool], d: i64) -> (f32, usize) {
        let h = f.len() as i64;
        let (top, bottom) = ignored(h);
        let lo = top.max(-d);
        let hi = (h - bottom).min(h - d);
        let count = hi - lo;
        if count < MIN_COMPARE {
            return (1e9, 0);
        }
        let mut sum = 0.0;
        let mut matches = 0;
        for i in lo..hi {
            let rd = row_diff(f[i as usize], self.last[(i + d) as usize]);
            sum += rd;
            if active[i as usize] && rd <= ROW_MATCH_TOL {
                matches += 1;
            }
        }
        (sum / count as f32, matches)
    }

    /// The view against the picture with its top at row `pos`: the mean row difference, the
    /// rows compared, and how many rows that differ from their neighbour matched.
    fn canvas_diff(&self, f: &[RowCols], active: &[bool], pos: i64) -> (f32, i64, usize) {
        let h = f.len() as i64;
        let (top, bottom) = ignored(h);
        let lo = top.max(-pos);
        let hi = (h - bottom).min(self.cols.len() as i64 - pos);
        let count = hi - lo;
        if count < 1 {
            return (1e9, 0, 0);
        }
        let mut sum = 0.0;
        let mut matches = 0;
        for i in lo..hi {
            let rd = row_diff(f[i as usize], self.cols[(pos + i) as usize]);
            sum += rd;
            if active[i as usize] && rd <= ROW_MATCH_TOL {
                matches += 1;
            }
        }
        (sum / count as f32, count, matches)
    }

    /// Where the view lies in the picture, searched: near the prediction and at both ends
    /// (`near`: the best match there, by every row), else the whole picture in steps of 8
    /// rows, the nearest match to the prediction refined row by row (mark-shot's
    /// `findEdgePosition` and `findKnownPosition`).
    fn scan(&self, f: &[RowCols], active: &[bool], pred: i64, near: bool) -> Option<i64> {
        let h = f.len() as i64;
        let c = self.cols.len() as i64;
        let (min_pos, max_pos) = (MIN_CANVAS - h, c - MIN_CANVAS);
        let (mut best_pos, mut best, mut best_dist) = (0i64, 1e9f32, i64::MAX);
        let mut consider = |pos: i64| {
            if pos < min_pos || pos > max_pos {
                return;
            }
            let (diff, ok) = self.verify_at(f, active, pos);
            if !ok {
                return;
            }
            let dist = (pos - pred).abs();
            let better = if near {
                diff < best
            } else {
                dist < best_dist || (dist == best_dist && diff < best)
            };
            if better {
                (best_pos, best, best_dist) = (pos, diff, dist);
            }
        };
        if near {
            for pos in pred - PREDICT_WINDOW..=pred + PREDICT_WINDOW {
                consider(pos);
            }
            for pos in c - h..=max_pos {
                consider(pos);
            }
            for pos in min_pos..=0 {
                consider(pos);
            }
            return (best <= ACCEPT_DIFF).then_some(best_pos);
        }
        let mut pos = min_pos;
        while pos <= max_pos {
            consider(pos);
            pos += COARSE_STEP;
        }
        if best > ACCEPT_DIFF {
            return None;
        }
        let (mut refined, mut refined_diff) = (best_pos, best);
        for pos in best_pos - COARSE_STEP + 1..best_pos + COARSE_STEP {
            if pos == best_pos {
                continue;
            }
            let (diff, ok) = self.verify_at(f, active, pos);
            if ok && diff < refined_diff {
                (refined, refined_diff) = (pos, diff);
            }
        }
        Some(refined)
    }

    /// The view's rows from `from` added under the picture (as many as there is room for).
    fn append(&mut self, frame: &[u8], f: &[RowCols], from: usize) -> usize {
        let mut n = f.len().saturating_sub(from);
        let room = self.max_rows.saturating_sub(self.cols.len());
        if n > room {
            n = room;
            self.full = true;
        }
        if n == 0 {
            self.full = true;
            return 0;
        }
        // Exactly what is added: a growing Vec doubles, and at the cap that was 128 MB more.
        self.canvas.reserve_exact(n * self.stride);
        self.canvas
            .extend_from_slice(&frame[from * self.stride..(from + n) * self.stride]);
        self.cols.reserve_exact(n);
        self.cols.extend_from_slice(&f[from..from + n]);
        n
    }

    /// The view's first `n` rows added above the picture (as many as there is room for).
    fn prepend(&mut self, frame: &[u8], f: &[RowCols], n: usize) -> usize {
        let room = self.max_rows.saturating_sub(self.cols.len());
        let n = if n > room {
            self.full = true;
            room
        } else {
            n
        };
        if n == 0 {
            self.full = true;
            return 0;
        }
        // Grown in place, the old rows moved down within it: a second canvas beside the first
        // doubled the peak (256 MB at the cap).
        let add = n * self.stride;
        let had = self.canvas.len();
        self.canvas.reserve_exact(add);
        self.canvas.resize(had + add, 0);
        self.canvas.copy_within(0..had, add);
        self.canvas[..add].copy_from_slice(&frame[..add]);
        let had = self.cols.len();
        self.cols.reserve_exact(n);
        self.cols.resize(had + n, [0.0; 3]);
        self.cols.copy_within(0..had, n);
        self.cols[..n].copy_from_slice(&f[..n]);
        n
    }
}
