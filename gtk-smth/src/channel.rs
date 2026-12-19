//! One animated number on either kind of curve, for the container and `ListAnimator`.

use crate::motion::Curve;
use crate::spring::{DEFAULT_PRECISION, Spring};
use crate::timed::Timed;

/// A number on a spring or a timed curve. A retarget with the other kind of curve starts
/// it from the current value and speed.
#[derive(Clone, Debug)]
pub(crate) enum Channel {
    Spring(Spring),
    Timed(Timed),
}

impl Channel {
    pub(crate) fn at_rest(value: f64) -> Self {
        Channel::Spring(Spring::at_rest(value))
    }

    /// At `value` with `velocity` at `start`, heading for `target`.
    pub(crate) fn moving(curve: Curve, start: f64, target: f64, value: f64, velocity: f64) -> Self {
        match curve {
            Curve::Spring(p) => Channel::Spring(Spring::moving(p, start, target, value, velocity)),
            Curve::Timed(p) => Channel::Timed(Timed::moving(p, start, target, value, velocity)),
        }
    }

    pub(crate) fn value(&self, now: f64) -> f64 {
        match self {
            Channel::Spring(s) => s.value(now),
            Channel::Timed(t) => t.value(now),
        }
    }

    pub(crate) fn velocity(&self, now: f64) -> f64 {
        match self {
            Channel::Spring(s) => s.velocity(now),
            Channel::Timed(t) => t.velocity(now),
        }
    }

    pub(crate) fn target(&self) -> f64 {
        match self {
            Channel::Spring(s) => s.target(),
            Channel::Timed(t) => t.target(),
        }
    }

    /// Head for `target` along `curve` from wherever it is at `now`; false if the target
    /// is the same (nothing changes then, not even the curve).
    pub(crate) fn retarget(&mut self, curve: Curve, now: f64, target: f64) -> bool {
        match (&mut *self, curve) {
            (Channel::Spring(s), Curve::Spring(p)) => s.retarget(p, now, target),
            (Channel::Timed(t), Curve::Timed(p)) => t.retarget(p, now, target),
            _ => {
                if target == self.target() || !target.is_finite() {
                    return false;
                }
                *self = Self::moving(curve, now, target, self.value(now), self.velocity(now));
                true
            }
        }
    }

    /// Whether it has arrived: a spring within the default precision and slow, a timed
    /// curve at its end.
    pub(crate) fn is_settled(&self, now: f64) -> bool {
        match self {
            Channel::Spring(s) => s.is_settled_within(now, DEFAULT_PRECISION),
            Channel::Timed(t) => t.is_settled(now),
        }
    }

    pub(crate) fn snap(&mut self) {
        *self = Self::at_rest(self.target());
    }

    /// The same motion moved by `delta`: every value and the target (a child that starts or
    /// stops sticking keeps its place on screen).
    pub(crate) fn shift(&mut self, delta: f64) {
        match self {
            Channel::Spring(s) => s.shift(delta),
            Channel::Timed(t) => t.shift(delta),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::motion::Preset;
    use crate::timed::{Easing, TimedParams};

    #[test]
    fn switching_kinds_keeps_position_and_speed() {
        let spring: Curve = Preset::Layout.into();
        let timed: Curve = TimedParams::new(0.3, Easing::EMPHASIZED).into();
        for (first, second) in [(spring, timed), (timed, spring)] {
            let mut c = Channel::at_rest(0.0);
            assert!(c.retarget(first, 0.0, 100.0));
            let at = 0.08;
            let (value, speed) = (c.value(at), c.velocity(at));
            assert!(speed.abs() > 1.0);
            assert!(c.retarget(second, at, -20.0));
            assert!((c.value(at) - value).abs() < 1e-9);
            assert!((c.velocity(at) - speed).abs() < 1e-6 * speed.abs());
            assert!(!c.retarget(second, at, -20.0));
            assert!(c.is_settled(at + 5.0));
            assert!((c.value(at + 5.0) + 20.0).abs() < 0.1);
            c.snap();
            assert_eq!(c.value(0.0), -20.0);
        }
    }

    #[test]
    fn shifting_moves_the_whole_motion() {
        let spring: Curve = Preset::Layout.into();
        let timed: Curve = TimedParams::new(0.3, Easing::EASE).into();
        for curve in [spring, timed] {
            let mut c = Channel::at_rest(0.0);
            c.retarget(curve, 0.0, 100.0);
            let mut moved = c.clone();
            moved.shift(-40.0);
            for t in [0.0, 0.05, 0.1, 0.2, 5.0] {
                assert!((moved.value(t) - (c.value(t) - 40.0)).abs() < 1e-9, "{curve:?} at {t}");
                assert!((moved.velocity(t) - c.velocity(t)).abs() < 1e-9);
            }
            assert_eq!(moved.target(), 60.0);
        }
    }
}
