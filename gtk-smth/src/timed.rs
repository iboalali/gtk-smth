//! Timed animations: a value that follows an easing curve over a fixed duration, next to
//! the springs in [`spring`](crate::spring).
//!
//! Springs have no duration and keep their speed through any retarget, which makes them
//! the better fit for things a user moves or interrupts. A timed curve is what design
//! systems specify for transitions with a known length: Material 3's easing and duration
//! tokens (see [`Easing`] and [`motion::DurationToken`]), CSS's `ease`, or a cubic Bézier
//! of an app's own. Both use the same [`Animatable`] values.
//!
//! Three levels, like the springs:
//!
//! - [`Timed`]: one number.
//! - [`TimedValue`]: a value of any [`Animatable`] type, stepped by time you pass in
//!   (for custom-drawn canvases and tests; [`motion::AnimationClock`] gives that time).
//! - [`TimedAnimation`]: a [`TimedValue`] driven by a widget's frame clock, with
//!   callbacks on every change and when it arrives, following [`motion::level`].
//!
//! # Retargeting mid-flight
//!
//! A new target while a timed animation runs doesn't restart it from where it is with a
//! fresh curve (that loses its speed: a visible jolt), and doesn't switch to a spring
//! (that changes how it feels). It is *additive*, the way UIKit retargets its animations:
//! the curve already running keeps running to its end, and a second curve over the full
//! duration adds the difference between the old target and the new one on top. The value
//! is the sum, so
//!
//! - the position never jumps;
//! - the speed doesn't jump either for curves that start at rest (every Material 3 curve
//!   except the decelerating ones, CSS `ease-in` and `ease-in-out`): the added curve
//!   starts with zero speed. A curve that starts moving (standard decelerate, linear)
//!   adds its own starting speed, as it would starting from rest;
//! - it arrives exactly one duration after the last retarget;
//! - retargeting back and forth quickly reads as one motion: two retargets in the same
//!   frame give exactly one curve to the last target.
//!
//! At most eight curves run at once per number; a ninth retarget within one duration
//! (a drag, say) folds them into one curve from where the value is, carrying its speed on
//! for the duration (see [`Timed::moving`]).
//!
//! ```no_run
//! use gtk::prelude::*;
//! use gtk_smth::motion::DurationToken;
//! use gtk_smth::timed::{Easing, TimedAnimation, TimedParams};
//!
//! # fn f(area: &gtk::DrawingArea) {
//! let offset = TimedAnimation::new(area, 0.0_f64);
//! offset.set_params(TimedParams::new(DurationToken::Long2.seconds(), Easing::EMPHASIZED));
//! offset.connect_value_changed({
//!     let area = area.clone();
//!     move |_| area.queue_draw()
//! });
//! offset.animate_to(240.0);
//! # }
//! ```
//!
//! [`Animatable`]: crate::spring::Animatable
//! [`motion::DurationToken`]: crate::motion::DurationToken
//! [`motion::AnimationClock`]: crate::motion::AnimationClock
//! [`motion::level`]: crate::motion::level

use std::marker::PhantomData;

use gtk::prelude::*;

use crate::driver::Stepper;
use crate::spring::Animatable;

/// An easing curve: maps progress in time (0 to 1) to progress of the value (0 to 1,
/// possibly beyond for curves that overshoot).
///
/// The named curves are Material 3's (verified against AndroidX's `MotionTokens`, the
/// Android framework's interpolators and material-web's tokens) and CSS's. A cubic Bézier
/// is evaluated exactly (the curve is solved for the time, not sampled), as are
/// [`Path`](Self::Path)s of several cubic pieces such as Material's emphasized curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Easing {
    /// Constant speed.
    Linear,
    /// A cubic Bézier from (0, 0) to (1, 1) with control points (x1, y1) and (x2, y2),
    /// like CSS's `cubic-bezier()`. x1 and x2 are kept within 0 to 1 (so the curve is a
    /// function of time); y1 and y2 can go beyond to overshoot.
    CubicBezier(f64, f64, f64, f64),
    /// Cubic Bézier pieces joined end to end, from (0, 0) to (1, 1), like the `pathData`
    /// of Android's `PathInterpolator`: each piece is `[x1, y1, x2, y2, x3, y3]` (two
    /// control points and the end point; it starts where the previous one ended). x must
    /// not decrease along the path, and the last end point must be (1, 1).
    Path(&'static [[f64; 6]]),
}

/// Material 3's emphasized curve, as Android defines it (`M 0,0 C 0.05, 0, 0.133333,
/// 0.06, 0.166666, 0.4 C 0.208333, 0.82, 0.25, 1, 1, 1`).
const EMPHASIZED_PATH: [[f64; 6]; 2] = [[0.05, 0.0, 0.133333, 0.06, 0.166666, 0.4], [0.208333, 0.82, 0.25, 1.0, 1.0, 1.0]];

impl Easing {
    /// No easing.
    pub const LINEAR: Easing = Easing::Linear;
    /// Material 3 standard: `cubic-bezier(0.2, 0, 0, 1)`. For small, utility-focused
    /// transitions.
    pub const STANDARD: Easing = Easing::CubicBezier(0.2, 0.0, 0.0, 1.0);
    /// Material 3 standard accelerate: `cubic-bezier(0.3, 0, 1, 1)`, for things leaving
    /// the screen for good.
    pub const STANDARD_ACCELERATE: Easing = Easing::CubicBezier(0.3, 0.0, 1.0, 1.0);
    /// Material 3 standard decelerate: `cubic-bezier(0, 0, 0, 1)`, for things entering.
    pub const STANDARD_DECELERATE: Easing = Easing::CubicBezier(0.0, 0.0, 0.0, 1.0);
    /// Material 3 emphasized: the two-piece path Android uses (`@interpolator/emphasized`,
    /// `m3_sys_motion_easing_emphasized`), not the single-Bézier stand-in some toolkits
    /// use. Material's default for most transitions.
    pub const EMPHASIZED: Easing = Easing::Path(&EMPHASIZED_PATH);
    /// Material 3 emphasized accelerate: `cubic-bezier(0.3, 0, 0.8, 0.15)`.
    pub const EMPHASIZED_ACCELERATE: Easing = Easing::CubicBezier(0.3, 0.0, 0.8, 0.15);
    /// Material 3 emphasized decelerate: `cubic-bezier(0.05, 0.7, 0.1, 1)`.
    pub const EMPHASIZED_DECELERATE: Easing = Easing::CubicBezier(0.05, 0.7, 0.1, 1.0);
    /// Material's legacy standard ("fast out, slow in", Material 2 and Android's
    /// `FastOutSlowInInterpolator`): `cubic-bezier(0.4, 0, 0.2, 1)`.
    pub const LEGACY: Easing = Easing::CubicBezier(0.4, 0.0, 0.2, 1.0);
    /// Material's legacy accelerate: `cubic-bezier(0.4, 0, 1, 1)`.
    pub const LEGACY_ACCELERATE: Easing = Easing::CubicBezier(0.4, 0.0, 1.0, 1.0);
    /// Material's legacy decelerate: `cubic-bezier(0, 0, 0.2, 1)`.
    pub const LEGACY_DECELERATE: Easing = Easing::CubicBezier(0.0, 0.0, 0.2, 1.0);
    /// CSS `ease`: `cubic-bezier(0.25, 0.1, 0.25, 1)`.
    pub const EASE: Easing = Easing::CubicBezier(0.25, 0.1, 0.25, 1.0);
    /// CSS `ease-in`: `cubic-bezier(0.42, 0, 1, 1)`.
    pub const EASE_IN: Easing = Easing::CubicBezier(0.42, 0.0, 1.0, 1.0);
    /// CSS `ease-out`: `cubic-bezier(0, 0, 0.58, 1)`.
    pub const EASE_OUT: Easing = Easing::CubicBezier(0.0, 0.0, 0.58, 1.0);
    /// CSS `ease-in-out`: `cubic-bezier(0.42, 0, 0.58, 1)`.
    pub const EASE_IN_OUT: Easing = Easing::CubicBezier(0.42, 0.0, 0.58, 1.0);

    /// The value's progress at time progress `t` (both 0 to 1). Exactly 0 at or before
    /// the start and exactly 1 at or after the end.
    pub fn transform(&self, t: f64) -> f64 {
        if t.is_nan() || t <= 0.0 {
            return 0.0;
        }
        if t >= 1.0 {
            return 1.0;
        }
        match *self {
            Easing::Linear => t,
            Easing::CubicBezier(x1, y1, x2, y2) => Piece::bezier(x1, y1, x2, y2).value(t),
            Easing::Path(pieces) => Piece::find(pieces, t).value(t),
        }
    }

    /// The slope of the curve at `t`: the value's speed in units of (distance /
    /// duration). Very large where a curve starts or ends vertically.
    pub fn slope(&self, t: f64) -> f64 {
        let t = t.clamp(0.0, 1.0);
        match *self {
            Easing::Linear => 1.0,
            Easing::CubicBezier(x1, y1, x2, y2) => Piece::bezier(x1, y1, x2, y2).slope(t),
            Easing::Path(pieces) => Piece::find(pieces, t).slope(t),
        }
    }
}

impl Default for Easing {
    /// [`Easing::STANDARD`].
    fn default() -> Self {
        Easing::STANDARD
    }
}

/// One cubic Bézier piece: x and y of its four points.
struct Piece {
    x: [f64; 4],
    y: [f64; 4],
}

impl Piece {
    fn bezier(x1: f64, y1: f64, x2: f64, y2: f64) -> Self {
        Piece { x: [0.0, x1.clamp(0.0, 1.0), x2.clamp(0.0, 1.0), 1.0], y: [0.0, y1, y2, 1.0] }
    }

    /// The piece of a path that covers `t`.
    fn find(pieces: &[[f64; 6]], t: f64) -> Self {
        let (mut x0, mut y0) = (0.0, 0.0);
        for (n, p) in pieces.iter().enumerate() {
            if t <= p[4] || n + 1 == pieces.len() {
                return Piece { x: [x0, p[0], p[2], p[4]], y: [y0, p[1], p[3], p[5]] };
            }
            (x0, y0) = (p[4], p[5]);
        }
        // An empty path: linear.
        Piece { x: [0.0, 0.0, 1.0, 1.0], y: [0.0, 0.0, 1.0, 1.0] }
    }

    fn at(p: &[f64; 4], s: f64) -> f64 {
        let u = 1.0 - s;
        u * u * u * p[0] + 3.0 * u * u * s * p[1] + 3.0 * u * s * s * p[2] + s * s * s * p[3]
    }

    fn derivative(p: &[f64; 4], s: f64) -> f64 {
        let u = 1.0 - s;
        3.0 * u * u * (p[1] - p[0]) + 6.0 * u * s * (p[2] - p[1]) + 3.0 * s * s * (p[3] - p[2])
    }

    /// The curve parameter where x is `t`: Newton's method, bisection if it strays.
    fn solve(&self, t: f64) -> f64 {
        let span = self.x[3] - self.x[0];
        if span <= 0.0 {
            return 1.0;
        }
        let mut s = ((t - self.x[0]) / span).clamp(0.0, 1.0);
        for _ in 0..8 {
            let error = Self::at(&self.x, s) - t;
            if error.abs() < 1e-12 {
                return s;
            }
            let d = Self::derivative(&self.x, s);
            if d.abs() < 1e-9 {
                break;
            }
            s -= error / d;
            if !(0.0..=1.0).contains(&s) {
                break;
            }
        }
        let (mut lo, mut hi) = (0.0, 1.0);
        s = ((t - self.x[0]) / span).clamp(0.0, 1.0);
        for _ in 0..64 {
            let x = Self::at(&self.x, s);
            if (x - t).abs() < 1e-12 {
                break;
            }
            if x < t {
                lo = s;
            } else {
                hi = s;
            }
            s = 0.5 * (lo + hi);
        }
        s
    }

    fn value(&self, t: f64) -> f64 {
        Self::at(&self.y, self.solve(t))
    }

    fn slope(&self, t: f64) -> f64 {
        let s = self.solve(t);
        let dx = Self::derivative(&self.x, s);
        if dx.abs() > 1e-6 {
            return Self::derivative(&self.y, s) / dx;
        }
        // Vertical (or a cusp) here: the slope over a small step inside the piece.
        let h = 1e-4;
        let (a, b) = if t + h <= self.x[3] { (t, t + h) } else { (t - h, t) };
        (self.value(b) - self.value(a)) / (b - a)
    }
}

/// How a timed animation runs: its duration (seconds) and easing curve.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TimedParams {
    duration: f64,
    easing: Easing,
}

impl TimedParams {
    /// `duration` in seconds (negative counts as 0: a jump), along `easing`.
    pub fn new(duration: f64, easing: Easing) -> Self {
        Self { duration: duration.max(0.0), easing }
    }

    /// The duration in seconds.
    pub fn duration(&self) -> f64 {
        self.duration
    }

    /// The easing curve.
    pub fn easing(&self) -> Easing {
        self.easing
    }

    /// Progress of the value `elapsed` seconds into the animation (0 to 1, or beyond for
    /// curves that overshoot).
    pub fn progress(&self, elapsed: f64) -> f64 {
        if self.duration <= 0.0 {
            return if elapsed >= 0.0 { 1.0 } else { 0.0 };
        }
        self.easing.transform(elapsed / self.duration)
    }

    /// The speed of the progress `elapsed` seconds in (per second).
    fn progress_speed(&self, elapsed: f64) -> f64 {
        if self.duration <= 0.0 || elapsed < 0.0 || elapsed >= self.duration {
            return 0.0;
        }
        self.easing.slope(elapsed / self.duration) / self.duration
    }
}

impl Default for TimedParams {
    /// 300 ms (Material's medium 2) on the standard curve.
    fn default() -> Self {
        Self::new(0.3, Easing::STANDARD)
    }
}

/// How many curves run at once on one number before they are folded into one.
const MAX_SEGMENTS: usize = 8;

/// One curve adding `delta` from `start` on.
#[derive(Clone, Copy, Debug)]
struct Segment {
    delta: f64,
    start: f64,
    params: TimedParams,
}

impl Segment {
    fn end(&self) -> f64 {
        self.start + self.params.duration
    }
}

/// A speed carried into a timed animation that started from a moving value: it fades out
/// over the duration (`velocity · d · τ(1 − τ)²` for progress τ: the starting speed, zero
/// distance added at the end, and no speed left there).
#[derive(Clone, Copy, Debug)]
struct Carry {
    velocity: f64,
    start: f64,
    duration: f64,
}

impl Carry {
    fn value(&self, now: f64) -> f64 {
        let t = now - self.start;
        if t <= 0.0 || t >= self.duration {
            return 0.0;
        }
        let tau = t / self.duration;
        self.velocity * self.duration * tau * (1.0 - tau) * (1.0 - tau)
    }

    fn velocity(&self, now: f64) -> f64 {
        let t = now - self.start;
        if t < 0.0 || t >= self.duration {
            return 0.0;
        }
        let tau = t / self.duration;
        self.velocity * (1.0 - tau) * (1.0 - 3.0 * tau)
    }

    fn done(&self, now: f64) -> bool {
        now >= self.start + self.duration
    }
}

/// One number on a timed curve: where it is heading, and the curves running since the
/// last retargets (see [retargeting](self#retargeting-mid-flight)). Time is in seconds on
/// any clock, the same one for every call.
#[derive(Clone, Debug)]
pub struct Timed {
    /// The value every running curve adds to.
    base: f64,
    target: f64,
    segments: Vec<Segment>,
    carry: Option<Carry>,
}

impl Timed {
    /// At rest at `value`.
    pub fn at_rest(value: f64) -> Self {
        Self { base: value, target: value, segments: Vec::new(), carry: None }
    }

    /// At `value`, moving at `velocity` (units per second) at time `start`, heading for
    /// `target` along `params`. The speed fades out over the duration (it ends exactly on
    /// the target, on time), so a value handed over from a spring or a drag carries on
    /// without a jolt.
    pub fn moving(params: TimedParams, start: f64, target: f64, value: f64, velocity: f64) -> Self {
        let mut timed = Self::at_rest(value);
        timed.target = target;
        if target != value {
            timed.segments.push(Segment { delta: target - value, start, params });
        }
        if velocity != 0.0 && params.duration > 0.0 {
            timed.carry = Some(Carry { velocity, start, duration: params.duration });
        }
        timed
    }

    /// Where it is heading.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// The value at time `now`.
    pub fn value(&self, now: f64) -> f64 {
        if self.is_settled(now) {
            return self.target;
        }
        let mut value = self.base;
        for s in &self.segments {
            // Compared with the end itself, so "settled" and "on the target" agree exactly.
            value += if now >= s.end() { s.delta } else { s.delta * s.params.progress(now - s.start) };
        }
        if let Some(carry) = &self.carry {
            value += carry.value(now);
        }
        value
    }

    /// The velocity at time `now`, in units per second.
    pub fn velocity(&self, now: f64) -> f64 {
        let mut velocity: f64 =
            self.segments.iter().filter(|s| now < s.end()).map(|s| s.delta * s.params.progress_speed(now - s.start)).sum();
        if let Some(carry) = &self.carry {
            velocity += carry.velocity(now);
        }
        velocity
    }

    /// Head for `new_target` from wherever it is at `now`: a new curve along `params`
    /// adds the difference (see [retargeting](self#retargeting-mid-flight)). Returns
    /// whether the target changed (the same target again changes nothing). A target that
    /// isn't a finite number (a 0/0 somewhere) is ignored; a value that isn't finite (made
    /// [`at_rest`](Self::at_rest) or [`moving`](Self::moving) with such a number) rests on
    /// the new target.
    pub fn retarget(&mut self, params: TimedParams, now: f64, new_target: f64) -> bool {
        if new_target == self.target || !new_target.is_finite() {
            return false;
        }
        if !self.base.is_finite() || !self.target.is_finite() {
            *self = Self::at_rest(new_target);
            return true;
        }
        self.fold(now);
        if self.segments.len() >= MAX_SEGMENTS {
            *self = Self::moving(params, now, new_target, self.value(now), self.velocity(now));
            return true;
        }
        self.segments.push(Segment { delta: new_target - self.target, start: now, params });
        self.target = new_target;
        true
    }

    /// Drop curves that have ended by `now` into the base value.
    fn fold(&mut self, now: f64) {
        let mut base = self.base;
        self.segments.retain(|s| {
            let done = now >= s.end();
            if done {
                base += s.delta;
            }
            !done
        });
        self.base = base;
        if self.carry.is_some_and(|c| c.done(now)) {
            self.carry = None;
        }
    }

    /// Whether every curve has ended at `now` (the value is then exactly the target).
    pub fn is_settled(&self, now: f64) -> bool {
        self.segments.iter().all(|s| now >= s.end()) && self.carry.is_none_or(|c| c.done(now))
    }

    /// Jump to the target and stop.
    pub fn snap(&mut self) {
        *self = Self::at_rest(self.target);
    }

    /// The same motion moved by `delta` (value and target alike).
    pub(crate) fn shift(&mut self, delta: f64) {
        self.base += delta;
        self.target += delta;
    }

    /// When the last running curve ends (`None` at rest).
    pub fn end_time(&self) -> Option<f64> {
        let ends = self.segments.iter().map(Segment::end).chain(self.carry.map(|c| c.start + c.duration));
        ends.reduce(f64::max)
    }
}

/// A value on a timed curve, stepped by time you pass in (seconds, one clock of your
/// choice). Every channel of the value has its own [`Timed`], all with the same
/// parameters. Mirrors [`SpringValue`](crate::spring::SpringValue).
#[derive(Clone, Debug)]
pub struct TimedValue<T: Animatable> {
    channels: Vec<Timed>,
    params: TimedParams,
    _value: PhantomData<T>,
}

impl<T: Animatable> TimedValue<T> {
    /// At rest at `value`, with the default curve ([`TimedParams::default`]).
    pub fn new(value: T) -> Self {
        Self { channels: (0..T::CHANNELS).map(|i| Timed::at_rest(value.channel(i))).collect(), params: TimedParams::default(), _value: PhantomData }
    }

    /// With this curve for the next retargets.
    pub fn with_params(mut self, params: TimedParams) -> Self {
        self.params = params;
        self
    }

    /// The curve for the next retargets; running curves keep theirs.
    pub fn set_params(&mut self, params: TimedParams) {
        self.params = params;
    }

    /// The curve for the next retargets.
    pub fn params(&self) -> TimedParams {
        self.params
    }

    /// The value at time `now`.
    pub fn value(&self, now: f64) -> T {
        crate::spring::from_channels(self.channels.iter().map(|s| s.value(now)))
    }

    /// The velocity of each channel at time `now` (channel units per second), as a `T`.
    pub fn velocity(&self, now: f64) -> T {
        crate::spring::from_channels(self.channels.iter().map(|s| s.velocity(now)))
    }

    /// Where it is heading.
    pub fn target(&self) -> T {
        let c: Vec<f64> = self.channels.iter().map(Timed::target).collect();
        T::from_channels(&c)
    }

    /// Head for `target` from wherever the value is at `now` (see
    /// [retargeting](self#retargeting-mid-flight)). Returns whether any channel's target
    /// changed.
    pub fn animate_to(&mut self, now: f64, target: T) -> bool {
        let params = self.params;
        let mut changed = false;
        for (i, channel) in self.channels.iter_mut().enumerate() {
            changed |= channel.retarget(params, now, target.channel(i));
        }
        changed
    }

    /// Rest at `value` at once, without animating.
    pub fn jump_to(&mut self, value: T) {
        for (i, channel) in self.channels.iter_mut().enumerate() {
            *channel = Timed::at_rest(value.channel(i));
        }
    }

    /// Jump to the target and stop.
    pub fn finish(&mut self) {
        self.channels.iter_mut().for_each(Timed::snap);
    }

    /// Whether every curve has ended at `now`.
    pub fn is_settled(&self, now: f64) -> bool {
        self.channels.iter().all(|c| c.is_settled(now))
    }

    /// When the last running curve ends (`None` at rest).
    pub fn end_time(&self) -> Option<f64> {
        self.channels.iter().filter_map(Timed::end_time).reduce(f64::max)
    }
}

impl<T: Animatable> Stepper<T> for TimedValue<T> {
    fn value(&self, now: f64) -> T {
        self.value(now)
    }
    fn velocity(&self, now: f64) -> T {
        self.velocity(now)
    }
    fn target(&self) -> T {
        self.target()
    }
    fn animate_to(&mut self, now: f64, target: T) -> bool {
        self.animate_to(now, target)
    }
    fn jump_to(&mut self, value: T) {
        self.jump_to(value)
    }
    fn finish(&mut self) {
        self.finish()
    }
    fn is_settled(&self, now: f64) -> bool {
        self.is_settled(now)
    }
}

crate::driver::animation_type! {
    /// A value on a timed curve, driven by a widget's frame clock. Mirrors
    /// [`SpringAnimation`](crate::spring::SpringAnimation).
    ///
    /// [`animate_to`](Self::animate_to) starts or retargets the animation (additively,
    /// see [retargeting](self#retargeting-mid-flight)); on every frame the value moves and
    /// the [`connect_value_changed`](Self::connect_value_changed) callbacks run (queue a
    /// redraw there), and when it arrives the [`connect_settled`](Self::connect_settled)
    /// ones.
    ///
    /// It follows [`motion::level`](crate::motion::level) like `SpringAnimation`: a
    /// [`MotionKind::Movement`](crate::motion::MotionKind::Movement) (the default) jumps
    /// unless the level is `Full`, a [`MotionKind::Effect`](crate::motion::MotionKind::Effect)
    /// (a fade, a colour) still runs at `Reduced`; both jump with animations off and
    /// while the widget isn't mapped; one running when its widget is unmapped ends at its
    /// target there. Time starts with the first frame that shows the
    /// change: a slow first frame (building widgets, decoding a picture) doesn't make it
    /// jump.
    ///
    /// A cheap handle (`Clone` shares the animation); it stops when the last handle is
    /// dropped.
    TimedAnimation, TimedValue, "TimedAnimation"
}

impl<T: Animatable> TimedAnimation<T> {
    /// The curve for the next retargets (running curves keep theirs).
    pub fn set_params(&self, params: TimedParams) {
        self.0.with_stepper(|s| s.set_params(params));
    }

    /// The curve for the next retargets.
    pub fn params(&self) -> TimedParams {
        self.0.with_stepper(|s| s.params())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A NaN target is ignored, and a value made with one rests on the next target.
    #[test]
    fn non_finite_targets_dont_poison_it() {
        let p = TimedParams::default();
        let mut t = Timed::at_rest(0.0);
        assert!(!t.retarget(p, 0.0, f64::NAN));
        assert!(!t.retarget(p, 0.0, f64::INFINITY));
        assert!(t.retarget(p, 0.1, 5.0));
        assert_eq!(t.value(10.0), 5.0);
        let mut t = Timed::at_rest(f64::NAN);
        assert!(t.retarget(p, 0.0, 5.0));
        assert!(t.is_settled(10.0) && t.value(10.0) == 5.0);
    }

    const ALL: [Easing; 14] = [
        Easing::LINEAR,
        Easing::STANDARD,
        Easing::STANDARD_ACCELERATE,
        Easing::STANDARD_DECELERATE,
        Easing::EMPHASIZED,
        Easing::EMPHASIZED_ACCELERATE,
        Easing::EMPHASIZED_DECELERATE,
        Easing::LEGACY,
        Easing::LEGACY_ACCELERATE,
        Easing::LEGACY_DECELERATE,
        Easing::EASE,
        Easing::EASE_IN,
        Easing::EASE_OUT,
        Easing::EASE_IN_OUT,
    ];

    /// The same curve by brute force: sample the Bézier densely and interpolate.
    fn sampled(points: [[f64; 8]; 2], n_pieces: usize, t: f64) -> f64 {
        let mut best = (f64::MAX, 0.0);
        for piece in &points[..n_pieces] {
            for k in 0..=20000 {
                let s = k as f64 / 20000.0;
                let x = Piece::at(&[piece[0], piece[2], piece[4], piece[6]], s);
                let y = Piece::at(&[piece[1], piece[3], piece[5], piece[7]], s);
                if (x - t).abs() < best.0 {
                    best = ((x - t).abs(), y);
                }
            }
        }
        best.1
    }

    #[test]
    fn ends_are_exact_and_presets_are_monotonic() {
        for e in ALL {
            assert_eq!(e.transform(0.0), 0.0, "{e:?}");
            assert_eq!(e.transform(1.0), 1.0, "{e:?}");
            assert_eq!(e.transform(-0.5), 0.0);
            assert_eq!(e.transform(1.5), 1.0);
            let mut last = 0.0;
            for k in 0..=1000 {
                let v = e.transform(k as f64 / 1000.0);
                assert!(v >= last - 1e-12, "{e:?} goes back at {k}");
                last = v;
            }
        }
    }

    #[test]
    fn bezier_matches_a_sampled_curve() {
        let standard = [[0.0, 0.0, 0.2, 0.0, 0.0, 1.0, 1.0, 1.0], [0.0; 8]];
        let emphasized = [
            [0.0, 0.0, 0.05, 0.0, 0.133333, 0.06, 0.166666, 0.4],
            [0.166666, 0.4, 0.208333, 0.82, 0.25, 1.0, 1.0, 1.0],
        ];
        for k in 1..20 {
            let t = k as f64 / 20.0;
            assert!((Easing::STANDARD.transform(t) - sampled(standard, 1, t)).abs() < 2e-3, "standard at {t}");
            assert!((Easing::EMPHASIZED.transform(t) - sampled(emphasized, 2, t)).abs() < 2e-3, "emphasized at {t}");
        }
        // The emphasized path's joint is exactly on the curve.
        assert!((Easing::EMPHASIZED.transform(0.166666) - 0.4).abs() < 1e-9);
        // It is not the single Bézier (0.2, 0, 0, 1) some toolkits use for it.
        assert!((Easing::EMPHASIZED.transform(0.1) - Easing::STANDARD.transform(0.1)).abs() > 0.05);
    }

    #[test]
    fn slope_matches_numeric_derivative() {
        for e in ALL {
            for k in 1..20 {
                let t = k as f64 / 20.0;
                let h = 1e-6;
                let numeric = (e.transform(t + h) - e.transform(t - h)) / (2.0 * h);
                let slope = e.slope(t);
                assert!((numeric - slope).abs() < 1e-3 * slope.abs().max(1.0), "{e:?} at {t}: {numeric} vs {slope}");
            }
        }
        assert_eq!(Easing::STANDARD.slope(0.0), 0.0, "Material's standard curve starts at rest");
        assert_eq!(Easing::EMPHASIZED.slope(0.0), 0.0, "so does emphasized");
    }

    #[test]
    fn runs_for_its_duration_and_ends_exactly() {
        let p = TimedParams::new(0.3, Easing::EMPHASIZED);
        let mut t = Timed::at_rest(0.0);
        assert!(t.retarget(p, 1.0, 100.0));
        assert_eq!(t.value(1.0), 0.0);
        assert!((t.value(1.15) - 100.0 * Easing::EMPHASIZED.transform(0.5)).abs() < 1e-9);
        assert!(!t.is_settled(1.299));
        assert!(t.is_settled(1.3));
        assert_eq!(t.value(1.3), 100.0);
        assert_eq!(t.end_time(), Some(1.3));
        assert!(!t.retarget(p, 1.1, 100.0), "the same target changes nothing");
    }

    #[test]
    fn retarget_keeps_position_and_speed() {
        for e in [Easing::STANDARD, Easing::EMPHASIZED, Easing::EMPHASIZED_ACCELERATE, Easing::LEGACY, Easing::EASE_IN_OUT] {
            let p = TimedParams::new(0.4, e);
            let mut t = Timed::at_rest(0.0);
            t.retarget(p, 0.0, 100.0);
            for at in [0.05, 0.13, 0.2, 0.33] {
                let (value, speed) = (t.value(at), t.velocity(at));
                let mut turned = t.clone();
                assert!(turned.retarget(p, at, -40.0));
                assert!((turned.value(at) - value).abs() < 1e-9, "{e:?} jumps at {at}");
                assert!((turned.velocity(at) - speed).abs() < 1e-6 * speed.abs().max(1.0), "{e:?} jolts at {at}");
                // Continuous just after, too, and on the target one duration later.
                let h = 1e-4;
                assert!((turned.value(at + h) - value - speed * h).abs() < 0.05);
                assert!(!turned.is_settled(at + 0.399));
                assert!(turned.is_settled(at + 0.4));
                assert_eq!(turned.value(at + 0.4), -40.0);
            }
        }
    }

    #[test]
    fn two_retargets_in_one_frame_are_one_curve() {
        let p = TimedParams::new(0.3, Easing::STANDARD);
        let mut twice = Timed::at_rest(0.0);
        twice.retarget(p, 0.0, 50.0);
        twice.retarget(p, 0.0, 200.0);
        let mut once = Timed::at_rest(0.0);
        once.retarget(p, 0.0, 200.0);
        for k in 0..=30 {
            let now = k as f64 / 100.0;
            assert!((twice.value(now) - once.value(now)).abs() < 1e-9);
        }
    }

    #[test]
    fn many_retargets_fold_without_a_jump() {
        let p = TimedParams::new(0.3, Easing::EMPHASIZED);
        let mut t = Timed::at_rest(0.0);
        let mut now = 0.0;
        for k in 0..40 {
            let before = (t.value(now), t.velocity(now));
            t.retarget(p, now, (k % 7) as f64 * 30.0 + 1.0);
            assert!((t.value(now) - before.0).abs() < 1e-9, "jump at retarget {k}");
            assert!((t.velocity(now) - before.1).abs() < 1e-6 * before.1.abs().max(1.0), "jolt at retarget {k}");
            assert!(t.segments.len() <= MAX_SEGMENTS);
            now += 1.0 / 60.0;
        }
        let end = t.end_time().unwrap();
        assert!(t.is_settled(end));
        assert_eq!(t.value(end), t.target());
    }

    #[test]
    fn moving_carries_its_speed_and_arrives_on_time() {
        let p = TimedParams::new(0.5, Easing::STANDARD);
        let t = Timed::moving(p, 2.0, 100.0, 10.0, 400.0);
        assert_eq!(t.value(2.0), 10.0);
        assert!((t.velocity(2.0) - 400.0).abs() < 1e-9);
        assert!(t.is_settled(2.5));
        assert_eq!(t.value(2.5), 100.0);
        assert!(!t.is_settled(2.49));
    }

    #[test]
    fn timed_value_moves_every_channel_together() {
        let mut v = TimedValue::new((0.0, 0.0)).with_params(TimedParams::new(0.2, Easing::LINEAR));
        assert!(v.animate_to(0.0, (10.0, -20.0)));
        assert_eq!(v.value(0.1), (5.0, -10.0));
        assert_eq!(v.velocity(0.1), (50.0, -100.0));
        assert!(!v.is_settled(0.1));
        assert!(v.is_settled(0.2));
        assert_eq!(v.end_time(), Some(0.2));
        v.finish();
        assert_eq!(v.value(0.0), (10.0, -20.0));
        v.jump_to((1.0, 1.0));
        assert_eq!(v.target(), (1.0, 1.0));
        assert_eq!(v.end_time(), None);
    }

    #[test]
    fn zero_duration_jumps() {
        let mut t = Timed::at_rest(0.0);
        t.retarget(TimedParams::new(0.0, Easing::STANDARD), 1.0, 5.0);
        assert_eq!(t.value(0.9), 0.0);
        assert_eq!(t.value(1.0), 5.0);
        assert!(t.is_settled(1.0));
    }
}
