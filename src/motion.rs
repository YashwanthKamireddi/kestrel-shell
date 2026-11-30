//! Motion primitives (the maths lives in kestrel-scene, shared with the render thread).
//! Springs give panels their weight; tweens handle simple fades.
//!
//! The motion tokens (`theme::tok`, SPRING_*, HOVER_*, CARD_*) are read only through here:
//! `Spring::to`, `secs` and `tuning().spring` apply `[motion] speed` and `reduce` in one place.

pub use kestrel_scene::motion::*;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::theme::tok;

    #[test]
    fn open_spring_settles_without_overshoot() {
        let mut s = Spring::new(0.0);
        s.to(1.0, tok::SPRING_OPEN);
        let mut peak: f32 = 0.0;
        let mut t = 0.0;
        // When it last was more than 1 % away: what the eye reads as "arrived".
        let mut arrived = 0.0;
        while !s.settled() && t < 2.0 {
            s.step(1.0 / 60.0);
            peak = peak.max(s.value);
            t += 1.0 / 60.0;
            if (s.value - 1.0).abs() > 0.01 {
                arrived = t;
            }
        }
        assert!(arrived < 0.34, "arrived after {arrived}s");
        // Opened by a click: nothing past its edge and back (under a tenth of a pixel on a
        // 400 px card).
        assert!(peak < 1.0002, "peak {peak}");
    }

    #[test]
    fn close_spring_never_overshoots() {
        let mut s = Spring::new(1.0);
        s.to(0.0, tok::SPRING_CLOSE);
        for _ in 0..60 {
            s.step(1.0 / 60.0);
            assert!(s.value >= -2e-3, "overshoot {}", s.value);
        }
        assert!(s.settled());
    }

    /// When a spring stepped at 240 Hz was last more than 1 % away: what the eye reads as
    /// "arrived".
    fn settle_time(spring: (f32, f32)) -> f32 {
        let mut s = Spring::new(0.0);
        s.target = 1.0;
        s.omega = spring.0;
        s.zeta = spring.1;
        let (mut t, mut arrived) = (0.0, 0.0);
        while t < 2.0 {
            s.step(1.0 / 240.0);
            t += 1.0 / 240.0;
            if (s.value - 1.0).abs() > 0.01 {
                arrived = t;
            }
        }
        arrived
    }

    #[test]
    fn default_tuning_leaves_every_token_as_it_is() {
        let t = Tuning::default();
        let c = crate::config::MotionConfig::default();
        assert_eq!(Tuning::new(c.speed, c.reduce), t);
        // No test changes the globals: unset, they are the defaults too.
        assert_eq!(tuning(), t);
        for spring in [
            tok::SPRING_OPEN,
            tok::SPRING_CLOSE,
            tok::SPRING_SHOW,
            tok::SPRING_SNAP,
            tok::SPRING_SCROLL,
            tok::SPRING_LEAD,
            tok::SPRING_TRAIL,
            tok::SPRING_MORPH,
        ] {
            assert_eq!(t.spring(spring), Some(spring));
        }
        for d in [tok::HOVER_IN, tok::HOVER_OUT] {
            assert_eq!(t.secs(d), d);
        }
    }

    #[test]
    fn speed_scales_every_kind_of_token() {
        let fast = Tuning::new(2.0, false);
        assert_eq!(fast.secs(tok::HOVER_OUT), tok::HOVER_OUT / 2.0);
        assert_eq!(
            Tuning::new(0.5, false).secs(tok::HOVER_IN),
            tok::HOVER_IN * 2.0
        );
        // A spring at twice the speed settles in about half the time, with the same damping.
        let (omega, zeta) = fast.spring(tok::SPRING_OPEN).unwrap();
        assert_eq!(
            (omega, zeta),
            (tok::SPRING_OPEN.0 * 2.0, tok::SPRING_OPEN.1)
        );
        let (slow, quick) = (settle_time(tok::SPRING_OPEN), settle_time((omega, zeta)));
        assert!((quick / slow - 0.5).abs() < 0.1, "{slow}s vs {quick}s");
    }

    #[test]
    fn reduce_makes_everything_arrive_at_once() {
        for t in [
            Tuning::new(1.0, true),
            Tuning::new(0.0, false),
            Tuning::new(-1.0, false),
            Tuning::new(f32::NAN, false),
        ] {
            assert!(t.off);
            assert_eq!(t.secs(tok::HOVER_IN), 0.0);
            assert_eq!(t.spring(tok::SPRING_OPEN), None);
        }
    }

    #[test]
    fn a_very_fast_spring_stays_stable() {
        // At ten times the speed SHOW is ω 600: still settles, never blows up.
        let (omega, zeta) = Tuning::new(10.0, false).spring(tok::SPRING_SHOW).unwrap();
        let mut s = Spring::new(0.0);
        s.target = 1.0;
        s.omega = omega;
        s.zeta = zeta;
        for _ in 0..30 {
            s.step(1.0 / 60.0);
            assert!(s.value.is_finite() && s.value < 1.01, "{}", s.value);
        }
        assert!(s.settled());
    }
}
