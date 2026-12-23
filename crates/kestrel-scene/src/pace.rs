//! When a frame drawn now will be on screen, from the compositor's frame callbacks alone.
//!
//! Drivers (values following a live source, the visualiser's bars) are stepped to the time their
//! frame is shown, not to the moment the render thread woke: Android's Choreographer hands every frame its vsync time
//! (`FrameCallback.doFrame(frameTimeNanos)`), Mutter's frame clock updates for
//! `next_presentation_time_us` (`clutter-frame-clock.c`), KWin predicts
//! `nextPresentationTimestamp` (`renderloop.cpp`). Those read the real presentation times
//! (`wp_presentation` feedback, DRM page flips). The render threads' surfaces predict from
//! their frame callbacks alone (the live wallpaper paces by `wp_presentation` feedback,
//! `scene::wayland` binds it): a frame callback says the compositor is starting a frame, and
//! what is committed in answer to it is shown one refresh later. The refresh is learned from the
//! callbacks' own spacing while frames run back to back. Predicted times are kept on that
//! refresh's grid, so the steps the drivers take are whole refreshes (1, or 2 after a missed
//! frame), not the wake-up's jitter.

use std::time::{Duration, Instant};

/// A refresh assumed until the callbacks have shown the real one (60 Hz).
const DEFAULT_REFRESH: Duration = Duration::from_nanos(16_666_667);
/// Spacings outside this are not a refresh (a rest, a stall, a 500 Hz burst).
const MIN_REFRESH: Duration = Duration::from_millis(4);
const MAX_REFRESH: Duration = Duration::from_millis(50);
/// How many recent spacings the refresh is read from.
const SPACINGS: usize = 8;

/// Predicts each frame's presentation time (see the module docs).
#[derive(Clone, Debug)]
pub struct Pacer {
    spacings: [Option<Duration>; SPACINGS],
    next: usize,
    /// When the last frame callback arrived (none after a frame that had none: a rest).
    last_callback: Option<Instant>,
    /// The last time handed out.
    last: Option<Instant>,
}

impl Default for Pacer {
    fn default() -> Self {
        Self::new()
    }
}

impl Pacer {
    pub const fn new() -> Self {
        Pacer {
            spacings: [None; SPACINGS],
            next: 0,
            last_callback: None,
            last: None,
        }
    }

    /// The display's refresh as learned so far: the mean of the recent spacings that are about
    /// the median (a missed frame's double spacing left out; the mean, not the shortest, as a
    /// late callback shortens the spacing after it as much as it lengthens its own).
    pub fn refresh(&self) -> Duration {
        // On the stack: asked once a frame on the render thread.
        let mut s = [Duration::ZERO; SPACINGS];
        let mut n = 0;
        for d in self.spacings.iter().flatten() {
            s[n] = *d;
            n += 1;
        }
        if n == 0 {
            return DEFAULT_REFRESH;
        }
        let s = &mut s[..n];
        s.sort_unstable();
        let median = s[n / 2];
        let (sum, count) = s
            .iter()
            .filter(|d| **d >= median / 2 && **d <= median + median / 2)
            .fold((Duration::ZERO, 0u32), |(t, c), d| (t + *d, c + 1));
        sum / count.max(1)
    }

    /// The time handed out for the last frame.
    pub fn last(&self) -> Option<Instant> {
        self.last
    }

    /// A frame is drawn `now`: `callback` says whether the compositor's frame callback for the
    /// last one came (the thread was running frames back to back) rather than the thread
    /// starting from rest. Returns the time the frame will be shown.
    pub fn frame(&mut self, now: Instant, callback: bool) -> Instant {
        if callback {
            if let Some(prev) = self.last_callback {
                let gap = now.saturating_duration_since(prev);
                if (MIN_REFRESH..=MAX_REFRESH).contains(&gap) {
                    self.spacings[self.next] = Some(gap);
                    self.next = (self.next + 1) % SPACINGS;
                }
            }
            self.last_callback = Some(now);
        } else {
            self.last_callback = None;
        }
        let refresh = self.refresh();
        let ahead = now + refresh;
        // On the grid of the last frame's time, whole refreshes on, while the prediction from
        // now agrees with it to within a quarter refresh; otherwise (a rest, a learned refresh
        // that drifted) from now.
        let at = match self.last.filter(|_| callback) {
            Some(last) if ahead > last => {
                let steps = ((ahead - last).as_secs_f64() / refresh.as_secs_f64())
                    .round()
                    .max(1.0);
                let grid = last + refresh.mul_f64(steps);
                let off = if grid > ahead {
                    grid - ahead
                } else {
                    ahead - grid
                };
                if off <= refresh / 4 { grid } else { ahead }
            }
            _ => ahead,
        };
        // Never back in time (a driver stepped backwards would jump).
        let at = self.last.map_or(at, |l| at.max(l));
        self.last = Some(at);
        at
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HZ60: Duration = Duration::from_nanos(16_666_667);

    #[test]
    fn a_frame_is_shown_a_refresh_after_it_is_drawn() {
        let mut p = Pacer::new();
        let t0 = Instant::now();
        // From rest: the default refresh ahead.
        assert_eq!(p.frame(t0, false), t0 + DEFAULT_REFRESH);
    }

    #[test]
    fn the_refresh_is_learned_from_the_callbacks() {
        let mut p = Pacer::new();
        let t0 = Instant::now();
        let hz144 = Duration::from_nanos(6_944_444);
        p.frame(t0, false);
        for i in 1..=4 {
            p.frame(t0 + hz144 * i, true);
        }
        assert_eq!(p.refresh(), hz144);
        // A missed frame (twice the spacing) and a long rest teach nothing.
        p.frame(t0 + hz144 * 6, true);
        p.frame(t0 + hz144 * 6 + Duration::from_secs(2), true);
        assert_eq!(p.refresh(), hz144);
    }

    #[test]
    fn steps_are_whole_refreshes_whatever_the_wakeup_jitter() {
        let mut p = Pacer::new();
        let t0 = Instant::now();
        let mut shown = vec![p.frame(t0, false)];
        // Callbacks a refresh apart, each received up to 2 ms late (a loaded machine).
        let jitter = [0, 2_000, 300, 1_500, 0, 1_900, 700, 100, 1_200, 0];
        for i in 0..40u32 {
            let j = jitter[i as usize % jitter.len()];
            let at = t0 + HZ60 * (i + 1) + Duration::from_micros(j);
            shown.push(p.frame(at, true));
        }
        let steps: Vec<Duration> = shown.windows(2).map(|w| w[1] - w[0]).collect();
        // Once the refresh is learned, every step is one refresh to well within the jitter
        // (stepped to the wake-ups, they would differ by up to 2 ms).
        for s in &steps[SPACINGS + 2..] {
            let off = s.abs_diff(HZ60);
            assert!(off < Duration::from_micros(300), "step {s:?} in {steps:?}");
        }
    }

    #[test]
    fn a_missed_frame_is_a_step_of_two_refreshes() {
        let mut p = Pacer::new();
        let t0 = Instant::now();
        p.frame(t0, false);
        for i in 1..=4 {
            p.frame(t0 + HZ60 * i, true);
        }
        let before = p.frame(t0 + HZ60 * 5, true);
        let after = p.frame(t0 + HZ60 * 7, true);
        assert!((after - before).abs_diff(HZ60 * 2) < Duration::from_micros(10));
    }

    #[test]
    fn time_never_runs_backwards() {
        let mut p = Pacer::new();
        let t0 = Instant::now();
        let a = p.frame(t0 + Duration::from_millis(30), false);
        // A callback stamped earlier than the last prediction (clock oddities): not before it.
        let b = p.frame(t0, true);
        assert!(b >= a);
    }
}
