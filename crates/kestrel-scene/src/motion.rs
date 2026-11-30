//! Motion maths shared by the shell and the render thread: springs, timed curves, the frame
//! clock, and the one switch for how motion plays (`[motion] speed` / `reduce`, game mode).
//! Stepped with real elapsed time, so a slow frame never makes motion slower. The values to
//! play (the motion tokens) are the shell's design tokens, `theme::tok`; nothing here picks one.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::time::Instant;

/// Game mode: no motion anywhere in the shell. Every spring arrives at once, so nothing asks
/// for animation frames and no CPU goes to movement while a game runs.
static STILL: AtomicBool = AtomicBool::new(false);
/// `[motion] reduce`: every transition arrives at once (the visualiser, a level meter rather
/// than a transition, keeps moving; game mode stops that too).
static REDUCE: AtomicBool = AtomicBool::new(false);
/// `[motion] speed`: 2 plays every animation twice as fast, 0.5 half as fast.
static SPEED: AtomicU32 = AtomicU32::new(1.0f32.to_bits());

pub fn set_still(on: bool) {
    STILL.store(on, Ordering::Relaxed);
}

pub fn still() -> bool {
    STILL.load(Ordering::Relaxed)
}

/// The config's `[motion]`. A speed of 0 or less (or not a number) is read as no motion.
pub fn set_tuning(speed: f32, reduce: bool) {
    let t = Tuning::new(speed, reduce);
    SPEED.store(t.speed.to_bits(), Ordering::Relaxed);
    REDUCE.store(t.off, Ordering::Relaxed);
}

/// No transitions now: game mode or `[motion] reduce`.
pub fn instant() -> bool {
    still() || REDUCE.load(Ordering::Relaxed)
}

/// How motion plays now.
pub fn tuning() -> Tuning {
    Tuning {
        speed: f32::from_bits(SPEED.load(Ordering::Relaxed)),
        off: instant(),
    }
}

/// A duration token as it plays now, in seconds (0: arrive at once).
pub fn secs(token: f32) -> f32 {
    tuning().secs(token)
}

/// `[motion]` as the tokens are read: the one place speed and reduce change them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tuning {
    /// 2 plays every animation twice as fast, 0.5 half as fast.
    pub speed: f32,
    /// Every transition arrives at once.
    pub off: bool,
}

impl Default for Tuning {
    fn default() -> Self {
        Self::new(1.0, false)
    }
}

impl Tuning {
    pub fn new(speed: f32, reduce: bool) -> Self {
        let usable = speed.is_finite() && speed > 0.0;
        Self {
            speed: if usable { speed } else { 1.0 },
            off: reduce || !usable,
        }
    }

    /// A duration: shorter at a higher speed, 0 when motion is off.
    pub fn secs(self, token: f32) -> f32 {
        if self.off { 0.0 } else { token / self.speed }
    }

    /// A spring: stiffer at a higher speed with the same damping, so the same shape in less
    /// time. None when motion is off (it arrives at once).
    pub fn spring(self, (omega, zeta): (f32, f32)) -> Option<(f32, f32)> {
        (!self.off).then_some((omega * self.speed, zeta))
    }
}

/// A damped spring that chases `target`.
#[derive(Clone, Copy, Debug)]
pub struct Spring {
    pub value: f32,
    pub velocity: f32,
    pub target: f32,
    /// Angular frequency (rad/s): higher is faster.
    pub omega: f32,
    /// Damping ratio: 1 is critical (no overshoot), below 1 settles with a slight overshoot.
    pub zeta: f32,
}

impl Default for Spring {
    fn default() -> Self {
        Self::new(0.0)
    }
}

impl Spring {
    pub fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            // Set by `to`, which every change of target goes through.
            omega: 0.0,
            zeta: 1.0,
        }
    }

    /// Chase `target` with a spring (the shell passes its tokens, `tok::SPRING_*`) as `[motion]`
    /// plays it.
    pub fn to(&mut self, target: f32, spring: (f32, f32)) {
        self.target = target;
        match tuning().spring(spring) {
            Some((omega, zeta)) => {
                self.omega = omega;
                self.zeta = zeta;
            }
            None => self.snap(target),
        }
    }

    pub fn snap(&mut self, value: f32) {
        self.value = value;
        self.target = value;
        self.velocity = 0.0;
    }

    pub fn settled(&self) -> bool {
        (self.value - self.target).abs() < 0.001 * self.scale()
            && self.velocity.abs() < 0.01 * self.scale()
    }

    fn scale(&self) -> f32 {
        self.target.abs().max(1.0)
    }

    /// Advance by `dt` seconds (semi-implicit Euler in small sub-steps; stable at any frame rate).
    pub fn step(&mut self, dt: f32) {
        if self.settled() {
            self.snap(self.target);
            return;
        }
        let mut left = dt.min(0.1);
        // Sub-steps of 1/240 s, shorter for a spring stiffer than the tokens' (a high
        // `[motion] speed`) so it stays stable.
        let most = (1.0 / 240.0_f32).min(0.5 / self.omega.max(1.0));
        while left > 0.0 {
            let h = left.min(most);
            let accel = -2.0 * self.zeta * self.omega * self.velocity
                - self.omega * self.omega * (self.value - self.target);
            self.velocity += accel * h;
            self.value += self.velocity * h;
            left -= h;
        }
    }
}

/// Wall-clock driver: returns the seconds since the last call.
#[derive(Clone, Copy, Debug, Default)]
pub struct Clock(Option<Instant>);

impl Clock {
    pub const fn new() -> Self {
        Self(None)
    }

    pub fn tick(&mut self, now: Instant) -> f32 {
        let dt = self.0.map_or(1.0 / 60.0, |t| (now - t).as_secs_f32());
        self.0 = Some(now);
        dt
    }

    pub fn reset(&mut self) {
        self.0 = None;
    }
}

pub fn ease_out_cubic(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(3)
}

/// Maps `t` from `[a, b]` to `[0, 1]`, clamped.
pub fn range(t: f32, a: f32, b: f32) -> f32 {
    ((t - a) / (b - a)).clamp(0.0, 1.0)
}
