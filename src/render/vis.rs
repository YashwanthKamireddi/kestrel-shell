//! The music visualiser's bars, moved by their bar's render thread.
//!
//! Each of the four bars is a `kestrel_scene::Driver`: every frame it reads the newest sound
//! reading (`services::level::latest`), smooths it (rises fast, falls slower, like cava) and
//! sets its bar's height and place, growing about its middle. Nothing on the UI thread ticks
//! for it: the bar's view lays the bars out at rest once, and the readings wake the render
//! threads (`services::level::on_reading`). Before, a 33 ms timer on the UI thread stepped the
//! smoothing and sent new boxes 30 times a second (120 ms while silent), against
//! docs/ARCHITECTURE.md's rule that motion runs on the render thread (Core Animation's render
//! server, Qt Quick's `Animator` types, Chromium's compositor thread).

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::time::Instant;

use kestrel_scene::{Client, Driver, LayerId, Prop, Transaction};

use crate::theme::tok;

/// The visualisers alive (one per bar surface), woken by each sound reading.
static LIVE: Mutex<Vec<Weak<Shared>>> = Mutex::new(Vec::new());

/// Wakes every visualiser's render thread: a new reading is in (`services::level::on_reading`).
fn wake_all() {
    if let Ok(mut live) = LIVE.lock() {
        live.retain(|w| match w.upgrade() {
            Some(s) => {
                if s.shown.load(Ordering::Relaxed) {
                    (s.wake)();
                }
                true
            }
            None => false,
        });
    }
}

/// What a bar surface's four drivers share: whether the music plays, whether the bars are on
/// the surface, and how to wake its render thread.
struct Shared {
    playing: AtomicBool,
    shown: AtomicBool,
    wake: Box<dyn Fn() + Send + Sync>,
}

/// One bar surface's visualiser: its drivers and the layers they drive.
pub(super) struct Visualiser {
    shared: Arc<Shared>,
    bars: [Arc<Bar>; 4],
    /// The layer each driver is on (the view's `vis/#0`… elements, as last committed).
    on: [Option<LayerId>; 4],
}

impl Visualiser {
    /// A visualiser for the bar drawn by `client`'s render thread.
    pub(super) fn new(client: &Client) -> Visualiser {
        static HOOKED: std::sync::Once = std::sync::Once::new();
        HOOKED.call_once(|| crate::services::level::on_reading(wake_all));
        let shared = Arc::new(Shared {
            playing: AtomicBool::new(false),
            shown: AtomicBool::new(false),
            wake: Box::new(client.waker()),
        });
        if let Ok(mut live) = LIVE.lock() {
            live.push(Arc::downgrade(&shared));
        }
        let bar = |band| {
            Arc::new(Bar {
                band,
                shared: shared.clone(),
                state: Mutex::new(Smooth::default()),
            })
        };
        Visualiser {
            bars: [bar(0), bar(1), bar(2), bar(3)],
            shared,
            on: [None; 4],
        }
    }

    /// The music plays (the bars dance) or not (they settle flat): a change wakes the thread,
    /// so bars between two steps when it came still settle.
    pub(super) fn set_playing(&self, playing: bool) {
        if self.shared.playing.swap(playing, Ordering::Relaxed) != playing {
            (self.shared.wake)();
        }
    }

    /// After a commit of the bar's view: each of its visualiser bars (`layer_of(i)`, none while
    /// the view has none) gets its driver, once per layer.
    pub(super) fn attach(
        &mut self,
        layer_of: impl Fn(usize) -> Option<LayerId>,
        tx: &mut Transaction,
    ) {
        let mut shown = false;
        for (i, bar) in self.bars.iter().enumerate() {
            let layer = layer_of(i);
            shown |= layer.is_some();
            if layer != self.on[i] {
                if let Some(l) = layer {
                    tx.drive(l, bar.clone());
                }
                self.on[i] = layer;
            }
        }
        self.shared.shown.store(shown, Ordering::Relaxed);
    }
}

/// One bar's smoothing, on its render thread.
#[derive(Default)]
struct Smooth {
    /// The band's level as read, smoothed: where the bar is heading.
    target: f32,
    /// The bar as drawn, 0 to 1.
    level: f32,
    /// The frame time of its last step.
    last: Option<Instant>,
}

/// One visualiser bar (its band of the sound), a driver of its layer's height and place.
struct Bar {
    band: usize,
    shared: Arc<Shared>,
    state: Mutex<Smooth>,
}

/// How close to where it heads a bar counts as there.
const SETTLED: f32 = 0.002;

impl Driver for Bar {
    fn step(&self, now: Instant, set: &mut dyn FnMut(Prop, f32)) -> bool {
        let Ok(mut s) = self.state.lock() else {
            return false;
        };
        let dt = s
            .last
            .map_or(1.0 / 60.0, |t| {
                now.saturating_duration_since(t).as_secs_f32()
            })
            .min(0.1);
        s.last = Some(now);
        let playing = self.shared.playing.load(Ordering::Relaxed);
        let b = crate::services::level::latest()[self.band];
        let (target, level) = smooth(s.target, s.level, b, playing, dt);
        s.target = target;
        s.level = level;
        let h = crate::modules::island::vis_height(level);
        set(Prop::Height, h);
        set(Prop::Y, (crate::modules::island::VIS_ROW - h) / 2.0);
        let to = rest(target, playing);
        (to - level).abs() > SETTLED || (b - target).abs() > SETTLED
    }
}

/// Where a bar heads for a smoothed band level `target`: 8 % up while playing (a flat line
/// still reads as music), flat while not.
fn rest(target: f32, playing: bool) -> f32 {
    if playing { 0.08 + target * 0.92 } else { 0.0 }
}

/// One step of `dt` seconds toward the reading `b`: the band's target rises fast and falls
/// slower (the old per-reading 0.6 / 0.25 at 30 a second, as rates over the frame's time), and
/// the bar glides to it. Returns the new target and bar level.
fn smooth(target: f32, level: f32, b: f32, playing: bool, dt: f32) -> (f32, f32) {
    let rate = if b > target {
        tok::METER_RISE
    } else {
        tok::METER_FALL
    };
    let target = target + (b - target) * (1.0 - (-dt * rate).exp());
    let to = rest(target, playing);
    let mut level = level + (to - level) * (1.0 - (-dt * tok::METER_GLIDE).exp());
    if !playing && level < 0.005 {
        level = 0.0;
    }
    (target, level)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bars_rise_with_the_sound_and_settle_flat_when_it_stops() {
        let (mut t, mut l) = (0.0, 0.0);
        // Loud music for half a second, at 60 frames a second.
        for _ in 0..30 {
            (t, l) = smooth(t, l, 0.9, true, 1.0 / 60.0);
        }
        assert!(l > 0.6, "risen: {l}");
        // Paused: down to nothing, and then exactly nothing (the bar at rest).
        for _ in 0..120 {
            (t, l) = smooth(t, l, 0.9, false, 1.0 / 60.0);
        }
        assert_eq!(l, 0.0);
        // Playing but silent: a low line, not nothing.
        for _ in 0..240 {
            (t, l) = smooth(t, l, 0.0, true, 1.0 / 60.0);
        }
        assert!((l - 0.08).abs() < SETTLED, "a low line: {l}");
    }

    #[test]
    fn the_step_follows_the_time_not_the_frame_count() {
        // Ten frames of 1/120 s and five of 1/60 s end in about the same place.
        let (mut a, mut b) = ((0.0, 0.0), (0.0, 0.0));
        for _ in 0..10 {
            a = smooth(a.0, a.1, 0.7, true, 1.0 / 120.0);
        }
        for _ in 0..5 {
            b = smooth(b.0, b.1, 0.7, true, 1.0 / 60.0);
        }
        assert!((a.1 - b.1).abs() < 0.02, "{a:?} vs {b:?}");
    }
}
