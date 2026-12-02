//! Damped springs solved in closed form, the same maths as `AdwSpringAnimation`, usable
//! without a container.
//!
//! A spring is evaluated at an absolute time, so evaluating it costs a few float
//! operations however long it has been running. Retargeting reads the current value and
//! velocity and starts a new spring from there, which keeps the motion continuous in both
//! position and speed: a click in the middle of an animation turns the value towards the
//! new target without a jolt. Each segment keeps its own spring parameters, so changing
//! the parameters only affects later retargets. [`AnimatedContainer`](crate::AnimatedContainer)
//! runs on exactly these springs.
//!
//! Three levels:
//!
//! - [`Spring`]: one number, one segment at a time; the building block.
//! - [`SpringValue`]: a value of any [`Animatable`] type (a number, a point, a rect, a
//!   colour, a transform), stepped by time you pass in. For custom-drawn canvases that
//!   already have a frame clock callback driving many values, and for tests.
//! - [`SpringAnimation`]: a [`SpringValue`] driven by a widget's frame clock, with
//!   callbacks on every change and when it settles, following [`motion::level`]
//!   (reduced motion and disabled animations jump to the target).
//!
//! ```no_run
//! use gtk::prelude::*;
//! use gtk_smth::spring::{SpringAnimation, SpringValue};
//! use gtk_smth::motion::Preset;
//!
//! # fn f(area: &gtk::DrawingArea) {
//! // Driven by the area's frame clock: redraw on every step.
//! let zoom = SpringAnimation::new(area, 1.0_f64);
//! zoom.set_precision(0.0005); // a zoom factor, not pixels
//! zoom.connect_value_changed({
//!     let area = area.clone();
//!     move |_| area.queue_draw()
//! });
//! zoom.animate_to(2.0); // and again mid-flight: it turns around, keeping its speed
//!
//! // Stepped by hand, here in seconds since some start.
//! let mut position = SpringValue::new(gtk::graphene::Point::new(0.0, 0.0))
//!     .with_params(Preset::ExpressiveSpatialDefault.params());
//! position.animate_to(0.0, gtk::graphene::Point::new(200.0, 80.0));
//! let halfway = position.value(0.15);
//! let done = position.is_settled(2.0);
//! # let _ = (halfway, done);
//! # }
//! ```
//!
//! [`motion::level`]: crate::motion::level

use std::cell::{Cell, RefCell};
use std::marker::PhantomData;
use std::rc::{Rc, Weak};

use gtk::{gdk, glib, graphene, prelude::*};

use crate::layout_manager::{ChildTransform, Rect};
use crate::motion::{self, MotionLevel};

/// A spring's physical parameters: damping ratio, mass and stiffness.
///
/// A damping ratio below 1 overshoots and bounces, 1 is critically damped (the fastest
/// without overshoot), above 1 creeps in. See [`motion::Preset`]
/// for named ones.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    omega0: f64,
    zeta: f64,
    mass: f64,
    stiffness: f64,
}

impl SpringParams {
    /// A spring from its damping ratio, mass and stiffness, like `AdwSpringParams`.
    pub fn new(damping_ratio: f64, mass: f64, stiffness: f64) -> Self {
        Self { omega0: (stiffness / mass).sqrt(), zeta: damping_ratio, mass, stiffness }
    }

    /// Damping ratio, mass and stiffness, as given to [`new`](Self::new).
    pub fn parts(&self) -> (f64, f64, f64) {
        (self.zeta, self.mass, self.stiffness)
    }

    /// The damping ratio.
    pub fn damping_ratio(&self) -> f64 {
        self.zeta
    }

    /// The mass.
    pub fn mass(&self) -> f64 {
        self.mass
    }

    /// The stiffness.
    pub fn stiffness(&self) -> f64 {
        self.stiffness
    }

    /// A spring described by how long it feels, like SwiftUI's
    /// `spring(duration:bounce:)`: stiffness = (2π / duration)², damping ratio =
    /// 1 − bounce, mass 1.
    pub fn with_duration(duration: f64, bounce: f64) -> Self {
        Self::new(1.0 - bounce, 1.0, Self::stiffness_for(duration))
    }

    /// The stiffness [`with_duration`](Self::with_duration) uses for a duration (in
    /// seconds) at mass 1.
    pub fn stiffness_for(duration: f64) -> f64 {
        (2.0 * std::f64::consts::PI / duration).powi(2)
    }
}

impl Default for SpringParams {
    /// Critically damped, mass 1, stiffness 300.
    fn default() -> Self {
        Self::new(1.0, 1.0, 300.0)
    }
}

/// The distance below which [`Spring::is_settled`] counts a spring as arrived (pixels,
/// for the container), and the factor from it to the speed limit (units per second).
pub const DEFAULT_PRECISION: f64 = 0.1;
const VELOCITY_PER_PRECISION: f64 = 50.0;

/// One number on a spring: where it is heading, and the segment it is on since the last
/// retarget. Time is in seconds on any clock you like, as long as it is the same one for
/// every call.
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
    /// A spring resting at `value`.
    pub fn at_rest(value: f64) -> Self {
        Self { target: value, d0: 0.0, v0: 0.0, start: 0.0, params: SpringParams::default() }
    }

    /// Where it is heading.
    pub fn target(&self) -> f64 {
        self.target
    }

    /// A spring at `value` with `velocity` at time `start`, heading for `target`.
    pub(crate) fn moving(params: SpringParams, start: f64, target: f64, value: f64, velocity: f64) -> Self {
        Self { target, d0: value - target, v0: velocity, start, params }
    }

    /// The parameters of the current segment.
    pub fn params(&self) -> SpringParams {
        self.params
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

    /// The value at time `now`.
    pub fn value(&self, now: f64) -> f64 {
        self.target + self.state(now).0
    }

    /// The velocity at time `now`, in units per second.
    pub fn velocity(&self, now: f64) -> f64 {
        self.state(now).1
    }

    /// Head for `new_target` from wherever the spring is at `now`, keeping its speed.
    /// The new segment uses `params`. Returns whether the target changed (the same target
    /// again changes nothing, not even the parameters).
    pub fn retarget(&mut self, params: SpringParams, now: f64, new_target: f64) -> bool {
        if new_target == self.target {
            return false;
        }
        let (d, v) = self.state(now);
        let current = self.target + d;
        *self = Self { target: new_target, d0: current - new_target, v0: v, start: now, params };
        true
    }

    /// Whether the spring is within [`DEFAULT_PRECISION`] of its target and slower than
    /// 50 times that per second at `now`.
    pub fn is_settled(&self, now: f64) -> bool {
        self.is_settled_within(now, DEFAULT_PRECISION)
    }

    /// Whether the spring is within `precision` of its target and slower than 50 ×
    /// `precision` per second at `now`.
    pub fn is_settled_within(&self, now: f64, precision: f64) -> bool {
        let (d, v) = self.state(now);
        d.abs() < precision && v.abs() < precision * VELOCITY_PER_PRECISION
    }

    /// Jump to the target and stop.
    pub fn snap(&mut self) {
        *self = Self::at_rest(self.target);
    }
}

/// A value a spring can animate: a fixed number of `f64` channels, each sprung on its
/// own.
///
/// Channels are in units where [`PRECISION`](Self::PRECISION) is the smallest change
/// that matters, because a value counts as settled when every channel is within the
/// precision of its target. The pixel types use pixels with a precision of 0.1 (like the
/// container); [`gdk::RGBA`] uses its 0–1 channels with a precision of 0.001;
/// [`ChildTransform`] scales its angles, scales and pivot internally.
///
/// Implement it for an app's own types:
///
/// ```
/// use gtk_smth::spring::Animatable;
///
/// #[derive(Clone, Copy, Debug, PartialEq)]
/// struct Camera { x: f64, y: f64, zoom: f64 }
///
/// impl Animatable for Camera {
///     const CHANNELS: usize = 3;
///     fn channel(&self, index: usize) -> f64 {
///         // zoom in thousandths, so the default precision (0.1) is 0.0001 of zoom
///         [self.x, self.y, self.zoom * 1000.0][index]
///     }
///     fn from_channels(c: &[f64]) -> Self {
///         Camera { x: c[0], y: c[1], zoom: c[2] / 1000.0 }
///     }
/// }
/// ```
pub trait Animatable: Clone + 'static {
    /// How many channels.
    const CHANNELS: usize;
    /// The default precision of [`SpringValue`]s of this type (see the trait docs).
    const PRECISION: f64 = DEFAULT_PRECISION;
    /// Channel `index` (below [`CHANNELS`](Self::CHANNELS)).
    fn channel(&self, index: usize) -> f64;
    /// The value made of these channels (`channels.len() == CHANNELS`).
    fn from_channels(channels: &[f64]) -> Self;
}

impl Animatable for f64 {
    const CHANNELS: usize = 1;
    fn channel(&self, _: usize) -> f64 {
        *self
    }
    fn from_channels(c: &[f64]) -> Self {
        c[0]
    }
}

impl Animatable for f32 {
    const CHANNELS: usize = 1;
    fn channel(&self, _: usize) -> f64 {
        *self as f64
    }
    fn from_channels(c: &[f64]) -> Self {
        c[0] as f32
    }
}

impl Animatable for (f64, f64) {
    const CHANNELS: usize = 2;
    fn channel(&self, index: usize) -> f64 {
        [self.0, self.1][index]
    }
    fn from_channels(c: &[f64]) -> Self {
        (c[0], c[1])
    }
}

impl<const N: usize> Animatable for [f64; N] {
    const CHANNELS: usize = N;
    fn channel(&self, index: usize) -> f64 {
        self[index]
    }
    fn from_channels(c: &[f64]) -> Self {
        std::array::from_fn(|i| c[i])
    }
}

impl Animatable for graphene::Point {
    const CHANNELS: usize = 2;
    fn channel(&self, index: usize) -> f64 {
        [self.x(), self.y()][index] as f64
    }
    fn from_channels(c: &[f64]) -> Self {
        graphene::Point::new(c[0] as f32, c[1] as f32)
    }
}

impl Animatable for graphene::Size {
    const CHANNELS: usize = 2;
    fn channel(&self, index: usize) -> f64 {
        [self.width(), self.height()][index] as f64
    }
    fn from_channels(c: &[f64]) -> Self {
        graphene::Size::new(c[0] as f32, c[1] as f32)
    }
}

impl Animatable for graphene::Rect {
    const CHANNELS: usize = 4;
    fn channel(&self, index: usize) -> f64 {
        [self.x(), self.y(), self.width(), self.height()][index] as f64
    }
    fn from_channels(c: &[f64]) -> Self {
        graphene::Rect::new(c[0] as f32, c[1] as f32, c[2] as f32, c[3] as f32)
    }
}

impl Animatable for Rect {
    const CHANNELS: usize = 4;
    fn channel(&self, index: usize) -> f64 {
        [self.x, self.y, self.w, self.h][index]
    }
    fn from_channels(c: &[f64]) -> Self {
        Rect::new(c[0], c[1], c[2], c[3])
    }
}

impl Animatable for gdk::RGBA {
    const CHANNELS: usize = 4;
    const PRECISION: f64 = 0.001;
    fn channel(&self, index: usize) -> f64 {
        [self.red(), self.green(), self.blue(), self.alpha()][index] as f64
    }
    fn from_channels(c: &[f64]) -> Self {
        let f = |v: f64| v.clamp(0.0, 1.0) as f32;
        gdk::RGBA::new(f(c[0]), f(c[1]), f(c[2]), f(c[3]))
    }
}

/// Units per channel of `ChildTransform` (pixels; degrees ×10; scale and pivot ×1000).
const TRANSFORM_UNITS: [f64; 12] = [1.0, 1.0, 10.0, 1000.0, 1000.0, 10.0, 10.0, 10.0, 10.0, 1.0, 1000.0, 1000.0];

impl Animatable for ChildTransform {
    const CHANNELS: usize = 12;
    fn channel(&self, index: usize) -> f64 {
        let t = self;
        let raw = [
            t.translate_x,
            t.translate_y,
            t.rotation,
            t.scale_x,
            t.scale_y,
            t.skew_x,
            t.skew_y,
            t.rotation_x,
            t.rotation_y,
            t.perspective,
            t.origin_x,
            t.origin_y,
        ];
        raw[index] * TRANSFORM_UNITS[index]
    }
    fn from_channels(c: &[f64]) -> Self {
        let v = |i: usize| c[i] / TRANSFORM_UNITS[i];
        ChildTransform {
            translate_x: v(0),
            translate_y: v(1),
            rotation: v(2),
            scale_x: v(3),
            scale_y: v(4),
            skew_x: v(5),
            skew_y: v(6),
            rotation_x: v(7),
            rotation_y: v(8),
            perspective: v(9).max(0.0),
            origin_x: v(10),
            origin_y: v(11),
        }
    }
}

/// A value on springs, stepped by time you pass in (seconds, on one clock of your
/// choice). Every channel of the value has its own [`Spring`], all with the same
/// parameters.
///
/// For a custom-drawn canvas that animates many values from one frame clock callback:
/// keep the clock (say, the frame time in seconds), call
/// [`animate_to`](Self::animate_to) with it when a target changes, and draw
/// [`value`](Self::value) at each frame's time.
#[derive(Clone, Debug)]
pub struct SpringValue<T: Animatable> {
    springs: Vec<Spring>,
    params: SpringParams,
    precision: f64,
    _value: PhantomData<T>,
}

impl<T: Animatable> SpringValue<T> {
    /// A value resting at `value`, with the default spring ([`SpringParams::default`])
    /// and the type's precision.
    pub fn new(value: T) -> Self {
        Self {
            springs: (0..T::CHANNELS).map(|i| Spring::at_rest(value.channel(i))).collect(),
            params: SpringParams::default(),
            precision: T::PRECISION,
            _value: PhantomData,
        }
    }

    /// With this spring for the next retargets.
    pub fn with_params(mut self, params: impl Into<SpringParams>) -> Self {
        self.params = params.into();
        self
    }

    /// With this precision (see [`Animatable`]).
    pub fn with_precision(mut self, precision: f64) -> Self {
        self.precision = precision;
        self
    }

    /// The spring for the next retargets; a running animation keeps its own until then.
    pub fn set_params(&mut self, params: impl Into<SpringParams>) {
        self.params = params.into();
    }

    /// The spring for the next retargets.
    pub fn params(&self) -> SpringParams {
        self.params
    }

    /// The distance from the target, in channel units, below which the value counts as
    /// settled.
    pub fn set_precision(&mut self, precision: f64) {
        self.precision = precision;
    }

    /// See [`set_precision`](Self::set_precision).
    pub fn precision(&self) -> f64 {
        self.precision
    }

    /// The value at time `now`.
    pub fn value(&self, now: f64) -> T {
        let c: Vec<f64> = self.springs.iter().map(|s| s.value(now)).collect();
        T::from_channels(&c)
    }

    /// The velocity of each channel at time `now` (channel units per second), as a `T`.
    pub fn velocity(&self, now: f64) -> T {
        let c: Vec<f64> = self.springs.iter().map(|s| s.velocity(now)).collect();
        T::from_channels(&c)
    }

    /// Where it is heading.
    pub fn target(&self) -> T {
        let c: Vec<f64> = self.springs.iter().map(Spring::target).collect();
        T::from_channels(&c)
    }

    /// Head for `target` from wherever the value is at `now`, keeping its velocity.
    /// Returns whether any channel's target changed.
    pub fn animate_to(&mut self, now: f64, target: T) -> bool {
        let params = self.params;
        let mut changed = false;
        for (i, spring) in self.springs.iter_mut().enumerate() {
            changed |= spring.retarget(params, now, target.channel(i));
        }
        changed
    }

    /// Rest at `value` at once, without animating.
    pub fn jump_to(&mut self, value: T) {
        for (i, spring) in self.springs.iter_mut().enumerate() {
            *spring = Spring::at_rest(value.channel(i));
        }
    }

    /// Jump to the target and stop.
    pub fn finish(&mut self) {
        self.springs.iter_mut().for_each(Spring::snap);
    }

    /// Whether every channel is within the precision of its target, and slow, at `now`.
    pub fn is_settled(&self, now: f64) -> bool {
        self.springs.iter().all(|s| s.is_settled_within(now, self.precision))
    }
}

/// Identifies a callback connected to a [`SpringAnimation`], to disconnect it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HandlerId(u64);

type Callback<T> = Rc<dyn Fn(&T)>;
type Handlers<T> = RefCell<Vec<(u64, Callback<T>)>>;

struct Inner<T: Animatable> {
    widget: glib::WeakRef<gtk::Widget>,
    spring: RefCell<SpringValue<T>>,
    /// The animation clock (seconds), advanced by frame time on each tick.
    now: Cell<f64>,
    last_frame: Cell<Option<i64>>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    time_scale: Cell<f64>,
    follow_motion: Cell<bool>,
    current: RefCell<T>,
    next_id: Cell<u64>,
    changed: Handlers<T>,
    settled: Handlers<T>,
}

impl<T: Animatable> Drop for Inner<T> {
    fn drop(&mut self) {
        if let Some(tick) = self.tick.take()
            && self.widget.upgrade().is_some()
        {
            tick.remove();
        }
    }
}

/// A value on springs, driven by a widget's frame clock.
///
/// [`animate_to`](Self::animate_to) starts or retargets the animation; on every frame
/// the value moves and the [`connect_value_changed`](Self::connect_value_changed)
/// callbacks run (queue a redraw there), and when it arrives the
/// [`connect_settled`](Self::connect_settled) ones. A retarget mid-flight keeps the
/// current position and velocity.
///
/// It follows [`motion::level`]: unless the level is [`MotionLevel::Full`] (and while
/// the widget isn't mapped, so its frame clock doesn't run), `animate_to` jumps straight
/// to the target, still calling both callbacks. [`set_follow_motion`](Self::set_follow_motion)
/// turns that off for animations that are not motion, such as a progress value.
///
/// It is a cheap handle (`Clone` shares the animation); the animation stops when the
/// last handle is dropped. Callbacks get the new value and must not hold a handle to the
/// same animation strongly if that would keep it alive forever (use a weak reference or
/// [`glib::clone!`] with `#[weak]` for widgets).
pub struct SpringAnimation<T: Animatable>(Rc<Inner<T>>);

impl<T: Animatable> Clone for SpringAnimation<T> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Animatable + std::fmt::Debug> std::fmt::Debug for SpringAnimation<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SpringAnimation")
            .field("value", &*self.0.current.borrow())
            .field("target", &self.target())
            .field("animating", &self.is_animating())
            .finish()
    }
}

impl<T: Animatable> SpringAnimation<T> {
    /// An animation on `widget`'s frame clock, resting at `value`, with the default spring
    /// and the type's precision.
    pub fn new(widget: &impl IsA<gtk::Widget>, value: T) -> Self {
        Self(Rc::new(Inner {
            widget: widget.as_ref().downgrade(),
            spring: RefCell::new(SpringValue::new(value.clone())),
            now: Cell::new(0.0),
            last_frame: Cell::new(None),
            tick: RefCell::new(None),
            time_scale: Cell::new(1.0),
            follow_motion: Cell::new(true),
            current: RefCell::new(value),
            next_id: Cell::new(0),
            changed: RefCell::new(Vec::new()),
            settled: RefCell::new(Vec::new()),
        }))
    }

    /// The widget whose frame clock drives it, while it exists.
    pub fn widget(&self) -> Option<gtk::Widget> {
        self.0.widget.upgrade()
    }

    /// The spring for the next retargets.
    pub fn set_params(&self, params: impl Into<SpringParams>) {
        self.0.spring.borrow_mut().set_params(params);
    }

    /// The spring for the next retargets.
    pub fn params(&self) -> SpringParams {
        self.0.spring.borrow().params()
    }

    /// See [`SpringValue::set_precision`].
    pub fn set_precision(&self, precision: f64) {
        self.0.spring.borrow_mut().set_precision(precision);
    }

    /// See [`SpringValue::set_precision`].
    pub fn precision(&self) -> f64 {
        self.0.spring.borrow().precision()
    }

    /// Speed of the clock: 1 is real time, 0.2 slow motion.
    pub fn set_time_scale(&self, scale: f64) {
        self.0.time_scale.set(scale.max(0.0));
    }

    /// See [`set_time_scale`](Self::set_time_scale).
    pub fn time_scale(&self) -> f64 {
        self.0.time_scale.get()
    }

    /// Whether [`animate_to`](Self::animate_to) jumps when [`motion::level`] isn't
    /// [`MotionLevel::Full`] (default true).
    pub fn set_follow_motion(&self, follow: bool) {
        self.0.follow_motion.set(follow);
    }

    /// See [`set_follow_motion`](Self::set_follow_motion).
    pub fn follows_motion(&self) -> bool {
        self.0.follow_motion.get()
    }

    /// The value as of the last frame.
    pub fn value(&self) -> T {
        self.0.current.borrow().clone()
    }

    /// The velocity of each channel as of the last frame (channel units per second).
    pub fn velocity(&self) -> T {
        self.0.spring.borrow().velocity(self.0.now.get())
    }

    /// Where it is heading.
    pub fn target(&self) -> T {
        self.0.spring.borrow().target()
    }

    /// Whether it is moving.
    pub fn is_animating(&self) -> bool {
        self.0.tick.borrow().is_some()
    }

    /// Head for `target`, from where the value is now and keeping its speed.
    pub fn animate_to(&self, target: T) {
        let inner = &self.0;
        let widget = inner.widget.upgrade();
        let animate = widget
            .as_ref()
            .is_some_and(|w| w.is_mapped() && (!inner.follow_motion.get() || motion::level(w) == MotionLevel::Full));
        if !animate {
            self.jump_to(target);
            return;
        }
        let changed = inner.spring.borrow_mut().animate_to(inner.now.get(), target);
        if changed && inner.tick.borrow().is_none() {
            inner.last_frame.set(None);
            let weak: Weak<Inner<T>> = Rc::downgrade(inner);
            let id = widget.expect("checked above").add_tick_callback(move |_, clock| match weak.upgrade() {
                Some(inner) => Self(inner).on_tick(clock),
                None => glib::ControlFlow::Break,
            });
            inner.tick.replace(Some(id));
        }
    }

    /// Rest at `value` at once (stopping any animation), calling the value-changed and
    /// settled callbacks.
    pub fn jump_to(&self, value: T) {
        if let Some(tick) = self.0.tick.take() {
            tick.remove();
        }
        self.0.spring.borrow_mut().jump_to(value.clone());
        self.0.current.replace(value.clone());
        self.emit(&self.0.changed, &value);
        self.emit(&self.0.settled, &value);
    }

    /// Calls `f` with the new value on every frame while it moves, and on a jump.
    pub fn connect_value_changed<F: Fn(&T) + 'static>(&self, f: F) -> HandlerId {
        self.connect(&self.0.changed, Rc::new(f))
    }

    /// Calls `f` with the target when the value arrives there (or jumps).
    pub fn connect_settled<F: Fn(&T) + 'static>(&self, f: F) -> HandlerId {
        self.connect(&self.0.settled, Rc::new(f))
    }

    /// Disconnects a callback.
    pub fn disconnect(&self, id: HandlerId) {
        self.0.changed.borrow_mut().retain(|(n, _)| *n != id.0);
        self.0.settled.borrow_mut().retain(|(n, _)| *n != id.0);
    }

    fn connect(&self, list: &Handlers<T>, f: Callback<T>) -> HandlerId {
        let id = self.0.next_id.get();
        self.0.next_id.set(id + 1);
        list.borrow_mut().push((id, f));
        HandlerId(id)
    }

    fn emit(&self, list: &Handlers<T>, value: &T) {
        // A copy, so a callback can connect, disconnect or retarget.
        let handlers: Vec<Callback<T>> = list.borrow().iter().map(|(_, f)| f.clone()).collect();
        for f in handlers {
            f(value);
        }
    }

    fn on_tick(&self, clock: &gdk::FrameClock) -> glib::ControlFlow {
        let inner = &self.0;
        // Time starts with the first frame, as in the container: a slow frame before
        // it doesn't make the value jump.
        let frame_time = clock.frame_time();
        if let Some(last) = inner.last_frame.get() {
            let dt = (frame_time - last).max(0) as f64 / 1e6;
            inner.now.set(inner.now.get() + dt * inner.time_scale.get());
        }
        inner.last_frame.set(Some(frame_time));
        let now = inner.now.get();
        let settled = inner.spring.borrow().is_settled(now);
        if settled {
            inner.spring.borrow_mut().finish();
        }
        let value = inner.spring.borrow().value(now);
        inner.current.replace(value.clone());
        if settled {
            inner.tick.take();
            inner.last_frame.set(None);
        }
        self.emit(&inner.changed, &value);
        if settled {
            self.emit(&inner.settled, &value);
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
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

    #[test]
    fn spring_value_retarget_keeps_position_and_velocity_in_every_channel() {
        for p in all_params() {
            let mut v = SpringValue::new(Rect::new(0.0, 0.0, 10.0, 10.0)).with_params(p);
            assert!(v.animate_to(0.0, Rect::new(100.0, -40.0, 50.0, 20.0)));
            let t = 0.07;
            let (before, speed) = (v.value(t), v.velocity(t));
            assert!(v.animate_to(t, Rect::new(-30.0, 60.0, 5.0, 80.0)));
            let (after, speed_after) = (v.value(t), v.velocity(t));
            for i in 0..4 {
                assert!((before.channel(i) - after.channel(i)).abs() < 1e-9);
                assert!((speed.channel(i) - speed_after.channel(i)).abs() < 1e-9);
            }
            assert!(!v.is_settled(t));
            assert!(v.is_settled(t + 4.0));
            assert_eq!(v.target(), Rect::new(-30.0, 60.0, 5.0, 80.0));
            assert!(!v.animate_to(t, v.target()), "the same target changes nothing");
        }
    }

    #[test]
    fn spring_value_moves_like_the_containers_springs() {
        // The container keeps one `Spring` per channel and retargets each with its
        // parameters at its clock's time; a SpringValue of a Rect does the same.
        let p = crate::motion::Preset::Layout.params();
        let mut container = [Spring::at_rest(0.0), Spring::at_rest(0.0), Spring::at_rest(0.0), Spring::at_rest(0.0)];
        let mut value = SpringValue::new(Rect::default()).with_params(p);
        let steps = [(0.0, Rect::new(100.0, 50.0, 80.0, 60.0)), (0.12, Rect::new(10.0, 200.0, 120.0, 40.0)), (0.3, Rect::new(300.0, 0.0, 80.0, 80.0))];
        for (now, target) in steps {
            for (i, s) in container.iter_mut().enumerate() {
                s.retarget(p, now, target.channel(i));
            }
            value.animate_to(now, target);
            for k in 0..60 {
                let t = now + k as f64 / 240.0;
                let got = value.value(t);
                for (i, s) in container.iter().enumerate() {
                    assert_eq!(got.channel(i), s.value(t));
                }
            }
        }
        let settled = |t: f64| container.iter().all(|s| s.is_settled(t));
        for k in 0..400 {
            let t = 0.3 + k as f64 / 100.0;
            assert_eq!(value.is_settled(t), settled(t));
        }
    }

    #[test]
    fn precision_decides_when_it_settles() {
        let coarse = SpringValue::new(1.0_f64).with_precision(0.1);
        let fine = SpringValue::new(1.0_f64).with_precision(0.0005);
        let (mut coarse, mut fine) = (coarse, fine);
        coarse.animate_to(0.0, 2.0);
        fine.animate_to(0.0, 2.0);
        let first = |v: &SpringValue<f64>| (0..1000).map(|ms| ms as f64 / 1000.0).find(|&t| v.is_settled(t)).unwrap();
        assert!(first(&coarse) < first(&fine));
        // Settled means close: within the precision.
        let t = first(&fine);
        assert!((fine.value(t) - 2.0).abs() < 0.0005);
    }

    #[test]
    fn channels_round_trip() {
        let t = ChildTransform { translate_x: 3.0, rotation: 12.5, scale_x: 1.25, origin_y: 0.2, perspective: 400.0, ..ChildTransform::IDENTITY };
        let c: Vec<f64> = (0..ChildTransform::CHANNELS).map(|i| t.channel(i)).collect();
        let back = ChildTransform::from_channels(&c);
        assert!((back.scale_x - 1.25).abs() < 1e-12 && (back.rotation - 12.5).abs() < 1e-12 && (back.origin_y - 0.2).abs() < 1e-12);
        let rgba = gdk::RGBA::new(0.25, 0.5, 0.75, 1.0);
        let c: Vec<f64> = (0..4).map(|i| rgba.channel(i)).collect();
        assert_eq!(gdk::RGBA::from_channels(&c), rgba);
        let p = graphene::Point::new(3.0, -4.0);
        assert_eq!(graphene::Point::from_channels(&[p.channel(0), p.channel(1)]), p);
        assert_eq!(<[f64; 3]>::from_channels(&[1.0, 2.0, 3.0]), [1.0, 2.0, 3.0]);
    }

    #[test]
    fn jump_and_finish() {
        let mut v = SpringValue::new((0.0, 0.0));
        v.animate_to(0.0, (10.0, 20.0));
        v.finish();
        assert_eq!(v.value(0.01), (10.0, 20.0));
        assert!(v.is_settled(0.0));
        v.jump_to((5.0, 5.0));
        assert_eq!(v.value(1.0), (5.0, 5.0));
        assert_eq!(v.target(), (5.0, 5.0));
    }
}
