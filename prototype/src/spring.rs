//! Damped spring solved in closed form, the same maths as `AdwSpringAnimation`.
//!
//! A spring is evaluated at an absolute time, so evaluating it costs a few float
//! operations no matter how long it has been running. Retargeting reads the
//! current value and velocity and starts a new spring from there, which keeps the
//! motion continuous in both position and speed. Each segment keeps its own spring
//! parameters, so changing the parameters only affects later retargets.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    omega0: f64,
    zeta: f64,
    mass: f64,
    stiffness: f64,
}

impl SpringParams {
    pub fn new(damping_ratio: f64, mass: f64, stiffness: f64) -> Self {
        Self { omega0: (stiffness / mass).sqrt(), zeta: damping_ratio, mass, stiffness }
    }

    /// Damping ratio, mass and stiffness, as given to `new`.
    pub fn parts(&self) -> (f64, f64, f64) {
        (self.zeta, self.mass, self.stiffness)
    }

    /// Spring described by how long it feels, like SwiftUI's `spring(duration:bounce:)`:
    /// stiffness = (2π / duration)², damping ratio = 1 − bounce, mass 1.
    pub fn with_duration(duration: f64, bounce: f64) -> Self {
        Self::new(1.0 - bounce, 1.0, Self::stiffness_for(duration))
    }

    pub fn stiffness_for(duration: f64) -> f64 {
        (2.0 * std::f64::consts::PI / duration).powi(2)
    }
}

impl Default for SpringParams {
    fn default() -> Self {
        Self::new(1.0, 1.0, 300.0)
    }
}

/// Distance (px) and speed (px/s) below which a spring counts as settled.
const EPSILON_VALUE: f64 = 0.1;
const EPSILON_VELOCITY: f64 = 5.0;

#[derive(Clone, Copy, Debug)]
pub struct Spring {
    target: f64,
    /// Displacement from `target` at `start`.
    d0: f64,
    /// Velocity at `start`, in units per second.
    v0: f64,
    /// Animation time (seconds) when this segment started.
    start: f64,
    params: SpringParams,
}

impl Spring {
    pub fn at_rest(value: f64) -> Self {
        Self { target: value, d0: 0.0, v0: 0.0, start: 0.0, params: SpringParams::default() }
    }

    pub fn target(&self) -> f64 {
        self.target
    }

    /// Displacement from the target and velocity at time `now`.
    fn state(&self, now: f64) -> (f64, f64) {
        if self.d0 == 0.0 && self.v0 == 0.0 {
            return (0.0, 0.0);
        }
        let t = (now - self.start).max(0.0);
        let (w0, z, a, v0) = (self.params.omega0, self.params.zeta, self.d0, self.v0);

        if z < 1.0 {
            // Underdamped: oscillates around the target.
            let wd = w0 * (1.0 - z * z).sqrt();
            let b = (v0 + z * w0 * a) / wd;
            let e = (-z * w0 * t).exp();
            let (s, c) = (wd * t).sin_cos();
            let d = e * (a * c + b * s);
            let v = e * (-z * w0 * (a * c + b * s) + wd * (b * c - a * s));
            (d, v)
        } else if z == 1.0 {
            // Critically damped.
            let b = v0 + w0 * a;
            let e = (-w0 * t).exp();
            (e * (a + b * t), e * (b - w0 * (a + b * t)))
        } else {
            // Overdamped.
            let root = (z * z - 1.0).sqrt();
            let r1 = -w0 * (z - root);
            let r2 = -w0 * (z + root);
            let c2 = (v0 - r1 * a) / (r2 - r1);
            let c1 = a - c2;
            let (e1, e2) = ((r1 * t).exp(), (r2 * t).exp());
            (c1 * e1 + c2 * e2, c1 * r1 * e1 + c2 * r2 * e2)
        }
    }

    pub fn value(&self, now: f64) -> f64 {
        self.target + self.state(now).0
    }

    #[cfg_attr(not(test), allow(dead_code))]
    pub fn velocity(&self, now: f64) -> f64 {
        self.state(now).1
    }

    /// Head for `new_target` from wherever the spring is at `now`, keeping its speed.
    /// The new segment uses `params`. Returns whether the target changed.
    pub fn retarget(&mut self, params: SpringParams, now: f64, new_target: f64) -> bool {
        if new_target == self.target {
            return false;
        }
        let (d, v) = self.state(now);
        let current = self.target + d;
        *self = Self { target: new_target, d0: current - new_target, v0: v, start: now, params };
        true
    }

    pub fn is_settled(&self, now: f64) -> bool {
        let (d, v) = self.state(now);
        d.abs() < EPSILON_VALUE && v.abs() < EPSILON_VELOCITY
    }

    pub fn snap(&mut self) {
        *self = Self::at_rest(self.target);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_params() -> [SpringParams; 3] {
        [
            SpringParams::new(0.6, 1.0, 300.0),
            SpringParams::new(1.0, 1.0, 300.0),
            SpringParams::new(1.8, 1.0, 300.0),
        ]
    }

    fn moving(p: SpringParams) -> Spring {
        let mut s = Spring::at_rest(0.0);
        s.retarget(p, 0.0, 100.0);
        s
    }

    #[test]
    fn starts_at_previous_value_and_settles_on_target() {
        for p in all_params() {
            let s = moving(p);
            assert!((s.value(0.0) - 0.0).abs() < 1e-9);
            assert!((s.value(3.0) - 100.0).abs() < 0.1);
            assert!(s.is_settled(3.0));
            assert!(!s.is_settled(0.05));
        }
    }

    #[test]
    fn velocity_matches_numeric_derivative() {
        for p in all_params() {
            let s = moving(p);
            for t in [0.001, 0.03, 0.1, 0.25] {
                let h = 1e-6;
                let numeric = (s.value(t + h) - s.value(t - h)) / (2.0 * h);
                let analytic = s.velocity(t);
                assert!((numeric - analytic).abs() < 1e-2 * analytic.abs().max(1.0), "{numeric} vs {analytic}");
            }
        }
    }

    #[test]
    fn retarget_keeps_position_and_velocity() {
        for p in all_params() {
            let mut s = moving(p);
            let t = 0.08;
            let (value, velocity) = (s.value(t), s.velocity(t));
            assert!(s.retarget(p, t, -50.0));
            assert!((s.value(t) - value).abs() < 1e-9);
            assert!((s.velocity(t) - velocity).abs() < 1e-9);
            assert!((s.value(t + 3.0) - -50.0).abs() < 0.1);
        }
    }

    #[test]
    fn duration_spring_settles_close_to_its_duration() {
        let s = moving(SpringParams::with_duration(0.4, 0.0));
        // Critically damped: no overshoot, within 2 % at the stated duration.
        assert!((0..1000).all(|ms| s.value(ms as f64 / 1000.0) <= 100.0 + 1e-9));
        assert!((s.value(0.4) - 100.0).abs() < 2.0);
        assert!((s.value(0.2) - 100.0).abs() > 5.0);
    }
}
