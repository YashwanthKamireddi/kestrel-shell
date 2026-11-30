//! One animatable number: its value, its velocity, and what is driving it.
//!
//! Springs are `motion::Spring` itself (the same maths as the shell; it passes its tokens). A timed curve is a
//! cubic Hermite from the current value and velocity to the target, ending at rest: started from
//! rest it is exactly `motion::ease_out_cubic`; started while moving it carries the velocity on.
//! Either way a new target never makes the value or its speed jump (Core Animation's additive
//! animations and UIKit's spring retargeting give the same guarantee).

use std::time::Duration;

use crate::motion::{Spring, still};

/// How a property moves to a new value.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Motion {
    /// A damped spring: angular frequency (rad/s) and damping ratio, as `motion::Spring`.
    Spring { omega: f32, zeta: f32 },
    /// Ease-out over a fixed time (`motion::ease_out_cubic` from rest).
    EaseOut(Duration),
    /// Breathes for as long as nothing else is set: from the value down by `depth` of it and
    /// back, once every `period`, smoothly (a cosine), starting at the value (Core Animation's
    /// repeating, autoreversing animation). With no motion (`[motion]` off) it holds still.
    Pulse { period: Duration, depth: f32 },
    /// Holds where it is for `delay`, then plays `then` (Core Animation's `beginTime`): parts
    /// of one view arriving one after another (a stagger) on one commit.
    After { delay: Duration, then: Then },
}

/// What a delayed motion plays once its wait is over ([`Motion::After`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Then {
    Spring { omega: f32, zeta: f32 },
    EaseOut(Duration),
}

impl Motion {
    pub const fn spring((omega, zeta): (f32, f32)) -> Motion {
        Motion::Spring { omega, zeta }
    }

    /// This motion, started `delay` later. Delaying a pulse or a delay delays nothing new: it
    /// is returned as is.
    #[must_use]
    pub fn after(self, delay: Duration) -> Motion {
        let then = match self {
            Motion::Spring { omega, zeta } => Then::Spring { omega, zeta },
            Motion::EaseOut(d) => Then::EaseOut(d),
            other => return other,
        };
        if delay.is_zero() {
            return self;
        }
        Motion::After { delay, then }
    }
}

impl From<Then> for Motion {
    fn from(t: Then) -> Motion {
        match t {
            Then::Spring { omega, zeta } => Motion::Spring { omega, zeta },
            Then::EaseOut(d) => Motion::EaseOut(d),
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Drive {
    Rest,
    Spring(Spring),
    Curve(Curve),
    /// Waiting `left` seconds before moving to `to` with `then`.
    Wait {
        left: f32,
        to: f32,
        then: Then,
    },
    Pulse {
        period: f32,
        depth: f32,
        elapsed: f32,
    },
}

/// Hermite segment from `from` (slope `m0`, in value per unit of normalised time) to `to`
/// (slope 0).
#[derive(Clone, Copy, Debug)]
struct Curve {
    from: f32,
    to: f32,
    m0: f32,
    duration: f32,
    elapsed: f32,
}

impl Curve {
    fn at(&self, s: f32) -> (f32, f32) {
        let s2 = s * s;
        let s3 = s2 * s;
        let h00 = 2.0 * s3 - 3.0 * s2 + 1.0;
        let h10 = s3 - 2.0 * s2 + s;
        let h01 = -2.0 * s3 + 3.0 * s2;
        let value = h00 * self.from + h10 * self.m0 + h01 * self.to;
        let d00 = 6.0 * s2 - 6.0 * s;
        let d10 = 3.0 * s2 - 4.0 * s + 1.0;
        let d01 = -6.0 * s2 + 6.0 * s;
        let slope = d00 * self.from + d10 * self.m0 + d01 * self.to;
        (value, slope / self.duration)
    }
}

/// How close to its target a value in pixels comes to rest (`Channel::animate_px`).
const PX_REST: f32 = 0.25;

/// A property's presented value and how it is moving.
#[derive(Clone, Copy, Debug)]
pub struct Channel {
    value: f32,
    velocity: f32,
    target: f32,
    drive: Drive,
    /// For a value in pixels: a spring this close to its target (and nearly still) is at rest.
    /// 0: only the spring's own relative test (opacity, scale, colour).
    rest: f32,
}

impl Channel {
    pub const fn new(value: f32) -> Self {
        Self {
            value,
            velocity: 0.0,
            target: value,
            drive: Drive::Rest,
            rest: 0.0,
        }
    }

    /// Moves to `to` like `animate`, for a value in pixels: it comes to rest within a quarter
    /// of a pixel (and below a few pixels a second), as Framer Motion's springs do for physical
    /// units (restDelta 0.5). The relative test alone held a value near 0 (a card's top, its
    /// clip) to a thousandth of a pixel: a panel opening drew ~20 frames that changed nothing
    /// visible after it had arrived, the whole card and the blur behind it each time.
    pub fn animate_px(&mut self, to: f32, motion: Motion) {
        self.animate(to, motion);
        self.rest = PX_REST;
    }

    /// What is on screen now (Core Animation's presentation value).
    pub fn value(&self) -> f32 {
        self.value
    }

    /// Units per second.
    pub fn velocity(&self) -> f32 {
        self.velocity
    }

    /// Where it is going (the model value).
    pub fn target(&self) -> f32 {
        self.target
    }

    pub fn animating(&self) -> bool {
        !matches!(self.drive, Drive::Rest)
    }

    /// On its way somewhere (a spring or a curve), as opposed to resting or breathing in place.
    pub fn arriving(&self) -> bool {
        matches!(
            self.drive,
            Drive::Spring(_) | Drive::Curve(_) | Drive::Wait { .. }
        )
    }

    /// Jumps to `v` with no motion.
    pub fn set(&mut self, v: f32) {
        *self = Self::new(v);
    }

    fn at_rest(&self, s: &Spring) -> bool {
        s.settled()
            || (self.rest > 0.0
                && (s.value - s.target).abs() < self.rest
                && s.velocity.abs() < self.rest * 40.0)
    }

    /// Moves to `to`, continuing from the current value and velocity.
    pub fn animate(&mut self, to: f32, motion: Motion) {
        self.target = to;
        match motion {
            Motion::After { delay, then } => {
                let left = delay.as_secs_f32();
                if left <= 0.0 || still() {
                    self.animate(to, then.into());
                    return;
                }
                // Holds what is shown now, still: the wait is part of the motion.
                self.velocity = 0.0;
                self.drive = Drive::Wait { left, to, then };
            }
            Motion::Spring { omega, zeta } => {
                let mut s = Spring {
                    value: self.value,
                    velocity: self.velocity,
                    target: self.value,
                    omega,
                    zeta,
                };
                s.to(to, (omega, zeta));
                if s.settled() {
                    self.set(s.target);
                } else {
                    self.drive = Drive::Spring(s);
                }
            }
            Motion::Pulse { period, depth } => {
                let period = period.as_secs_f32();
                self.set(to);
                if period > 0.0 && depth > 0.0 && !still() {
                    self.drive = Drive::Pulse {
                        period,
                        depth,
                        elapsed: 0.0,
                    };
                }
            }
            Motion::EaseOut(d) => {
                let duration = d.as_secs_f32();
                if duration <= 0.0 || still() || (self.velocity == 0.0 && self.value == to) {
                    self.set(to);
                    return;
                }
                // From rest: ease_out_cubic's own start slope. Moving: the slope that keeps the
                // current speed.
                let m0 = if self.velocity == 0.0 {
                    3.0 * (to - self.value)
                } else {
                    self.velocity * duration
                };
                self.drive = Drive::Curve(Curve {
                    from: self.value,
                    to,
                    m0,
                    duration,
                    elapsed: 0.0,
                });
            }
        }
    }

    /// Advances by `dt` seconds. Returns whether it is still moving afterwards.
    pub fn step(&mut self, dt: f32) -> bool {
        match &mut self.drive {
            Drive::Rest => return false,
            Drive::Wait { left, to, then } => {
                *left -= dt;
                if *left <= 0.0 {
                    // The wait ends inside this step: the motion starts, and plays the rest of it.
                    let (over, to, then) = (-*left, *to, *then);
                    self.animate(to, then.into());
                    return self.step(over);
                }
            }
            Drive::Spring(s) => {
                s.step(dt);
                let s = *s;
                self.value = s.value;
                self.velocity = s.velocity;
                if self.at_rest(&s) {
                    self.set(s.target);
                }
            }
            Drive::Pulse {
                period,
                depth,
                elapsed,
            } => {
                // Wrapped to one period, so a long breath never loses precision.
                *elapsed = (*elapsed + dt) % *period;
                let w = std::f32::consts::TAU / *period;
                let k = (1.0 - (*elapsed * w).cos()) / 2.0;
                self.value = self.target * (1.0 - *depth * k);
                self.velocity = -self.target * *depth * (*elapsed * w).sin() * w / 2.0;
            }
            Drive::Curve(c) => {
                c.elapsed += dt;
                let s = (c.elapsed / c.duration).min(1.0);
                let (v, vel) = c.at(s);
                self.value = v;
                self.velocity = vel;
                if s >= 1.0 {
                    let t = c.to;
                    self.set(t);
                }
            }
        }
        self.animating()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::ease_out_cubic;

    /// A typical opening spring (the shell's `tok::SPRING_OPEN` at the time of writing).
    const OPEN: (f32, f32) = (19.5, 0.85);
    /// A typical closing spring (`tok::SPRING_CLOSE`).
    const CLOSE: (f32, f32) = (30.0, 0.95);

    const DT: f32 = 1.0 / 60.0;

    #[test]
    fn a_pulse_breathes_between_the_value_and_its_depth_and_keeps_going() {
        let mut c = Channel::new(0.0);
        c.animate(
            1.0,
            Motion::Pulse {
                period: Duration::from_millis(1600),
                depth: 0.45,
            },
        );
        assert_eq!(c.value(), 1.0, "starts at the value");
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for _ in 0..(60 * 4) {
            assert!(c.step(DT), "never settles");
            lo = lo.min(c.value());
            hi = hi.max(c.value());
        }
        assert!(
            (lo - 0.55).abs() < 0.01 && (hi - 1.0).abs() < 0.01,
            "{lo}..{hi}"
        );
        assert!(!c.arriving());
        // Anything set ends it.
        c.set(1.0);
        assert!(!c.animating());
    }

    #[test]
    fn a_delayed_motion_holds_then_plays() {
        let mut c = Channel::new(0.0);
        c.animate(
            1.0,
            Motion::EaseOut(Duration::from_millis(100)).after(Duration::from_millis(50)),
        );
        for _ in 0..2 {
            assert!(c.step(DT));
            assert_eq!(c.value(), 0.0, "still waiting");
        }
        assert!(c.arriving());
        let mut n = 0;
        while c.step(DT) {
            n += 1;
            assert!(n < 60);
        }
        assert_eq!(c.value(), 1.0);
        // Retargeted while waiting: the new motion replaces the wait.
        let mut c = Channel::new(0.0);
        c.animate(1.0, Motion::spring(OPEN).after(Duration::from_secs(1)));
        c.step(DT);
        c.set(0.5);
        assert!(!c.animating());
    }

    #[test]
    fn ease_out_from_rest_is_the_shells_curve() {
        let mut c = Channel::new(10.0);
        c.animate(110.0, Motion::EaseOut(Duration::from_millis(300)));
        let mut t = 0.0;
        for _ in 0..17 {
            c.step(DT);
            t += DT;
            let want = 10.0 + 100.0 * ease_out_cubic(t / 0.3);
            assert!((c.value() - want).abs() < 1e-3, "{} vs {want}", c.value());
        }
        c.step(DT);
        c.step(DT);
        assert!(!c.animating());
        assert_eq!(c.value(), 110.0);
    }

    #[test]
    fn spring_matches_motion_spring() {
        let mut c = Channel::new(0.0);
        c.animate(1.0, Motion::spring(OPEN));
        let mut s = Spring::new(0.0);
        s.to(1.0, OPEN);
        for _ in 0..10 {
            c.step(DT);
            s.step(DT);
            assert_eq!(c.value(), s.value);
        }
    }

    /// Retargets a moving channel and checks that neither its value nor its speed jumps.
    /// Stepped in 0.2 ms steps so the speed seen across one step is close to the true velocity:
    /// a restart from rest would show as the speed collapsing to near zero.
    fn retarget_profile(first: Motion, second: Motion, to: f32) {
        const FINE: f32 = 0.0002;
        let mut c = Channel::new(0.0);
        c.animate(100.0, first);
        let mut prev = c.value();
        let mut speed_before = 0.0;
        for _ in 0..600 {
            c.step(FINE);
            speed_before = (c.value() - prev) / FINE;
            prev = c.value();
        }
        let (before_v, before_vel) = (c.value(), c.velocity());
        assert!(before_vel > 50.0, "moving when retargeted ({before_vel})");
        c.animate(to, second);
        // Retargeting itself changes neither value nor velocity.
        assert_eq!(c.value(), before_v);
        assert_eq!(c.velocity(), before_vel);
        c.step(FINE);
        let speed_after = (c.value() - prev) / FINE;
        assert!(
            (speed_after - speed_before).abs() < 0.2 * speed_before.abs(),
            "speed jumped at the retarget: {speed_before} -> {speed_after}"
        );
        for _ in 0..10_000 {
            c.step(FINE);
        }
        assert!((c.value() - to).abs() < 0.5, "arrived: {}", c.value());
    }

    #[test]
    fn spring_retarget_is_continuous() {
        retarget_profile(Motion::spring(OPEN), Motion::spring(OPEN), 200.0);
        retarget_profile(Motion::spring(OPEN), Motion::spring(OPEN), -50.0);
    }

    #[test]
    fn curve_retarget_is_continuous() {
        let d = Motion::EaseOut(Duration::from_millis(400));
        retarget_profile(d, d, 200.0);
        retarget_profile(d, d, -50.0);
    }

    #[test]
    fn mixed_retarget_is_continuous() {
        let d = Motion::EaseOut(Duration::from_millis(400));
        retarget_profile(d, Motion::spring(CLOSE), 200.0);
        retarget_profile(Motion::spring(OPEN), d, -50.0);
    }
}
