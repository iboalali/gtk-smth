//! Shared element transitions: the registry of [`SharedElement`]s under a
//! [`TransitionLayer`], [`SharedTransition`] and the flights it runs.
//!
//! **One frame.** Everything is measured in the layer's snapshot, which runs after
//! layout in the same frame, so every bound read there is this frame's (a tick callback
//! runs before layout, and `compute_bounds` on a widget that isn't allocated yet is
//! silently 0×0 or where it was). The layer's snapshot does three things in order:
//!
//! 1. [`frame`]: resolve transitions that began since the last frame (pair each key's
//!    source with its target, now that the new screen is laid out), measure both ends of
//!    every flight, work out where each is drawn, and tell elements that start or stop
//!    flying to draw nothing in place. That queues a draw on them from inside the
//!    snapshot, which is what makes them draw (or not) in this same frame: GTK marks the
//!    widgets up to the layer for a new render node, and the layer snapshots its content
//!    next.
//! 2. The content.
//! 3. [`draw`]: the flights, above the content: each element's content is recorded from
//!    its own widget (its render node as GTK keeps it; nothing is drawn twice) and drawn
//!    in the flight's box.
//!
//! **Where a flight is drawn.** `box = lerp(source, target, progress) + carry`. The
//! source and target boxes are measured every frame while their elements are there (a
//! target still sliding in, a list scrolling); the progress comes from the transition
//! (its own curve, or the app seeking); the carry is what makes
//! interruptions continuous: a flight that takes over a key from another starts with the
//! difference between where the element was drawn and where the new flight would draw
//! it, and with its speed, and springs that difference away on the transition's curve.
//! With the same spring as the progress that is exactly a spring from the drawn box to
//! the target with the old velocity.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::sync::OnceLock;

use glib::subclass::Signal;
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::channel::Channel;
use crate::flight::BoxChannels;
use crate::layout_manager::Rect;
use crate::motion::{self, AnimationClock, Curve, MotionLevel, Preset};
use crate::shared_element::{ResizeSpec, SharedElement, SharedKey, SharedResize};
use crate::transition_layer::TransitionLayer;

/// Progress runs in hundredths on its channel, so the springs' settle threshold (0.1)
/// is a thousandth of the way: where libadwaita's navigation spring stops too (half a
/// pixel of a 500 px flight; the element then lands exactly).
const UNITS: f64 = 100.0;

/// How long an element whose target never came fades out where it waited (seconds).
const LOST_FADE: f64 = 0.15;

/// A render node and the size its widget was laid out at.
type Content = (gsk::RenderNode, (f64, f64));

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

fn plus(a: Rect, b: Rect) -> Rect {
    Rect::new(a.x + b.x, a.y + b.y, a.w + b.w, a.h + b.h)
}

fn minus(a: Rect, b: Rect) -> Rect {
    Rect::new(a.x - b.x, a.y - b.y, a.w - b.w, a.h - b.h)
}

fn to_graphene(r: Rect) -> graphene::Rect {
    graphene::Rect::new(r.x as f32, r.y as f32, r.w.max(0.0) as f32, r.h.max(0.0) as f32)
}

/// Where a transition's progress comes from.
#[derive(Clone, Debug)]
enum Driver {
    /// Its own curve, from the first frame that shows the change (not started yet).
    Auto,
    /// Its own curve (thousandths).
    Running(Channel),
    /// The app sets it ([`SharedTransition::seek`]).
    Seek(f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    /// Sources captured; the targets are resolved in the layer's next frame.
    Capturing,
    Running,
    Finished,
}

/// One end of a key as it was when the transition began.
struct Capture {
    key: SharedKey,
    element: glib::WeakRef<SharedElement>,
    rect: Rect,
    content: Option<Content>,
    spec: ResizeSpec,
}

/// A key that was in flight when the transition began: where it was drawn, how fast it
/// moved, what was drawn and which element it was flying to.
struct Interrupted {
    key: SharedKey,
    drawn: Rect,
    velocity: [f64; 4],
    content: Option<Content>,
    spec: ResizeSpec,
    target: glib::WeakRef<SharedElement>,
    target_rect: Rect,
}

mod imp {
    use super::*;

    pub struct SharedTransition {
        pub(super) layer: glib::WeakRef<TransitionLayer>,
        pub(super) curve: Cell<Curve>,
        pub(super) driver: RefCell<Driver>,
        pub(super) phase: Cell<Phase>,
        /// Where it is heading: its targets (true) or back to its sources.
        pub(super) committed: Cell<bool>,
        /// The app took the progress into its own hands at some point: direct
        /// manipulation, which moves even at reduced motion.
        pub(super) sought: Cell<bool>,
        pub(super) level: Cell<MotionLevel>,
        /// The keys asked for (`None`: every key shown when it began).
        pub(super) asked: RefCell<Option<Vec<SharedKey>>>,
        pub(super) captured: RefCell<Vec<Capture>>,
        pub(super) interrupted: RefCell<Vec<Interrupted>>,
        /// The keys it flies (or waits for).
        pub(super) keys: RefCell<Vec<SharedKey>>,
        /// When it began (monotonic µs), for the postpone timeout.
        pub(super) begun: Cell<i64>,
    }

    impl Default for SharedTransition {
        fn default() -> Self {
            Self {
                layer: glib::WeakRef::new(),
                curve: Cell::new(Preset::Navigation.into()),
                driver: RefCell::new(Driver::Auto),
                phase: Cell::new(Phase::Capturing),
                committed: Cell::new(true),
                sought: Cell::new(false),
                level: Cell::new(MotionLevel::Full),
                asked: RefCell::default(),
                captured: RefCell::default(),
                interrupted: RefCell::default(),
                keys: RefCell::default(),
                begun: Cell::new(0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SharedTransition {
        const NAME: &'static str = "SmthSharedTransition";
        type Type = super::SharedTransition;
    }

    impl ObjectImpl for SharedTransition {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| vec![Signal::builder("finished").param_types([bool::static_type()]).build()])
        }
    }
}

glib::wrapper! {
    /// One change of screens with its shared elements in flight: what
    /// [`TransitionLayer::begin_transition`] returns, and what the layer's
    /// `transition-started` and `transition-finished` signals carry.
    ///
    /// It has a progress from 0 (every element at its source) to 1 (at its target). By
    /// default the progress runs by itself on the transition's [curve](Self::set_curve)
    /// from the first frame that shows the change. [`seek`](Self::seek) takes it over
    /// for an app's own gesture (a pinch that closes a photo), and
    /// [`finish`](Self::finish) lets it run on from there, to the targets or back to the
    /// sources. It ends when every element has landed; the `finished` signal says where
    /// (`committed`: at the targets).
    ///
    /// GObject type: `SmthSharedTransition`.
    pub struct SharedTransition(ObjectSubclass<imp::SharedTransition>);
}

impl SharedTransition {
    fn new(layer: &TransitionLayer, level: MotionLevel) -> Self {
        let this: Self = glib::Object::new();
        let imp = this.imp();
        imp.layer.set(Some(layer));
        imp.level.set(level);
        imp.begun.set(glib::monotonic_time());
        this
    }

    /// The layer it runs in, while that exists.
    pub fn layer(&self) -> Option<TransitionLayer> {
        self.imp().layer.upgrade()
    }

    /// The curve its progress runs on by itself: a spring (the default is
    /// [`Preset::Navigation`], libadwaita's page spring, so an explicit transition feels
    /// like a navigation) or a timed curve. Set it right after
    /// [`begin_transition`](TransitionLayer::begin_transition); later it applies from
    /// the next [`finish`](Self::finish).
    pub fn set_curve(&self, curve: impl Into<Curve>) {
        self.imp().curve.set(curve.into());
    }

    /// See [`set_curve`](Self::set_curve).
    pub fn curve(&self) -> Curve {
        self.imp().curve.get()
    }

    /// Set the progress by hand (0 at the sources, 1 at the targets), for an app's own
    /// gesture: from now on nothing moves by itself until [`finish`](Self::finish). A
    /// sought transition moves its elements at reduced motion too (it follows the
    /// fingers), as libadwaita's swipes do.
    pub fn seek(&self, progress: f64) {
        let imp = self.imp();
        if imp.phase.get() == Phase::Finished {
            return;
        }
        imp.sought.set(true);
        imp.driver.replace(Driver::Seek(progress));
        if let Some(layer) = imp.layer.upgrade() {
            layer.queue_draw();
        }
    }

    /// Let the progress run on by itself from where it is, on the transition's curve:
    /// to the targets (`commit`) or back to the sources. `velocity` is the progress's
    /// speed now, per second (the gesture's; 0 if unknown).
    pub fn finish(&self, commit: bool, velocity: f64) {
        let imp = self.imp();
        if imp.phase.get() == Phase::Finished {
            return;
        }
        let Some(layer) = imp.layer.upgrade() else { return };
        let now = layer.imp().shared.borrow().clock.now();
        let value = self.progress_at(now);
        let target = if commit { UNITS } else { 0.0 };
        imp.committed.set(commit);
        imp.driver.replace(Driver::Running(Channel::moving(imp.curve.get(), now, target, value * UNITS, velocity * UNITS)));
        layer.imp().shared.borrow_mut().clock.started();
        layer.queue_draw();
    }

    /// End it now where it is heading: every element lands in the next frame.
    pub fn skip(&self) {
        let imp = self.imp();
        if imp.phase.get() == Phase::Finished {
            return;
        }
        let target = if imp.committed.get() { UNITS } else { 0.0 };
        imp.driver.replace(Driver::Running(Channel::at_rest(target)));
        if let Some(layer) = imp.layer.upgrade() {
            layer.imp().shared.borrow_mut().drop_carries(self);
            layer.queue_draw();
        }
    }

    /// The progress as of the last frame: 0 at the sources, 1 at the targets.
    pub fn progress(&self) -> f64 {
        match self.imp().layer.upgrade() {
            Some(layer) => self.progress_at(layer.imp().shared.borrow().clock.now()),
            None => 1.0,
        }
    }

    /// Whether it has ended.
    pub fn is_finished(&self) -> bool {
        self.imp().phase.get() == Phase::Finished
    }

    /// The keys it flies (known from the first frame after it began).
    pub fn keys(&self) -> Vec<SharedKey> {
        self.imp().keys.borrow().clone()
    }

    /// Calls `f` when it has ended, with whether it ended at the targets (`true`) or
    /// back at the sources (cancelled, or taken over by another transition before any of
    /// its elements landed).
    pub fn connect_finished<F: Fn(&Self, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("finished", false, move |args| {
            let this = args[0].get::<SharedTransition>().expect("the transition");
            f(&this, args[1].get::<bool>().expect("committed"));
            None
        })
    }

    fn progress_at(&self, now: f64) -> f64 {
        match &*self.imp().driver.borrow() {
            Driver::Auto => 0.0,
            Driver::Running(c) => c.value(now) / UNITS,
            Driver::Seek(p) => *p,
        }
    }

    /// Whether the progress has arrived by itself (a sought one never has).
    fn settled_at(&self, now: f64) -> bool {
        match &*self.imp().driver.borrow() {
            Driver::Running(c) => c.is_settled(now),
            _ => false,
        }
    }

    fn moves(&self) -> bool {
        let imp = self.imp();
        imp.level.get() == MotionLevel::Full || imp.sought.get()
    }
}

/// One end of a flight.
struct End {
    element: glib::WeakRef<SharedElement>,
    /// Where it was last measured (layer coordinates).
    rect: Rect,
    /// Its content as last recorded.
    content: Option<Content>,
    spec: ResizeSpec,
    /// Still measured and recorded from its element (otherwise what was captured stays).
    live: bool,
}

impl End {
    fn of(element: &SharedElement, rect: Rect) -> Self {
        End { element: element.downgrade(), rect, content: None, spec: element.resize_spec(), live: true }
    }

    /// Measure it again if its element is still there with this key.
    fn measure(&mut self, key: &SharedKey, layer: &TransitionLayer) {
        if !self.live {
            return;
        }
        match self.element.upgrade().filter(|e| e.shared_key().as_ref() == Some(key)).and_then(|e| e.bounds_in(layer).map(|r| (e, r))) {
            Some((element, rect)) => {
                self.rect = rect;
                self.spec = element.resize_spec();
            }
            None => self.live = false,
        }
    }

    /// Its content now: recorded from the element while it is there, else what was last
    /// recorded.
    fn record(&mut self) -> Option<Content> {
        if self.live
            && let Some(content) = self.element.upgrade().and_then(|e| e.record())
        {
            self.content = Some(content);
        }
        self.content.clone()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Stage {
    /// Held at the source: the target isn't there yet, isn't laid out, or is postponed.
    Waiting,
    Flying,
    /// The target never came: the source's picture fades out where it waited (since).
    Fading(f64),
}

struct Flight {
    key: SharedKey,
    transition: SharedTransition,
    source: End,
    target: Option<End>,
    stage: Stage,
    /// Reduced motion: both ends fade in place instead of one content moving.
    crossfade: bool,
    /// Taken over from another flight: where the element was drawn and its speed.
    adopt: Option<(Rect, [f64; 4])>,
    carry: Option<BoxChannels>,
    /// Where it is drawn in this frame and was in the one before (with the clock's time).
    drawn: Option<(Rect, f64)>,
    before: Option<(Rect, f64)>,
    progress: f64,
    /// Which end's content is drawn while it moves.
    content_from_target: bool,
    /// The content as a texture (`as-picture`), taken when it took off.
    picture: Option<Content>,
    /// What it drew last (for a flight that takes over).
    last_content: Option<(Content, ResizeSpec)>,
}

impl Flight {
    fn velocity(&self) -> [f64; 4] {
        match (self.drawn, self.before) {
            (Some((a, ta)), Some((b, tb))) if ta - tb > 1e-4 => {
                let dt = ta - tb;
                [(a.x - b.x) / dt, (a.y - b.y) / dt, (a.w - b.w) / dt, (a.h - b.h) / dt]
            }
            _ => [0.0; 4],
        }
    }

    /// Elements stop being part of it: they draw in place again.
    fn release(&self) {
        for end in std::iter::once(&self.source).chain(self.target.as_ref()) {
            if let Some(element) = end.element.upgrade() {
                element.set_flight(false, false);
            }
        }
    }

    /// The source (and a known target) draw nothing in place: the layer draws for them.
    fn hold(&self) {
        if let Some(element) = self.source.element.upgrade() {
            let keep = element.keep_source_visible() && self.stage != Stage::Waiting;
            element.set_flight(true, !keep);
        }
        if let Some(element) = self.target.as_ref().and_then(|t| t.element.upgrade()) {
            element.set_flight(true, true);
        }
    }
}

enum Event {
    Started(SharedTransition),
    Finished(SharedTransition, bool),
}

/// What a flight looks like from outside, for tests and the demos' checks.
#[doc(hidden)]
#[derive(Clone, Debug)]
pub struct FlightInfo {
    pub key: SharedKey,
    /// The box it is drawn in (layer coordinates).
    pub rect: Rect,
    pub source: Rect,
    pub target: Option<Rect>,
    pub progress: f64,
    /// `waiting`, `flying` or `fading`.
    pub stage: &'static str,
    pub crossfade: bool,
    pub as_picture: bool,
}

/// The shared element state of one layer.
#[derive(Default)]
pub(crate) struct Shared {
    elements: HashMap<SharedKey, Vec<glib::WeakRef<SharedElement>>>,
    transitions: Vec<SharedTransition>,
    flights: Vec<Flight>,
    pub(crate) clock: AnimationClock,
    tick: Option<gtk::TickCallbackId>,
    events: Vec<Event>,
    flush_scheduled: bool,
}

impl Shared {
    pub(crate) fn register(&mut self, key: &SharedKey, element: &SharedElement) {
        let list = self.elements.entry(key.clone()).or_default();
        list.retain(|e| e.upgrade().is_some_and(|e| &e != element));
        list.push(element.downgrade());
    }

    pub(crate) fn unregister(&mut self, key: &SharedKey, element: &SharedElement) {
        if let Some(list) = self.elements.get_mut(key) {
            list.retain(|e| e.upgrade().is_some_and(|e| &e != element));
            if list.is_empty() {
                self.elements.remove(key);
            }
        }
    }

    /// The mapped elements with `key`.
    fn elements(&self, key: &SharedKey) -> Vec<SharedElement> {
        self.elements.get(key).map(|l| l.iter().filter_map(|e| e.upgrade()).filter(|e| e.is_mapped()).collect()).unwrap_or_default()
    }

    fn is_idle(&self) -> bool {
        self.transitions.is_empty() && self.flights.is_empty()
    }

    fn drop_carries(&mut self, transition: &SharedTransition) {
        for flight in self.flights.iter_mut().filter(|f| &f.transition == transition) {
            flight.carry = None;
            flight.adopt = None;
        }
    }

    pub(crate) fn flight_info(&self) -> Vec<FlightInfo> {
        self.flights
            .iter()
            .map(|f| FlightInfo {
                key: f.key.clone(),
                rect: f.drawn.map_or(f.source.rect, |(r, _)| r),
                source: f.source.rect,
                target: f.target.as_ref().map(|t| t.rect),
                progress: f.progress,
                stage: match f.stage {
                    Stage::Waiting => "waiting",
                    Stage::Flying => "flying",
                    Stage::Fading(_) => "fading",
                },
                crossfade: f.crossfade,
                as_picture: f.picture.is_some(),
            })
            .collect()
    }

    pub(crate) fn n_registered(&self, key: &SharedKey) -> usize {
        self.elements(key).len()
    }

    /// End the flight of `key`, if there is one, returning where it was drawn, its speed
    /// and what it drew; its transition ends with it if that was its last flight.
    fn take_flight(&mut self, key: &SharedKey) -> Option<Flight> {
        let n = self.flights.iter().position(|f| &f.key == key)?;
        let flight = self.flights.remove(n);
        flight.release();
        Some(flight)
    }

    /// Transitions that have nothing left to fly are over.
    fn finish_empty(&mut self) {
        let flights = &self.flights;
        let mut done = Vec::new();
        self.transitions.retain(|t| {
            let imp = t.imp();
            if imp.phase.get() != Phase::Running || flights.iter().any(|f| &f.transition == t) {
                return true;
            }
            // Still in the app's hands with nothing to move: it ends when the app says.
            if matches!(&*imp.driver.borrow(), Driver::Seek(_)) && imp.keys.borrow().is_empty() {
                return true;
            }
            done.push(t.clone());
            false
        });
        for t in done {
            self.finished(&t, None);
        }
    }

    fn finished(&mut self, transition: &SharedTransition, committed: Option<bool>) {
        let imp = transition.imp();
        if imp.phase.replace(Phase::Finished) == Phase::Finished {
            return;
        }
        imp.captured.borrow_mut().clear();
        imp.interrupted.borrow_mut().clear();
        let committed = committed.unwrap_or_else(|| imp.committed.get());
        self.events.push(Event::Finished(transition.clone(), committed));
    }
}

/// Whether `element` is on its way out: under a `GtkStack` page that isn't the visible
/// child any more (still mapped while the stack's own transition runs), or in a
/// `GtkRevealer` that is closing.
fn is_outgoing(element: &SharedElement, layer: &TransitionLayer) -> bool {
    let mut widget: gtk::Widget = element.clone().upcast();
    while let Some(parent) = widget.parent() {
        if &parent == layer.upcast_ref::<gtk::Widget>() {
            break;
        }
        if let Some(stack) = parent.downcast_ref::<gtk::Stack>()
            && stack.visible_child().as_ref() != Some(&widget)
        {
            return true;
        }
        if let Some(revealer) = parent.downcast_ref::<gtk::Revealer>()
            && !revealer.reveals_child()
        {
            return true;
        }
        widget = parent;
    }
    false
}

impl TransitionLayer {
    fn ensure_shared_tick(&self, in_frame: bool) {
        let mut shared = self.imp().shared.borrow_mut();
        if shared.tick.is_some() {
            return;
        }
        shared.clock.stopped();
        shared.tick = Some(self.add_tick_callback(tick));
        // From a snapshot: this frame is the first to show the change, so time starts
        // at its frame time (the next frame is one further, not a repeat of this one).
        if in_frame && let Some(frame_clock) = self.frame_clock() {
            shared.clock.tick(&frame_clock);
        }
    }

    fn schedule_flush(&self) {
        if std::mem::replace(&mut self.imp().shared.borrow_mut().flush_scheduled, true) {
            return;
        }
        glib::idle_add_local_full(
            glib::Priority::HIGH_IDLE,
            glib::clone!(
                #[weak(rename_to = layer)]
                self,
                #[upgrade_or]
                glib::ControlFlow::Break,
                move || {
                    flush(&layer);
                    glib::ControlFlow::Break
                }
            ),
        );
    }
}

/// Tell the app what started and ended. Never from inside a snapshot.
fn flush(layer: &TransitionLayer) {
    let events = {
        let mut shared = layer.imp().shared.borrow_mut();
        shared.flush_scheduled = false;
        std::mem::take(&mut shared.events)
    };
    for event in events {
        match event {
            Event::Started(t) => layer.emit_by_name::<()>("transition-started", &[&t]),
            Event::Finished(t, committed) => {
                t.emit_by_name::<()>("finished", &[&committed]);
                layer.emit_by_name::<()>("transition-finished", &[&t, &committed]);
            }
        }
    }
}

/// Begin a transition: capture what is shown now of `keys` (`None`: every key).
pub(crate) fn begin(layer: &TransitionLayer, keys: Option<Vec<SharedKey>>) -> SharedTransition {
    let level = motion::level(layer);
    let transition = SharedTransition::new(layer, level);
    let imp = transition.imp();
    if level == MotionLevel::Off || !layer.is_mapped() {
        // Nothing animates: the change is instant, and the transition is over.
        imp.keys.replace(Vec::new());
        layer.imp().shared.borrow_mut().finished(&transition, Some(true));
        layer.schedule_flush();
        return transition;
    }
    {
        let shared = layer.imp().shared.borrow();
        let wanted = |key: &SharedKey| keys.as_ref().is_none_or(|k| k.contains(key));
        let mut captured = Vec::new();
        for key in shared.elements.keys().filter(|k| wanted(k)) {
            for element in shared.elements(key) {
                if let Some(rect) = element.bounds_in(layer) {
                    captured.push(Capture { key: key.clone(), element: element.downgrade(), rect, content: element.record(), spec: element.resize_spec() });
                }
            }
        }
        let interrupted = shared
            .flights
            .iter()
            .filter(|f| wanted(&f.key))
            .filter_map(|f| {
                let target = f.target.as_ref()?;
                let (content, spec) = match &f.last_content {
                    Some((content, spec)) => (Some(content.clone()), *spec),
                    None => (f.source.content.clone(), f.source.spec),
                };
                Some(Interrupted {
                    key: f.key.clone(),
                    drawn: f.drawn.map_or(f.source.rect, |(r, _)| r),
                    velocity: f.velocity(),
                    content,
                    spec,
                    target: target.element.clone(),
                    target_rect: target.rect,
                })
            })
            .collect();
        imp.captured.replace(captured);
        imp.interrupted.replace(interrupted);
        imp.asked.replace(keys);
    }
    layer.imp().shared.borrow_mut().transitions.push(transition.clone());
    layer.ensure_shared_tick(false);
    layer.queue_draw();
    transition
}

/// Pair the sources a transition captured with the targets that are there now.
fn resolve(shared: &mut Shared, layer: &TransitionLayer, transition: &SharedTransition, now: f64) {
    let imp = transition.imp();
    let captured = imp.captured.take();
    let interrupted = imp.interrupted.take();
    let asked = imp.asked.borrow().clone();
    let mut keys: Vec<SharedKey> = Vec::new();
    for key in captured.iter().map(|c| &c.key).chain(interrupted.iter().map(|i| &i.key)).chain(asked.iter().flatten()) {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    let mut flying = Vec::new();
    for key in keys {
        let there: Vec<SharedElement> = shared.elements(&key);
        let before: Vec<&Capture> = captured.iter().filter(|c| c.key == key).collect();
        let was_captured = |e: &SharedElement| before.iter().any(|c| c.element.upgrade().as_ref() == Some(e));
        let incoming = |e: &&SharedElement| !is_outgoing(e, layer);
        let old = interrupted.iter().find(|i| i.key == key);

        // The source: what was flying (it carries on from where it is drawn), else an
        // element that was there and is gone or on its way out.
        let (source, adopt, target) = if let Some(old) = old {
            let leaving = old.target.upgrade();
            let target = there.iter().filter(incoming).find(|e| Some(*e) != leaving.as_ref()).cloned();
            let rect = before.iter().find(|c| c.element.upgrade() == leaving && leaving.is_some()).map_or(old.target_rect, |c| c.rect);
            let source = End { element: old.target.clone(), rect, content: old.content.clone(), spec: old.spec, live: false };
            (Some(source), Some((old.drawn, old.velocity)), target)
        } else {
            let gone = |c: &&&Capture| c.element.upgrade().is_none_or(|e| !there.contains(&e) || is_outgoing(&e, layer));
            let new_target = there.iter().filter(incoming).find(|e| !was_captured(e)).cloned();
            let (capture, target) = match new_target {
                // Something new is there: it is the target; the source is what left, or
                // failing that another element that was there.
                Some(target) => (before.iter().find(gone).or_else(|| before.iter().find(|c| c.element.upgrade().as_ref() != Some(&target))).copied(), Some(target)),
                // Nothing new: an element that left flies to one that stayed.
                None => match before.iter().find(gone).copied() {
                    Some(capture) => {
                        let stayed = there.iter().filter(incoming).find(|e| capture.element.upgrade().as_ref() != Some(*e)).cloned();
                        (Some(capture), stayed)
                    }
                    None => (None, None),
                },
            };
            let source = capture.map(|c| {
                // Still shown (a stack's own transition keeps the old page mapped):
                // measured on. What was captured is its content from then on otherwise.
                let live = c.element.upgrade().is_some_and(|e| e.is_placed());
                End { element: c.element.clone(), rect: c.rect, content: c.content.clone(), spec: c.spec, live }
            });
            (source, None, target)
        };
        let Some(source) = source else { continue };
        // No target: only a key that was asked for by name waits for one.
        if target.is_none() && !asked.as_ref().is_some_and(|a| a.contains(&key)) {
            continue;
        }
        // The flight it takes over ends here; a transition that loses its last flight
        // this way didn't get to its targets.
        if let Some(old) = shared.take_flight(&key)
            && &old.transition != transition
        {
            old.transition.imp().committed.set(false);
        }
        let target = target.map(|e| {
            let rect = e.bounds_in(layer).unwrap_or(source.rect);
            End::of(&e, rect)
        });
        let flight = Flight {
            key: key.clone(),
            transition: transition.clone(),
            source,
            target,
            stage: Stage::Waiting,
            crossfade: false,
            adopt,
            carry: None,
            drawn: None,
            before: None,
            progress: 0.0,
            content_from_target: true,
            picture: None,
            last_content: None,
        };
        flight.hold();
        shared.flights.push(flight);
        flying.push(key);
    }
    imp.keys.replace(flying);
    imp.phase.set(Phase::Running);
    let auto = matches!(&*imp.driver.borrow(), Driver::Auto);
    if auto {
        imp.driver.replace(Driver::Running(Channel::moving(imp.curve.get(), now, UNITS, 0.0, 0.0)));
    }
    // The frame that first shows this may be slow (the new screen was built for it): it
    // must not count.
    shared.clock.started();
    shared.events.push(Event::Started(transition.clone()));
}

/// The first step of the layer's snapshot (see the module docs).
pub(crate) fn frame(layer: &TransitionLayer) {
    let imp = layer.imp();
    if imp.shared.borrow().is_idle() {
        return;
    }
    let mut guard = imp.shared.borrow_mut();
    let shared = &mut *guard;
    let now = shared.clock.now();
    let pending: Vec<SharedTransition> = shared.transitions.iter().filter(|t| t.imp().phase.get() == Phase::Capturing).cloned().collect();
    for transition in &pending {
        resolve(shared, layer, transition, now);
    }
    let timeout = imp.postpone_timeout.get() as i64 * 1000;
    let wall = glib::monotonic_time();
    // Waiting flights look for their target, or give up.
    for n in 0..shared.flights.len() {
        if shared.flights[n].stage != Stage::Waiting {
            continue;
        }
        let key = shared.flights[n].key.clone();
        if shared.flights[n].target.is_none() {
            let source = shared.flights[n].source.element.upgrade();
            let found = shared.elements(&key).into_iter().find(|e| Some(e) != source.as_ref() && !is_outgoing(e, layer));
            if let Some(element) = found {
                let rect = element.bounds_in(layer).unwrap_or(shared.flights[n].source.rect);
                shared.flights[n].target = Some(End::of(&element, rect));
                shared.flights[n].hold();
            }
        }
        let flight = &mut shared.flights[n];
        let waited = wall - flight.transition.imp().begun.get() >= timeout;
        let target = flight.target.as_ref().and_then(|t| t.element.upgrade());
        let ready = target.as_ref().is_some_and(|e| e.is_placed() && e.shared_key().as_ref() == Some(&key));
        let postponed = target.as_ref().is_some_and(|e| e.postponed());
        if ready && (!postponed || waited) {
            take_off(flight, layer);
        } else if waited {
            // It never came: the picture held at the source fades out there.
            flight.stage = Stage::Fading(now);
        }
    }
    for flight in shared.flights.iter_mut() {
        let key = flight.key.clone();
        flight.source.measure(&key, layer);
        // A target that is waited for may not be laid out yet: it is measured when the
        // flight takes off.
        if flight.stage != Stage::Waiting
            && let Some(target) = flight.target.as_mut()
        {
            target.measure(&key, layer);
        }
        let progress = flight.transition.progress_at(now);
        flight.progress = progress;
        let rect = match (flight.stage, flight.target.as_ref()) {
            (Stage::Flying, Some(target)) => {
                let base = lerp(flight.source.rect, target.rect, progress);
                if let Some((drawn, velocity)) = flight.adopt.take() {
                    let curve = flight.transition.curve();
                    flight.carry = Some(BoxChannels::moving(curve, now, Rect::default(), minus(drawn, base), velocity));
                }
                match &flight.carry {
                    Some(carry) => plus(base, carry.rect_at(now)),
                    None => base,
                }
            }
            _ => flight.adopt.map_or(flight.source.rect, |(drawn, _)| drawn),
        };
        if flight.drawn.is_none_or(|(_, t)| t != now) {
            flight.before = flight.drawn;
        }
        flight.drawn = Some((rect, now));
    }
}

/// A waiting flight starts to move: its target is there and laid out.
fn take_off(flight: &mut Flight, layer: &TransitionLayer) {
    let Some(target) = flight.target.as_mut() else { return };
    let key = flight.key.clone();
    target.measure(&key, layer);
    flight.stage = Stage::Flying;
    flight.crossfade = !flight.transition.moves();
    // One content is drawn on the way: the larger end's, so nothing is scaled up.
    let area = |r: Rect| r.w * r.h;
    flight.content_from_target = area(target.rect) >= area(flight.source.rect);
    // Held at the source until now: it catches up from there.
    if flight.adopt.is_none() {
        flight.adopt = Some((flight.drawn.map_or(flight.source.rect, |(r, _)| r), [0.0; 4]));
    }
    let content_end = if flight.content_from_target { flight.target.as_ref() } else { Some(&flight.source) };
    flight.picture = content_end
        .filter(|end| end.live && !flight.crossfade)
        .and_then(|end| end.element.upgrade())
        .filter(|e| e.as_picture())
        .and_then(|e| e.record_picture());
    flight.hold();
}

/// Content of size `content.1` drawn into `rect` by `spec`.
fn draw_content(snapshot: &gtk::Snapshot, content: &Content, spec: ResizeSpec, rect: Rect) {
    let (node, size) = content;
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return;
    }
    match spec.resize {
        SharedResize::Clip => {
            let x = rect.x + (rect.w - size.0) * spec.align.0;
            let y = rect.y + (rect.h - size.1) * spec.align.1;
            let clip = size.0 - rect.w > 0.5 || size.1 - rect.h > 0.5;
            if clip {
                snapshot.push_clip(&to_graphene(rect));
            }
            snapshot.save();
            snapshot.translate(&graphene::Point::new(x as f32, y as f32));
            snapshot.append_node(node);
            snapshot.restore();
            if clip {
                snapshot.pop();
            }
        }
        _ => {
            let fitted = spec.fit.place(*size, (rect.w, rect.h), spec.align);
            let clip = fitted.overflows(*size, (rect.w, rect.h));
            if clip {
                snapshot.push_clip(&to_graphene(rect));
            }
            snapshot.save();
            snapshot.translate(&graphene::Point::new((rect.x + fitted.dx) as f32, (rect.y + fitted.dy) as f32));
            if !fitted.is_identity() {
                snapshot.scale(fitted.sx as f32, fitted.sy as f32);
            }
            snapshot.append_node(node);
            snapshot.restore();
            if clip {
                snapshot.pop();
            }
        }
    }
}

/// Content drawn where its element is (stretched if a transform above it scales it).
fn draw_in_place(snapshot: &gtk::Snapshot, content: &Content, rect: Rect, opacity: f64) {
    if opacity <= 0.0 {
        return;
    }
    let spec = ResizeSpec { resize: SharedResize::Scale, fit: crate::fit::ScaleFit::Fill, align: (0.0, 0.0) };
    if opacity < 1.0 {
        snapshot.push_opacity(opacity);
    }
    draw_content(snapshot, content, spec, rect);
    if opacity < 1.0 {
        snapshot.pop();
    }
}

/// The last step of the layer's snapshot: the flights, above the content.
pub(crate) fn draw(layer: &TransitionLayer, snapshot: &gtk::Snapshot) {
    let imp = layer.imp();
    if imp.shared.borrow().flights.is_empty() {
        return;
    }
    let mut guard = imp.shared.borrow_mut();
    let now = guard.clock.now();
    let bounds = graphene::Rect::new(0.0, 0.0, layer.width() as f32, layer.height() as f32);
    snapshot.push_clip(&bounds);
    for flight in guard.flights.iter_mut() {
        let Some((rect, _)) = flight.drawn else { continue };
        match flight.stage {
            Stage::Waiting | Stage::Fading(_) => {
                // Held at the source, drawn by the layer only when the element doesn't
                // draw itself there (it is gone, or hidden for the flight).
                let shows_itself = flight.source.element.upgrade().is_some_and(|e| e.is_mapped() && !e.is_hidden_in_place());
                if shows_itself {
                    continue;
                }
                let opacity = match flight.stage {
                    Stage::Fading(since) => 1.0 - ((now - since) / LOST_FADE).clamp(0.0, 1.0),
                    _ => 1.0,
                };
                let spec = flight.source.spec;
                if let Some(content) = flight.source.record() {
                    draw_in_place(snapshot, &content, rect, opacity);
                    flight.last_content = Some((content, spec));
                }
            }
            Stage::Flying if flight.crossfade => {
                let p = flight.progress.clamp(0.0, 1.0);
                let source_rect = flight.source.rect;
                if let Some(content) = flight.source.record() {
                    draw_in_place(snapshot, &content, source_rect, 1.0 - p);
                }
                if let Some(target) = flight.target.as_mut() {
                    let target_rect = target.rect;
                    let spec = target.spec;
                    if let Some(content) = target.record() {
                        draw_in_place(snapshot, &content, target_rect, p);
                        flight.last_content = Some((content, spec));
                    }
                }
            }
            Stage::Flying => {
                let end = if flight.content_from_target { flight.target.as_mut() } else { Some(&mut flight.source) };
                let Some(end) = end else { continue };
                let spec = end.spec;
                let content = match &flight.picture {
                    Some(picture) => Some(picture.clone()),
                    None => end.record(),
                };
                if let Some(content) = content {
                    draw_content(snapshot, &content, spec, rect);
                    flight.last_content = Some((content, spec));
                }
            }
        }
    }
    snapshot.pop();
}

/// Once per frame while anything shared is going on: time moves, what has landed is
/// drawn in place again, what ended is told.
fn tick(layer: &TransitionLayer, frame_clock: &gdk::FrameClock) -> glib::ControlFlow {
    let imp = layer.imp();
    let idle = {
        let mut guard = imp.shared.borrow_mut();
        let shared = &mut *guard;
        let now = shared.clock.tick(frame_clock);
        shared.flights.retain(|f| {
            let done = match f.stage {
                Stage::Waiting => false,
                Stage::Fading(since) => now - since >= LOST_FADE,
                Stage::Flying => f.transition.settled_at(now) && f.carry.as_ref().is_none_or(|c| c.is_settled(now)) && f.adopt.is_none(),
            };
            if done {
                f.release();
            }
            !done
        });
        shared.finish_empty();
        let idle = shared.is_idle();
        if idle {
            shared.tick = None;
            shared.clock.stopped();
        }
        idle
    };
    flush(layer);
    if idle {
        // Something may have begun in a handler just now.
        let again = !imp.shared.borrow().is_idle();
        if again {
            layer.ensure_shared_tick(false);
        }
        return glib::ControlFlow::Break;
    }
    layer.queue_draw();
    glib::ControlFlow::Continue
}

/// The layer goes away (unmapped, disposed): every element lands where it is.
pub(crate) fn stop(layer: &TransitionLayer) {
    let imp = layer.imp();
    {
        let mut guard = imp.shared.borrow_mut();
        let shared = &mut *guard;
        for flight in shared.flights.drain(..) {
            flight.release();
        }
        let transitions = std::mem::take(&mut shared.transitions);
        for t in &transitions {
            shared.finished(t, None);
        }
        if let Some(tick) = shared.tick.take() {
            tick.remove();
        }
        shared.clock.stopped();
    }
    if !imp.shared.borrow().events.is_empty() {
        layer.schedule_flush();
    }
}
