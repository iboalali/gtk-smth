//! What `SpringAnimation` and `TimedAnimation` share: a value stepped by an
//! [`AnimationClock`] on a widget's frame clock, with callbacks, following
//! `motion::level`.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk::{gdk, glib, prelude::*};

use crate::motion::{self, AnimationClock, MotionKind};
use crate::spring::Animatable;

/// A value that moves by time: [`SpringValue`](crate::spring::SpringValue) or
/// [`TimedValue`](crate::timed::TimedValue).
pub(crate) trait Stepper<T>: 'static {
    fn value(&self, now: f64) -> T;
    fn velocity(&self, now: f64) -> T;
    fn target(&self) -> T;
    fn animate_to(&mut self, now: f64, target: T) -> bool;
    fn jump_to(&mut self, value: T);
    fn finish(&mut self);
    fn is_settled(&self, now: f64) -> bool;
}

#[cfg(feature = "introspect")]
thread_local! {
    /// The widgets of the drivers ticking now, by driver (feature `introspect`).
    static TICKING: RefCell<std::collections::HashMap<usize, glib::WeakRef<gtk::Widget>>> = RefCell::default();
}

/// The widgets whose frame clocks drive a spring or a timed curve now, once per driver
/// (feature `introspect`).
#[cfg(feature = "introspect")]
pub(crate) fn ticking() -> Vec<gtk::Widget> {
    TICKING.with_borrow(|t| t.values().filter_map(|w| w.upgrade()).collect())
}

/// Note that the driver at `id` ticks on `widget` now, or not any more (`None`).
#[cfg(feature = "introspect")]
fn note_ticking(id: usize, widget: Option<&gtk::Widget>) {
    // (Not while the thread's locals are torn down at exit.)
    let _ = TICKING.try_with(|t| match widget {
        Some(w) => {
            t.borrow_mut().insert(id, w.downgrade());
        }
        None => {
            t.borrow_mut().remove(&id);
        }
    });
}

#[cfg(not(feature = "introspect"))]
fn note_ticking(_: usize, _: Option<&gtk::Widget>) {}

/// Identifies a callback connected to a [`SpringAnimation`](crate::spring::SpringAnimation)
/// or a [`TimedAnimation`](crate::timed::TimedAnimation), to disconnect it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct HandlerId(u64);

type Callback<T> = Rc<dyn Fn(&T)>;
type Handlers<T> = RefCell<Vec<(u64, Callback<T>)>>;

pub(crate) struct Inner<T: Animatable, S: Stepper<T>> {
    widget: glib::WeakRef<gtk::Widget>,
    stepper: RefCell<S>,
    clock: RefCell<AnimationClock>,
    tick: RefCell<Option<gtk::TickCallbackId>>,
    /// While it ticks: the widget's `unmap`, which ends it where it is going.
    unmap: RefCell<Option<glib::SignalHandlerId>>,
    follow_motion: Cell<bool>,
    kind: Cell<MotionKind>,
    current: RefCell<T>,
    next_id: Cell<u64>,
    changed: Handlers<T>,
    settled: Handlers<T>,
}

impl<T: Animatable, S: Stepper<T>> Drop for Inner<T, S> {
    fn drop(&mut self) {
        if let Some(tick) = self.tick.take() {
            note_ticking(self as *const Self as usize, None);
            if let Some(widget) = self.widget.upgrade() {
                tick.remove();
                if let Some(unmap) = self.unmap.take() {
                    widget.disconnect(unmap);
                }
            }
        }
    }
}

/// The shared animation behind the public handle types.
pub(crate) struct Driver<T: Animatable, S: Stepper<T>>(Rc<Inner<T, S>>);

impl<T: Animatable, S: Stepper<T>> Clone for Driver<T, S> {
    fn clone(&self) -> Self {
        Self(self.0.clone())
    }
}

impl<T: Animatable, S: Stepper<T>> Driver<T, S> {
    pub(crate) fn new(widget: &gtk::Widget, value: T, stepper: S) -> Self {
        Self(Rc::new(Inner {
            widget: widget.downgrade(),
            stepper: RefCell::new(stepper),
            clock: RefCell::new(AnimationClock::new()),
            tick: RefCell::new(None),
            unmap: RefCell::new(None),
            follow_motion: Cell::new(true),
            kind: Cell::new(MotionKind::Movement),
            current: RefCell::new(value),
            next_id: Cell::new(0),
            changed: RefCell::new(Vec::new()),
            settled: RefCell::new(Vec::new()),
        }))
    }

    pub(crate) fn with_stepper<R>(&self, f: impl FnOnce(&mut S) -> R) -> R {
        f(&mut self.0.stepper.borrow_mut())
    }

    pub(crate) fn widget(&self) -> Option<gtk::Widget> {
        self.0.widget.upgrade()
    }

    pub(crate) fn set_time_scale(&self, scale: f64) {
        self.0.clock.borrow_mut().set_time_scale(scale);
    }

    pub(crate) fn time_scale(&self) -> f64 {
        self.0.clock.borrow().time_scale()
    }

    pub(crate) fn set_follow_motion(&self, follow: bool) {
        self.0.follow_motion.set(follow);
    }

    pub(crate) fn follows_motion(&self) -> bool {
        self.0.follow_motion.get()
    }

    pub(crate) fn set_kind(&self, kind: MotionKind) {
        self.0.kind.set(kind);
    }

    pub(crate) fn kind(&self) -> MotionKind {
        self.0.kind.get()
    }

    pub(crate) fn value(&self) -> T {
        self.0.current.borrow().clone()
    }

    pub(crate) fn velocity(&self) -> T {
        self.0.stepper.borrow().velocity(self.0.clock.borrow().now())
    }

    pub(crate) fn target(&self) -> T {
        self.0.stepper.borrow().target()
    }

    pub(crate) fn is_animating(&self) -> bool {
        self.0.tick.borrow().is_some()
    }

    pub(crate) fn animate_to(&self, target: T) {
        let inner = &self.0;
        let widget = inner.widget.upgrade();
        let animate = widget
            .as_ref()
            .is_some_and(|w| w.is_mapped() && (!inner.follow_motion.get() || inner.kind.get().animates_at(motion::level(w))));
        if !animate {
            self.jump_to(target);
            return;
        }
        let now = inner.clock.borrow().now();
        let changed = inner.stepper.borrow_mut().animate_to(now, target);
        if !changed {
            return;
        }
        // The frame that first shows this may be slow; it must not count.
        inner.clock.borrow_mut().started();
        if inner.tick.borrow().is_none() {
            inner.clock.borrow_mut().stopped();
            let weak: Weak<Inner<T, S>> = Rc::downgrade(inner);
            let widget = widget.expect("checked above");
            let id = widget.add_tick_callback(move |_, clock| match weak.upgrade() {
                Some(inner) => Driver(inner).on_tick(clock),
                None => glib::ControlFlow::Break,
            });
            inner.tick.replace(Some(id));
            // Unmapped (taken out of the window, hidden), it ends where it is going and
            // says it settled, as `AdwAnimation` skips to its end: its tick would never
            // run again.
            let weak: Weak<Inner<T, S>> = Rc::downgrade(inner);
            let unmap = widget.connect_unmap(move |_| {
                if let Some(inner) = weak.upgrade() {
                    let driver = Driver(inner);
                    driver.jump_to(driver.target());
                }
            });
            inner.unmap.replace(Some(unmap));
            #[cfg(feature = "introspect")]
            note_ticking(Rc::as_ptr(inner) as usize, inner.widget.upgrade().as_ref());
        }
    }

    pub(crate) fn jump_to(&self, value: T) {
        if let Some(tick) = self.0.tick.take() {
            note_ticking(Rc::as_ptr(&self.0) as usize, None);
            tick.remove();
            self.stop_watching();
        }
        self.0.clock.borrow_mut().stopped();
        self.0.stepper.borrow_mut().jump_to(value.clone());
        self.0.current.replace(value.clone());
        self.emit(&self.0.changed, &value);
        self.emit(&self.0.settled, &value);
    }

    pub(crate) fn connect_value_changed(&self, f: Callback<T>) -> HandlerId {
        self.connect(&self.0.changed, f)
    }

    pub(crate) fn connect_settled(&self, f: Callback<T>) -> HandlerId {
        self.connect(&self.0.settled, f)
    }

    pub(crate) fn disconnect(&self, id: HandlerId) {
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

    /// No more watching the widget's `unmap` (the tick ended).
    fn stop_watching(&self) {
        if let Some(unmap) = self.0.unmap.take()
            && let Some(widget) = self.0.widget.upgrade()
        {
            widget.disconnect(unmap);
        }
    }

    fn on_tick(&self, frame_clock: &gdk::FrameClock) -> glib::ControlFlow {
        let inner = &self.0;
        let now = inner.clock.borrow_mut().tick(frame_clock);
        let settled = inner.stepper.borrow().is_settled(now);
        if settled {
            inner.stepper.borrow_mut().finish();
        }
        let value = inner.stepper.borrow().value(now);
        inner.current.replace(value.clone());
        if settled {
            inner.tick.take();
            note_ticking(Rc::as_ptr(inner) as usize, None);
            inner.clock.borrow_mut().stopped();
            self.stop_watching();
        }
        self.emit(&inner.changed, &value);
        if settled {
            self.emit(&inner.settled, &value);
            return glib::ControlFlow::Break;
        }
        glib::ControlFlow::Continue
    }
}

/// A public animation handle around a [`Driver`], with the methods both kinds share.
macro_rules! animation_type {
    ($(#[$doc:meta])* $name:ident, $stepper:ident, $label:literal) => {
        $(#[$doc])*
        pub struct $name<T: Animatable>(crate::driver::Driver<T, $stepper<T>>);

        impl<T: Animatable> Clone for $name<T> {
            fn clone(&self) -> Self {
                Self(self.0.clone())
            }
        }

        impl<T: Animatable + std::fmt::Debug> std::fmt::Debug for $name<T> {
            fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.debug_struct($label)
                    .field("value", &self.value())
                    .field("target", &self.target())
                    .field("animating", &self.is_animating())
                    .finish()
            }
        }

        impl<T: Animatable> $name<T> {
            /// An animation on `widget`'s frame clock, resting at `value`, with the default
            /// parameters.
            pub fn new(widget: &impl IsA<gtk::Widget>, value: T) -> Self {
                Self(crate::driver::Driver::new(widget.as_ref(), value.clone(), $stepper::new(value)))
            }

            /// The widget whose frame clock drives it, while it exists.
            pub fn widget(&self) -> Option<gtk::Widget> {
                self.0.widget()
            }

            /// Speed of the clock: 1 is real time, 0.2 slow motion.
            pub fn set_time_scale(&self, scale: f64) {
                self.0.set_time_scale(scale);
            }

            /// See [`set_time_scale`](Self::set_time_scale).
            pub fn time_scale(&self) -> f64 {
                self.0.time_scale()
            }

            /// Whether [`animate_to`](Self::animate_to) follows
            /// [`motion::level`](crate::motion::level) (default true). Off, it always
            /// animates while the widget is mapped, for values that aren't motion at all,
            /// such as a progress value.
            pub fn set_follow_motion(&self, follow: bool) {
                self.0.set_follow_motion(follow);
            }

            /// See [`set_follow_motion`](Self::set_follow_motion).
            pub fn follows_motion(&self) -> bool {
                self.0.follows_motion()
            }

            /// What the animation is, for [`motion::level`](crate::motion::level): a
            /// movement (the default) runs only at full motion, an effect (opacity, colour)
            /// also at reduced motion. Both jump with animations off.
            pub fn set_kind(&self, kind: crate::motion::MotionKind) {
                self.0.set_kind(kind);
            }

            /// See [`set_kind`](Self::set_kind).
            pub fn kind(&self) -> crate::motion::MotionKind {
                self.0.kind()
            }

            /// The value as of the last frame.
            pub fn value(&self) -> T {
                self.0.value()
            }

            /// The velocity of each channel as of the last frame (channel units per
            /// second).
            pub fn velocity(&self) -> T {
                self.0.velocity()
            }

            /// Where it is heading.
            pub fn target(&self) -> T {
                self.0.target()
            }

            /// Whether it is moving.
            pub fn is_animating(&self) -> bool {
                self.0.is_animating()
            }

            /// Head for `target` from where the value is now, without a jump in position
            /// or speed.
            pub fn animate_to(&self, target: T) {
                self.0.animate_to(target);
            }

            /// Rest at `value` at once (stopping any animation), calling the value-changed
            /// and settled callbacks.
            pub fn jump_to(&self, value: T) {
                self.0.jump_to(value);
            }

            /// Calls `f` with the new value on every frame while it moves, and on a jump.
            pub fn connect_value_changed<F: Fn(&T) + 'static>(&self, f: F) -> crate::driver::HandlerId {
                self.0.connect_value_changed(std::rc::Rc::new(f))
            }

            /// Calls `f` with the target when the value arrives there (or jumps).
            pub fn connect_settled<F: Fn(&T) + 'static>(&self, f: F) -> crate::driver::HandlerId {
                self.0.connect_settled(std::rc::Rc::new(f))
            }

            /// Disconnects a callback.
            pub fn disconnect(&self, id: crate::driver::HandlerId) {
                self.0.disconnect(id);
            }
        }
    };
}

pub(crate) use animation_type;
