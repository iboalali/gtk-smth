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
//! **Following a navigation view.** With the layer's `navigation-view` set, step 1 first
//! looks at the view ([`nav_frame`]): while two of its pages are mapped it is in a
//! transition (a push, a pop or a swipe), and the upper page's offset from its resting
//! place, read after layout, is this frame's progress. Keys with an element on both
//! pages fly between them on that progress; see [`Nav`].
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
//!
//! **The container transform.** A flight between ends in `Bounds` mode draws both ends'
//! contents in one rounded box, with a scrim under it and a shadow around it
//! ([`ContainerTransform`], which has the maths). Its box is the transform's instead of
//! the plain one between the two ends, plus the same carry. Its look is a function of
//! the flight's *mix*: how much it looks like its target, which is the progress plus a
//! carry of its own, so a flight that takes over a key half open starts half open.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::OnceLock;

use glib::subclass::Signal;
use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::channel::Channel;
use crate::container_transform::ContainerTransform;
use crate::flight::BoxChannels;
use crate::adw_runtime::{SheetKind, SheetMotion};
use crate::layout_manager::Rect;
use crate::motion::{self, AnimationClock, Curve, MotionLevel, Preset};
use crate::resolve::{self, Resolve};
use crate::shared_element::{Content, Glyphs, PICTURE_MAX, ResizeSpec, SharedElement, SharedKey, SharedPicture, SharedResize, draws_text, picture_seen};
use crate::transition_layer::TransitionLayer;

/// Progress runs in hundredths on its channel, so the springs' settle threshold (0.1)
/// is a thousandth of the way: where libadwaita's navigation spring stops too (half a
/// pixel of a 500 px flight; the element then lands exactly).
const UNITS: f64 = 100.0;

/// How long an element whose target never came fades out where it waited (seconds).
const LOST_FADE: f64 = 0.15;

/// How much memory the pictures kept for the elements of one layer may take: beyond
/// it the ones used longest ago are dropped (64 MiB: a dozen full-window pictures).
const PICTURES_MAX: usize = 64 << 20;

/// How much further open (or closed) a container transform's end is looked at for a
/// picture before it shows: a few frames of a navigation.
const SOON: f64 = 0.12;

/// How long one frame of a flight may spend taking pictures before the rest wait for
/// the next frame (seconds; one is always taken).
const TAKE_BUDGET: f64 = 0.0015;

/// The pause between two pictures taken while nothing moves (ms).
const WARM_PAUSE: u64 = 30;

/// How many frames a scroll that `Reveal` or `ScrollTo` asked for waits at most for one
/// that leaves half its refresh free (see [`Scroll`]).
const SCROLL_HOLD: u32 = 4;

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
    /// Read every frame from the navigation view it follows.
    Followed(f64),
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
    /// A picture of that content, if the element had one, and its `picture`.
    picture: Option<Content>,
    policy: SharedPicture,
    /// The look of its container transform (`Bounds` mode) and its corner radius.
    container: Option<ContainerTransform>,
    radius: f64,
    /// How fast the `AnimatedContainer`s it is in moved it, and as of when (see
    /// [`End::motion`]).
    motion: Option<([f64; 4], i64)>,
    /// Its content with holes where the other elements captured in it were (its parts),
    /// and their keys: what it is drawn with once it is gone, if they fly too, as a
    /// source that is still shown is drawn with holes where its parts flew from. (By
    /// key: a part may be gone by then, as in a pane built again for another item.)
    holed: Option<(Content, Vec<SharedKey>)>,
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
    /// The look and the corner radius of the end it was flying to.
    container: Option<ContainerTransform>,
    radius: f64,
    /// How much it looked like that end, and how fast that changed.
    mix: f64,
    mix_velocity: f64,
    /// Where that end's text is in its box (see [`Glyphs`]).
    glyphs: Option<Glyphs>,
}

/// What an element showed in its place before it took the key it is the target of, if
/// that isn't the source of any flight: a detail pane's empty page ("nothing open"),
/// shown while the pane had no key, when a row opens into it. The pane is built again
/// for the item at once and draws nothing in place while the row's box grows into it,
/// so what it showed is kept at the start of the transition (from every element without
/// a key, in `Bounds` mode) and drawn where it was, whole, under the flights: the box
/// grows over it, as Material's container transform grows over the screen behind it,
/// and covers it when it lands, where the pane draws itself again. (The other way, a
/// pane that closes into its row with nothing open after, already draws what it shows
/// then in place, under the box that shrinks: it has no key and isn't hidden.) A flight
/// that takes over from one with this goes on with it, as long as the element is its
/// target: another item clicked before the first has opened.
#[derive(Clone)]
struct Beneath {
    element: glib::WeakRef<SharedElement>,
    /// Where it was (layer coordinates) and what it drew there.
    rect: Rect,
    content: Content,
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
        /// What the elements it may fly to showed when it began (see [`Beneath`]).
        pub(super) beneath: RefCell<Vec<Beneath>>,
        /// The keys it flies (or waits for).
        pub(super) keys: RefCell<Vec<SharedKey>>,
        /// When it began (monotonic µs), for the postpone timeout.
        pub(super) begun: Cell<i64>,
        /// Its progress is read from outside every frame: a navigation view's own
        /// transition, or a dialog's sheet (`dialog`).
        pub(super) followed: Cell<bool>,
        /// It follows a dialog's sheet as it opens or closes.
        pub(super) dialog: Cell<bool>,
        /// Following a dialog, its progress runs on its own curve (the layer's
        /// `dialog_curve`) from the frame the sheet starts to move.
        pub(super) own: Cell<bool>,
        /// Its elements don't land yet: the dialog they land in isn't drawn where they
        /// land (see [`Dialogs`]).
        pub(super) held: Cell<bool>,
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
                beneath: RefCell::default(),
                keys: RefCell::default(),
                begun: Cell::new(0),
                followed: Cell::new(false),
                dialog: Cell::new(false),
                own: Cell::new(false),
                held: Cell::new(false),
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
    /// Called from inside the layer's drawing (a widget's draw function, in a target or
    /// a source the layer records), [`seek`](Self::seek), [`finish`](Self::finish) and
    /// [`skip`](Self::skip) take effect right after that drawing, before the next frame
    /// and at the same clock time: the frame being drawn is drawn as it began, and the
    /// transition ends where the same call made right after the frame would end it. The
    /// reads ([`progress`](Self::progress), [`keys`](Self::keys), …) answer at once.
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
        if imp.phase.get() == Phase::Finished || imp.followed.get() {
            return;
        }
        if let Some(layer) = self.busy_layer() {
            let this = self.clone();
            layer.imp().later(move |_| this.seek(progress));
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
        if imp.phase.get() == Phase::Finished || imp.followed.get() {
            return;
        }
        let Some(layer) = imp.layer.upgrade() else { return };
        if layer.imp().busy() {
            let this = self.clone();
            layer.imp().later(move |_| this.finish(commit, velocity));
            return;
        }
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
        if imp.phase.get() == Phase::Finished || imp.followed.get() {
            return;
        }
        if let Some(layer) = self.busy_layer() {
            let this = self.clone();
            layer.imp().later(move |_| this.skip());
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
            // (Also from a drawing the layer's frame records, a target's as its flight
            // takes off: the clock's time is kept beside it.)
            Some(layer) => self.progress_at(layer.imp().clock_now.get()),
            None => 1.0,
        }
    }

    /// Whether it follows a navigation view's own transition (the layer's
    /// `navigation-view`): a push, a pop or a swipe. Its progress is the view's, so
    /// [`seek`](Self::seek), [`finish`](Self::finish) and [`skip`](Self::skip) do nothing.
    pub fn follows_navigation(&self) -> bool {
        self.imp().followed.get() && !self.imp().dialog.get()
    }

    /// Whether it follows a dialog as it opens or closes (an `AdwDialog` presented in a
    /// window with the window hook, see [`TransitionLayer::snapshot_window`]): its
    /// progress is how far the dialog's sheet is open (closed, for one that closes), or
    /// runs on the layer's [dialog curve](TransitionLayer::set_dialog_curve) from the
    /// frame the sheet starts to move. [`seek`](Self::seek), [`finish`](Self::finish)
    /// and [`skip`](Self::skip) do nothing.
    pub fn follows_dialog(&self) -> bool {
        self.imp().dialog.get()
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

    /// Its layer, if that is busy (see `TransitionLayer::busy`): from inside the
    /// layer's drawing, a change is made right after it.
    fn busy_layer(&self) -> Option<TransitionLayer> {
        self.imp().layer.upgrade().filter(|l| l.imp().busy())
    }

    fn progress_at(&self, now: f64) -> f64 {
        match &*self.imp().driver.borrow() {
            Driver::Auto => 0.0,
            Driver::Running(c) => c.value(now) / UNITS,
            Driver::Seek(p) | Driver::Followed(p) => *p,
        }
    }

    /// How fast the progress changes at `now`, per second (a sought or followed one
    /// changes by steps, not by itself: 0).
    fn speed_at(&self, now: f64) -> f64 {
        match &*self.imp().driver.borrow() {
            Driver::Running(c) => c.velocity(now) / UNITS,
            _ => 0.0,
        }
    }

    /// Whether the progress has arrived by itself (a sought or followed one never has,
    /// nor one whose elements are held).
    fn settled_at(&self, now: f64) -> bool {
        match &*self.imp().driver.borrow() {
            Driver::Running(c) => c.is_settled(now) && !self.imp().held.get(),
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
    /// A picture of its content: the one its element had when it was captured, then the
    /// one it drew last (what it goes on with when its element goes away mid-flight).
    picture: Option<Content>,
    /// Its element's `picture` as of when it was last there.
    policy: SharedPicture,
    /// The look of its container transform if it is in `Bounds` mode, and its corner
    /// radius.
    container: Option<ContainerTransform>,
    radius: f64,
    /// The navigation page it is on and that page's view: its box is its resting place,
    /// with the page's slide taken out (unless the element rides its page).
    page: Option<(glib::WeakRef<gtk::Widget>, glib::WeakRef<gtk::Widget>)>,
    /// The scrolled window it is in (and in a column view, the part its rows are drawn
    /// in), and what they show (their boxes' overlap, at rest): what cuts the element off
    /// where it is, and the flight on its way there.
    scroller: Vec<glib::WeakRef<gtk::Widget>>,
    clip: Option<Rect>,
    /// A place without an element (see [`Resolve`]): a box, or where a widget is.
    place_only: bool,
    anchor: Option<glib::WeakRef<gtk::Widget>>,
    /// It lost its element on the way (a list row that shows another item now, or is
    /// gone): another element with the key is looked for, until (µs, monotonic).
    searching: Option<i64>,
    /// How fast the `AnimatedContainer`s its element is in moved it when it was last
    /// measured (layer coordinates, px/s: x, y, width, height), and the frame clock's
    /// time of that (µs). Kept for a source only: a flight goes on with that speed
    /// where the source stops being measured (it is gone, or its screen is).
    motion: Option<([f64; 4], i64)>,
    /// Where its text is in its box, when that isn't its content's own (an end that goes
    /// on from a flight that was turned around: its content is what that flight drew,
    /// its box the end it was flying to). `None`: its content's.
    glyphs_at: Option<Option<Glyphs>>,
    /// The sheet of the dialog it is in, if any.
    sheet: Option<Rc<SheetState>>,
}

/// The scrolled window `element` is in, if any, and the column view: what cuts it off
/// where it is. (A column view draws its rows below its header, and cuts off the
/// columns it is scrolled past.)
fn scroller_of(element: &SharedElement) -> Vec<glib::WeakRef<gtk::Widget>> {
    let mut cut = Vec::new();
    if let Some(scrolled) = element.ancestor_of(gtk::ScrolledWindow::static_type()) {
        cut.push(scrolled.downgrade());
    }
    if let Some(columns) = element.ancestor_of(gtk::ColumnView::static_type()) {
        cut.push(resolve::rows_area(&columns).downgrade());
        cut.push(columns.downgrade());
    }
    cut
}

/// Where two boxes overlap (an empty box where they don't).
fn overlap(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect::new(x, y, ((a.x + a.w).min(b.x + b.w) - x).max(0.0), ((a.y + a.h).min(b.y + b.h) - y).max(0.0))
}

/// How far `page` is drawn from its resting place in `view` (a navigation view slides
/// its pages with an allocation transform).
fn page_offset(page: &gtk::Widget, view: &gtk::Widget) -> (f64, f64) {
    page.compute_point(view, &graphene::Point::zero()).map_or((0.0, 0.0), |p| (p.x() as f64, p.y() as f64))
}

impl End {
    fn of(element: &SharedElement, rect: Rect) -> Self {
        End {
            element: element.downgrade(),
            rect,
            content: None,
            spec: element.resize_spec(),
            live: true,
            picture: None,
            policy: element.picture(),
            container: element.container_look(),
            radius: element.radius(),
            page: None,
            scroller: scroller_of(element),
            clip: None,
            place_only: false,
            anchor: None,
            searching: None,
            motion: None,
            glyphs_at: None,
            sheet: None,
        }
    }

    /// An element on a navigation page, measured now.
    fn on_page(element: &SharedElement, layer: &TransitionLayer, page: &gtk::Widget, view: &gtk::Widget) -> Option<Self> {
        let mut end = End::of(element, element.bounds_in(layer)?);
        end.page = Some((page.downgrade(), view.downgrade()));
        end.rect = end.at_rest(element.ride_page(), end.rect);
        end.measure_clip(element.ride_page(), layer);
        Some(end)
    }

    /// A place to fly to that isn't an element: `rect` (layer coordinates, at rest), or
    /// where `anchor` is from now on. What it shows is `like`'s (the other end's): it
    /// has no content of its own.
    fn place(rect: Rect, anchor: Option<&gtk::Widget>, like: &End) -> Self {
        End {
            element: glib::WeakRef::new(),
            rect,
            content: None,
            spec: like.spec,
            live: false,
            picture: None,
            policy: SharedPicture::Never,
            container: None,
            radius: like.radius,
            page: None,
            scroller: Vec::new(),
            clip: None,
            place_only: true,
            anchor: anchor.map(|a| a.downgrade()),
            searching: None,
            motion: None,
            glyphs_at: None,
            sheet: None,
        }
    }

    /// `rect` (measured now) without its page's slide.
    fn at_rest(&self, rides: bool, rect: Rect) -> Rect {
        match self.page.as_ref().and_then(|(page, view)| Some((page.upgrade()?, view.upgrade()?))) {
            Some((page, view)) if !rides => {
                let (dx, dy) = page_offset(&page, &view);
                Rect::new(rect.x - dx, rect.y - dy, rect.w, rect.h)
            }
            _ => rect,
        }
    }

    /// What the scrolled window it is in shows, as of now.
    fn measure_clip(&mut self, rides: bool, layer: &TransitionLayer) {
        if self.scroller.is_empty() {
            return;
        }
        let boxes = self.scroller.iter().map(|s| s.upgrade().filter(|s| s.is_mapped()).and_then(|s| s.compute_bounds(layer)));
        self.clip = boxes.map(|b| b.map(|b| Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))).collect::<Option<Vec<Rect>>>().and_then(|b| b.into_iter().reduce(overlap)).map(|b| self.at_rest(rides, b));
    }

    /// Whether the scrolled window it is in cuts some of it off.
    fn is_cut(&self) -> bool {
        self.clip.is_some_and(|c| self.rect.x < c.x - 0.5 || self.rect.y < c.y - 0.5 || self.rect.x + self.rect.w > c.x + c.w + 0.5 || self.rect.y + self.rect.h > c.y + c.h + 0.5)
    }

    /// Measure it again if its element is still there with this key.
    fn measure(&mut self, key: &SharedKey, layer: &TransitionLayer) {
        if let Some(anchor) = &self.anchor {
            // (A widget that goes away leaves the place where it was.)
            if let Some(bounds) = anchor.upgrade().filter(|w| w.is_mapped() && w.width() > 0 && w.height() > 0).and_then(|w| w.compute_bounds(layer)) {
                self.rect = self.at_rest(false, Rect::new(bounds.x() as f64, bounds.y() as f64, bounds.width() as f64, bounds.height() as f64));
            }
            return;
        }
        if !self.live {
            return;
        }
        match self.element.upgrade().filter(|e| e.shared_key().as_ref() == Some(key)).and_then(|e| e.bounds_in(layer).map(|r| (e, r))) {
            Some((element, rect)) => {
                let rect = self.at_rest(element.ride_page(), rect);
                // (In a sheet the layer hides: where it rests, kept while that can't be told.)
                match self.sheet.as_ref().filter(|s| s.hidden.get()) {
                    Some(sheet) => self.rect = sheet.rest(rect).unwrap_or(self.rect),
                    None => self.rect = rect,
                }
                self.measure_clip(element.ride_page(), layer);
                self.spec = element.resize_spec();
                self.container = element.container_look();
                self.radius = element.radius();
            }
            None => self.live = false,
        }
    }

    /// Its element, if that still has `key` (a list row that shows another item now is
    /// another element).
    fn element_with(&self, key: &SharedKey) -> Option<SharedElement> {
        self.element.upgrade().filter(|e| e.shared_key().as_ref() == Some(key))
    }

    /// Whether the screen it is on is still shown: its navigation page, or its dialog
    /// (an end that is on neither: always).
    fn side_shown(&self) -> bool {
        self.page.as_ref().is_none_or(|(page, _)| page.upgrade().is_some_and(|p| p.is_mapped())) && self.sheet.as_ref().is_none_or(|s| s.dialog.upgrade().is_some_and(|d| d.is_mapped()))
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

    /// Where its text is in its box (its coordinates), if it shows text and nothing else.
    fn glyphs(&self) -> Option<Glyphs> {
        self.glyphs_at.unwrap_or_else(|| self.content.as_ref().and_then(Content::text))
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
    /// Taken over from another flight (or from itself, when what drives it changed):
    /// what it goes on from.
    adopt: Option<Adopt>,
    carry: Option<BoxChannels>,
    /// The container transform it draws (the ends are in `Bounds` mode); `None`: one
    /// content, moved and scaled.
    container: Option<ContainerTransform>,
    /// How much it looks like its target (0: all source, 1: all target), in this frame
    /// and in the one before (with the clock's time): the progress, plus a carry.
    mix: Option<(f64, f64)>,
    mix_before: Option<(f64, f64)>,
    mix_carry: Option<Channel>,
    /// Where it is drawn in this frame and was in the one before (with the clock's time).
    drawn: Option<(Rect, f64)>,
    before: Option<(Rect, f64)>,
    /// The clock's unpaced time of those two frames ([`AnimationClock::unpaced_now`]):
    /// a followed transition moves on the view's time, slow frames and all.
    unpaced: [Option<f64>; 2],
    progress: f64,
    /// Which end's content is drawn while it moves.
    content_from_target: bool,
    /// The picture it flies as (`SharedPicture::Always`): the same one all the way.
    /// (The source's and the target's: a container transform draws both.)
    frozen: [Option<Content>; 2],
    /// The source's and the target's content have been looked at for a picture in this
    /// flight (a container transform takes one at first sight).
    looked: [bool; 2],
    /// Whether the last frame drew it from a picture.
    from_picture: bool,
    /// What it drew last (for a flight that takes over).
    last_content: Option<(Content, ResizeSpec)>,
    /// What its box covered whole with opaque pixels in the frame drawn last (the
    /// layer's coordinates, on whole device pixels, a little in from the edge), for
    /// leaving out what lies under it (see [`crate::occlusion`]).
    covers: Option<graphene::Rect>,
    /// Its target went away on the way and nothing took its place: it fades out, going
    /// on to where it was going (since; the clock's time).
    lost: Option<f64>,
    /// The layer has been asked where it goes without a target ([`Resolve`]).
    asked: bool,
    /// When it began to wait for its target (µs, monotonic): the `postpone-timeout`
    /// counts from there, not from the transition's start (a flight paired late in a
    /// long swipe or a seek waits as long as any).
    waiting_since: i64,
    /// What its target showed in its place before it took the key, drawn there under
    /// the flights while the target draws nothing (see [`Beneath`]).
    beneath: Option<Beneath>,
}

/// What a flight goes on from: where it was drawn and how fast it moved, how much it
/// looked like its target and how fast that changed.
#[derive(Clone, Copy, Debug)]
struct Adopt {
    rect: Rect,
    velocity: [f64; 4],
    mix: f64,
    mix_velocity: f64,
    /// When that was (the clock's time) and the progress then, if not now: a followed
    /// view turned around before a frame that came late (see [`nav_frame`]). `None`:
    /// now, from where the base is.
    since: Option<(f64, f64)>,
}

impl Flight {
    fn new(key: SharedKey, transition: SharedTransition, source: End, target: Option<End>, adopt: Option<Adopt>) -> Flight {
        Flight {
            key,
            transition,
            source,
            target,
            stage: Stage::Waiting,
            crossfade: false,
            adopt,
            carry: None,
            container: None,
            mix: None,
            mix_before: None,
            mix_carry: None,
            drawn: None,
            before: None,
            unpaced: [None, None],
            progress: 0.0,
            content_from_target: true,
            frozen: [None, None],
            looked: [false, false],
            from_picture: false,
            last_content: None,
            covers: None,
            lost: None,
            asked: false,
            waiting_since: glib::monotonic_time(),
            beneath: None,
        }
    }

    /// What cuts it off in this frame, if anything: an end that its scrolled window
    /// shows only a part of (or nothing: a row beyond the edge of its list) is cut off
    /// there, the other end by nothing, and the flight by what lies between the two, so
    /// it slides in under the list's edge and out from under it.
    fn clip(&self, layer_bounds: Rect) -> Option<Rect> {
        let cut = |end: &End| end.clip.filter(|_| end.is_cut());
        let source = cut(&self.source);
        let target = self.target.as_ref().and_then(cut);
        if source.is_none() && target.is_none() {
            return None;
        }
        if self.stage != Stage::Flying || self.target.is_none() || self.crossfade {
            return source;
        }
        Some(lerp(source.unwrap_or(layer_bounds), target.unwrap_or(layer_bounds), self.mix_now().clamp(0.0, 1.0)))
    }

    /// Whether one of its ends is in a dialog: the window's hook draws it, above the
    /// dialogs ([`draw_in_window`]).
    fn in_dialog(&self) -> bool {
        std::iter::once(&self.source).chain(self.target.as_ref()).any(|end| end.element.upgrade().and_then(|e| e.tree_widget()).is_some_and(|w| crate::adw_runtime::dialog_of(&w).is_some()))
    }

    /// Where it is drawn (before its first frame: at its source).
    fn drawn_rect(&self) -> Rect {
        self.drawn.map_or(self.source.rect, |(r, _)| r)
    }

    fn mix_now(&self) -> f64 {
        self.mix.map_or(0.0, |(m, _)| m)
    }

    fn mix_velocity(&self) -> f64 {
        match (self.mix, self.mix_before, self.frame_gap()) {
            (Some((a, _)), Some((b, _)), Some(dt)) => (a - b) / dt,
            _ => 0.0,
        }
    }

    /// The time between its last two frames. A followed transition (a navigation view's
    /// page) moves on the view's own time: a slow frame there is a longer step, which
    /// the layer's paced clock doesn't count (see [`AnimationClock`]), so its speed is
    /// measured on the unpaced time. (Measured on the paced one, a step after a slow
    /// frame looks twice as fast, and a page that jumps at a turn looks like one that
    /// just goes on.)
    fn frame_gap(&self) -> Option<f64> {
        let (Some((_, ta)), Some((_, tb))) = (self.drawn, self.before) else { return None };
        let dt = match self.unpaced {
            [Some(ua), Some(ub)] if self.transition.imp().followed.get() && !self.transition.imp().own.get() => ua - ub,
            _ => ta - tb,
        };
        (dt > 1e-4).then_some(dt)
    }

    /// What it would go on from now.
    fn adoption(&self) -> Adopt {
        Adopt { rect: self.drawn_rect(), velocity: self.velocity(), mix: self.mix_now(), mix_velocity: self.mix_velocity(), since: None }
    }

    /// What it would go on from at `now`, a while after its last frame: where its way
    /// puts it then (its base and what it carries), with its speed there. (Not where
    /// that frame drew it: the frame that goes on from there would show it standing
    /// still, then rushing on.)
    fn adoption_at(&self, now: f64) -> Adopt {
        let drawn_at = self.drawn.map(|(_, t)| t);
        if self.stage != Stage::Flying || self.target.is_none() || self.adopt.is_some() || drawn_at.is_none_or(|t| now <= t) {
            return self.adoption();
        }
        let progress = self.transition.progress_at(now);
        let speed = self.transition.speed_at(now);
        let base = self.base(progress);
        let base_velocity = self.base_velocity(progress, speed);
        let (rect, velocity) = match &self.carry {
            Some(carry) => {
                let c = carry.velocity(now);
                (plus(base, carry.rect_at(now)), [base_velocity[0] + c[0], base_velocity[1] + c[1], base_velocity[2] + c[2], base_velocity[3] + c[3]])
            }
            None => (base, base_velocity),
        };
        let (mix, mix_velocity) = match &self.mix_carry {
            Some(c) => (progress + c.value(now) / UNITS, speed + c.velocity(now) / UNITS),
            None => (progress, speed),
        };
        Adopt { rect, velocity, mix: mix.clamp(0.0, 1.0), mix_velocity, since: None }
    }

    /// Its source stopped being measured in this frame while an `AnimatedContainer`
    /// was moving it: its base stops following it there, so the flight goes on from
    /// where it would have been with the source's speed, and with it.
    fn lost_moving_source(&mut self, now: f64) {
        let Some((v, _)) = self.source.motion.take() else { return };
        let Some((_, drawn_at)) = self.drawn else { return };
        if self.stage != Stage::Flying || self.target.is_none() || self.crossfade || self.adopt.is_some() || now <= drawn_at {
            return;
        }
        let from = self.adoption_at(now);
        let left = 1.0 - self.transition.progress_at(now).clamp(0.0, 1.0);
        let dt = now - drawn_at;
        let r = from.rect;
        let rect = Rect::new(r.x + left * v[0] * dt, r.y + left * v[1] * dt, r.w + left * v[2] * dt, r.h + left * v[3] * dt);
        let velocity = [from.velocity[0] + left * v[0], from.velocity[1] + left * v[1], from.velocity[2] + left * v[2], from.velocity[3] + left * v[3]];
        self.adopt = Some(Adopt { rect, velocity, ..from });
    }

    /// How fast its base moves at `progress`, the progress changing by `speed` per
    /// second.
    fn base_velocity(&self, progress: f64, speed: f64) -> [f64; 4] {
        if speed == 0.0 {
            return [0.0; 4];
        }
        const STEP: f64 = 1e-3;
        let (a, b) = (self.base(progress), self.base(progress + STEP));
        let k = speed / STEP;
        [(b.x - a.x) * k, (b.y - a.y) * k, (b.w - a.w) * k, (b.h - a.h) * k]
    }

    /// How far open a container transform is when it looks `mix` like its target: the
    /// larger end is the open one.
    fn openness(&self, mix: f64) -> f64 {
        if self.content_from_target { mix } else { 1.0 - mix }
    }

    /// Where `progress` alone puts it: between its two ends, on the container
    /// transform's way if it draws one.
    fn base(&self, progress: f64) -> Rect {
        let Some(target) = self.target.as_ref() else { return self.source.rect };
        match &self.container {
            Some(look) => {
                let (closed, open) = if self.content_from_target { (self.source.rect, target.rect) } else { (target.rect, self.source.rect) };
                look.bounds(closed, open, self.openness(progress))
            }
            None => lerp(self.source.rect, target.rect, progress),
        }
    }

    fn velocity(&self) -> [f64; 4] {
        match (self.drawn, self.before, self.frame_gap()) {
            (Some((a, _)), Some((b, _)), Some(dt)) => [(a.x - b.x) / dt, (a.y - b.y) / dt, (a.w - b.w) / dt, (a.h - b.h) / dt],
            _ => [0.0; 4],
        }
    }

    /// Elements stop being part of it: they draw in place again. (An element that has
    /// another key by now, a list row that shows another item, let go of it when its
    /// key changed, and may be part of another flight.)
    fn release(&self) {
        for end in std::iter::once(&self.source).chain(self.target.as_ref()) {
            if let Some(element) = end.element_with(&self.key) {
                element.set_flight(false, false);
            }
        }
    }

    /// The source (and a known target) draw nothing in place: the layer draws for them.
    fn hold(&self) {
        if let Some(element) = self.source.element_with(&self.key) {
            let keep = element.keep_source_visible() && self.stage != Stage::Waiting;
            element.set_flight(true, !keep);
        }
        if let Some(element) = self.target.as_ref().and_then(|t| t.element_with(&self.key)) {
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
    /// Drawn from a picture in the last frame.
    pub as_picture: bool,
    /// A container transform (`Bounds` mode), and how far open it is (0: the smaller
    /// end, 1: the larger).
    pub bounds: bool,
    pub openness: f64,
    /// Its target is a place without an element (a box, a widget, beyond a list's edge).
    pub to_place: bool,
    /// It lost its target on the way and fades out.
    pub lost: bool,
    /// What it is cut off by in this frame (layer coordinates), if anything.
    pub clip: Option<Rect>,
    /// One of its ends is in a dialog: the window's hook draws it, above the dialogs.
    pub in_window: bool,
    /// What its target showed before it took the key is drawn in its place, under the
    /// flights (see `Beneath`).
    pub beneath: bool,
    /// Text that flies by its glyphs: where they go in this frame (layer coordinates).
    pub glyphs: Option<Rect>,
    /// The layer's animation time of the frame it was last drawn in (seconds).
    pub time: f64,
}

/// A key with nowhere to fly to: in its next update the layer asks where it goes (its
/// `resolve` signal) and does what the answer says (see [`answer`]).
struct Request {
    key: SharedKey,
    transition: SharedTransition,
    /// Following a navigation view: the page its target would be on, and the view.
    page: Option<(glib::WeakRef<gtk::Widget>, glib::WeakRef<gtk::Widget>)>,
    /// With no flight yet (a navigation's key that is on the page it leaves only): the
    /// element it would fly from, and that element's page.
    source: Option<(glib::WeakRef<SharedElement>, glib::WeakRef<gtk::Widget>)>,
    /// The app has been asked and said to wait, and nothing came: what the layer does
    /// by itself now.
    quiet: bool,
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
    /// Counts changes of the registry (an element registered or gone).
    generation: u64,
    pub(crate) nav: Nav,
    pub(crate) dialogs: Dialogs,
    pub(crate) pictures: Pictures,
    /// Keys to ask about in the next update, and keys of a navigation whose target was
    /// said to come (until when it is waited for, µs).
    requests: Vec<Request>,
    expecting: Vec<(Request, i64)>,
    /// Lists to scroll to a key's row, after a frame that leaves time for it.
    scrolls: Vec<Scroll>,
    /// While there are: the frame clock's handlers, and when this frame began (µs).
    scroll_hooks: Option<ScrollHooks>,
    /// The mapped elements without a key (see [`Beneath`]).
    unkeyed: Vec<glib::WeakRef<SharedElement>>,
    /// What [`backdrop`] found in this frame's [`frame`], for [`draw_flights`] (taken
    /// there): the flights don't change between the two.
    backdrop: Option<Backdrop>,
    /// Where the text of the ends of the last flights was in their boxes (see
    /// [`SeenText`]), the latest last.
    seen_text: Vec<SeenText>,
}

/// Where an element that showed only text had its glyphs in its box when a flight it
/// was an end of landed: a list row's number that opened a page. A place without an
/// element that stands in for it later (its row isn't built when the page closes: the
/// list was scrolled, a `Resolve` box) takes these glyphs, so the text flies to where
/// the row would have it, at the row's size, and not the other end's text scaled by
/// the box. Only for a place as large as the element was (the same layout).
struct SeenText {
    key: SharedKey,
    element: glib::WeakRef<SharedElement>,
    size: (f64, f64),
    glyphs: Glyphs,
}

/// How many [`SeenText`]s a layer keeps.
const SEEN_TEXT: usize = 64;

/// The glyphs a place of `key` as large as `rect` takes (see [`SeenText`]): those of
/// another element than `like`'s (the other end) that had the key, in a box that
/// large.
fn seen_glyphs(seen: &[SeenText], key: &SharedKey, rect: Rect, like: &End) -> Option<Glyphs> {
    seen.iter().rev().find(|s| &s.key == key && same_size(s.size, rect) && s.element != like.element).map(|s| s.glyphs)
}

/// Whether a box of `size` is `rect`'s size (within half a pixel: the same layout).
fn same_size(size: (f64, f64), rect: Rect) -> bool {
    (size.0 - rect.w).abs() < 0.5 && (size.1 - rect.h).abs() < 0.5
}

/// Where the text of `key`'s element would be in its box, in the row at `position` of
/// `list` that isn't built (a place as large as `rect` stands in for it): the row built
/// off the screen by the list's own factory for its item ([`resolve::probe_row`]), if
/// its element there is as large as the place and shows only text. A row's number the
/// page went on to from another row, or one that was never shown, lands at the row's
/// size this way, not the other end's text scaled by the place's box.
fn row_glyphs(layer: &TransitionLayer, list: &gtk::Widget, position: u32, key: &SharedKey, rect: Rect) -> Option<Glyphs> {
    resolve::probe_row(layer.upcast_ref(), list, position, |probe| {
        let mut stack = vec![probe.clone()];
        let element = loop {
            let w = stack.pop()?;
            if let Some(e) = w.downcast_ref::<SharedElement>()
                && e.shared_key().as_ref() == Some(key)
            {
                break e.clone();
            }
            let mut child = w.last_child();
            while let Some(c) = child {
                child = c.prev_sibling();
                stack.push(c);
            }
        };
        let b = element.compute_bounds(probe)?;
        if !same_size((b.width() as f64, b.height() as f64), rect) {
            return None;
        }
        element.record()?.text()
    })
}

/// A list to scroll to a key's row (`Reveal`, `ScrollTo`), and what then.
///
/// Scrolling a list view far binds the rows of the new place (about two hundred, in
/// `scroll_to` itself) and the next layout measures and places them: one frame of the
/// list's own work, as long as several others. Done in the update phase of the frame
/// that asked (the second of a navigation, which maps the page and is libadwaita's
/// busiest after the first) that frame missed its refresh. So the element stays part of
/// its page, and the list is scrolled right after a frame is drawn that left at least
/// half its refresh free (or after [`SCROLL_HOLD`] frames): the rows are bound in the
/// rest of that refresh, between frames, and laid out in the next one, which has
/// nothing else to do. The flight then starts from where the page drew the element.
struct Scroll {
    list: gtk::Widget,
    position: u32,
    request: Request,
    case: Case,
    /// Frames drawn since it was asked for.
    frames: u32,
}

struct ScrollHooks {
    clock: gdk::FrameClock,
    handlers: [glib::SignalHandlerId; 2],
    began: std::rc::Rc<std::cell::Cell<i64>>,
}

/// The pictures kept for the elements of one layer (each element holds its own; see
/// [`SharedPicture`]).
///
/// A picture is good for as long as the element's content is drawn the same (GTK keeps
/// a widget's render node until something in it is drawn again), at the same size and
/// scale: the way back after a flight, and the next flight after that, cost no
/// rendering. Taking one is a rendering into a texture: a millisecond or two with GTK's
/// GPU renderers, and tens of milliseconds for the first one a renderer ever makes (it
/// builds what it needs to render off screen then). So:
///
/// - the first is taken when nothing moves (after the first flight has landed, or when
///   an element that always flies as a picture, or a container, shows up): `primed`;
/// - content with text that flew live is taken after it has landed, one picture per
///   frame with a pause between, for the way back (`warm`);
/// - on the way, a frame takes pictures for [`TAKE_BUDGET`] at most; elements whose
///   turn hasn't come fly live meanwhile.
#[derive(Default)]
pub(crate) struct Pictures {
    /// The elements that have one, the one used longest ago first.
    kept: Vec<glib::WeakRef<SharedElement>>,
    /// Taken, and drawn from one that was there, in all.
    takes: u64,
    hits: u64,
    /// The renderer has made one before.
    primed: bool,
    /// Elements to take one of when nothing moves.
    warm: Vec<glib::WeakRef<SharedElement>>,
    warm_scheduled: bool,
    /// Elements to make the renderer's first picture of (one of them) when nothing moves.
    prime: Vec<glib::WeakRef<SharedElement>>,
    /// What this frame has spent taking them (seconds), and how many it took.
    spent: f64,
    taken_now: u32,
}

impl Pictures {
    fn new_frame(&mut self) {
        self.spent = 0.0;
        self.taken_now = 0;
    }

    fn may_take(&self) -> bool {
        self.taken_now == 0 || self.spent < TAKE_BUDGET
    }

    /// `element`'s picture was used (or just taken): it is the last to go.
    fn used(&mut self, element: &SharedElement) {
        self.kept.retain(|e| e.upgrade().is_some_and(|e| &e != element));
        self.kept.push(element.downgrade());
    }

    /// Take a picture of `element` (`now` is its content's recording as of this frame).
    fn take(&mut self, element: &SharedElement, now: &Content) -> Option<Content> {
        let begun = std::time::Instant::now();
        let picture = element.take_picture(now);
        self.spent += begun.elapsed().as_secs_f64();
        self.taken_now += 1;
        picture.as_ref()?;
        self.takes += 1;
        self.primed = true;
        self.used(element);
        // Within the memory they may take: the ones used longest ago go.
        let mut total: usize = self.kept.iter().filter_map(|e| e.upgrade()).map(|e| e.picture_bytes()).sum();
        while total > PICTURES_MAX && self.kept.len() > 1 {
            if let Some(oldest) = self.kept.remove(0).upgrade() {
                total -= oldest.picture_bytes();
                oldest.drop_picture();
            }
        }
        picture
    }

    /// A picture of a recording whose element is gone, rendered with `layer`'s renderer.
    fn take_of(&mut self, layer: &TransitionLayer, content: &Content) -> Option<Content> {
        let (node, size) = (&content.node, &content.size);
        let scale = layer.native()?.surface()?.scale();
        if size.0 * scale > PICTURE_MAX || size.1 * scale > PICTURE_MAX {
            return None;
        }
        let begun = std::time::Instant::now();
        let picture = crate::picture::of_node(layer.upcast_ref(), node, *size, Some(picture_seen(*size)));
        self.spent += begun.elapsed().as_secs_f64();
        self.taken_now += 1;
        let picture = picture?;
        self.takes += 1;
        self.primed = true;
        Some(Content::of_picture(picture, *size).with_text_of(content))
    }

    /// `element` is one to make the renderer's first picture of, when nothing moves.
    fn prime_later(&mut self, element: &SharedElement) {
        if !self.prime.iter().any(|e| e.upgrade().as_ref() == Some(element)) {
            self.prime.push(element.downgrade());
        }
    }

    /// Whether pictures wait to be taken when nothing moves.
    fn waiting(&self) -> bool {
        !self.warm.is_empty() || (!self.primed && !self.prime.is_empty())
    }

    /// `element` gets a picture when nothing moves.
    fn warm_later(&mut self, element: &SharedElement) {
        if !self.warm.iter().any(|e| e.upgrade().as_ref() == Some(element)) {
            self.warm.push(element.downgrade());
        }
    }
}

/// What a flying end draws in this frame: its content live, or a picture of it (and
/// whether it is one). `eager`: content with text gets its picture now, without a frame
/// of looking whether it stays the same first.
fn flown(end: &mut End, frozen: &mut Option<Content>, pictures: &mut Pictures, layer: &TransitionLayer, eager: bool) -> Option<(Content, bool)> {
    if let Some(picture) = frozen {
        return Some((picture.clone(), true));
    }
    let live = end.record()?;
    let element = end.element.upgrade().filter(|_| end.live);
    let policy = element.as_ref().map_or(end.policy, |e| e.picture());
    if policy == SharedPicture::Never {
        return Some((live, false));
    }
    let always = policy == SharedPicture::Always;
    let picture = match &element {
        Some(element) => {
            let steady = element.steady(&live.node);
            match element.warm_picture(&live) {
                Some(picture) => {
                    pictures.hits += 1;
                    pictures.used(element);
                    Some(picture)
                }
                // None to hand. One that is always a picture takes it now; text is taken
                // on the way only if that can't make a frame late (the renderer has done
                // it before, this frame has time left) and the content isn't drawn anew
                // every frame.
                None if (always || (pictures.primed && (steady || eager) && element.has_text(&live.node))) && pictures.may_take() => pictures.take(element, &live),
                None => None,
            }
        }
        // Its element is gone: what was recorded of it is all there will be, so one
        // picture lasts the flight. The one it had, or one rendered from the recording.
        None => {
            let picture = match end.picture.take() {
                Some(picture) => {
                    pictures.hits += 1;
                    Some(picture)
                }
                None if (always || (pictures.primed && draws_text(&live.node, 0))) && pictures.may_take() => pictures.take_of(layer, &live),
                None => None,
            };
            // (Asked once: a recording that doesn't change has nothing new to say.)
            if picture.is_none() && !(always && !pictures.may_take()) {
                end.policy = SharedPicture::Never;
            }
            *frozen = picture.clone();
            picture
        }
    };
    if element.is_some() {
        // Should its element go away before it lands (its page is hidden a frame or
        // two early), it goes on with what it drew last; nothing new is rendered then.
        end.picture = picture.clone();
        end.policy = if picture.is_some() { policy } else { SharedPicture::Never };
    }
    match picture {
        Some(picture) => {
            if always {
                *frozen = Some(picture.clone());
            }
            Some((picture, true))
        }
        None => Some((live, false)),
    }
}

/// Following a navigation view (`AdwNavigationView`, found by its type name: the library
/// doesn't link libadwaita).
///
/// The view has no public progress. What it has: during a push, a pop or a swipe both
/// pages are mapped children of the view, the lower one first; the upper one is slid
/// with an allocation transform, from the view's width (pushed: in from the edge) to 0,
/// or the other way (popped, swiped back). So in the layer's snapshot `1 − |offset| /
/// width` of the upper page is how much of it is in, this frame: 0 → 1 for a push, 1 → 0
/// for a pop, wherever the fingers are for a swipe. One page left means it is over, and
/// which page says how it ended.
///
/// When the view turns a transition around (a pop in the middle of a push), libadwaita
/// finishes the running animation at once and starts the new one from its end: the page
/// jumps (about one and a half steps on, then back). The elements don't: when the view's
/// visible page changes, every element goes on from where it was drawn, with its speed
/// (the flight's carry), and meets the page's progress again within the transition. A
/// swipe let go past its point changes the visible page too (to the one it heads for,
/// for the first time), but the page carries on from under the fingers, standing still
/// or speeding up as libadwaita's spring takes over, and the elements stay with it. (By
/// how far it moves, that frame can't be told from a turn: which page it shows can.)
///
/// **A container transform that is the whole upper page** takes the place of the slide:
/// where the view draws the upper page (nothing but its background while its content
/// flies), the layer draws the lower page, which the view cuts off there, and the view's
/// own shade and edge shadow are left out meanwhile (see [`backdrop`] and
/// [`Nav::hush`]). What is seen is the box opening out of the lower page, whole under
/// the scrim, not a blank page sliding in behind it.
#[derive(Default)]
pub(crate) struct Nav {
    /// The widget the app named, and the navigation view found at or under it.
    widget: glib::WeakRef<gtk::Widget>,
    view: glib::WeakRef<gtk::Widget>,
    /// The page that was shown when nothing moved last.
    current: glib::WeakRef<gtk::Widget>,
    run: Option<NavRun>,
    /// The view's own decorations of a slide that are left out while a container
    /// transform takes its place, and how opaque each was.
    hushed: Vec<(glib::WeakRef<gtk::Widget>, f64)>,
    /// The view's pages whose `hiding` is watched (see [`nav_hiding`]).
    watched: Vec<(glib::WeakRef<gtk::Widget>, glib::SignalHandlerId)>,
    /// What `resolve` said when the pop began, before its first frame, about keys the
    /// page that leaves has alone, and the page shown next (see [`nav_hiding`]).
    early: Vec<(SharedKey, Resolve, glib::WeakRef<gtk::Widget>)>,
    /// Keys asked about ahead of the way back from the page at rest (see
    /// [`nav_prepare`]).
    prepared: Vec<Prepared>,
    /// The registry's generation and the page at rest when they were last looked at
    /// ahead of the way back.
    prepare_seen: Option<(u64, glib::WeakRef<gtk::Widget>)>,
    /// A look ahead of the way back is scheduled.
    prepare_scheduled: bool,
}

/// A key asked about ahead of the way back from the page at rest ([`nav_prepare`]).
struct Prepared {
    key: SharedKey,
    /// What was said (`None` for `Wait`, asked again on the way back), until the way back
    /// takes it.
    said: Option<Resolve>,
    /// The page at rest.
    page: glib::WeakRef<gtk::Widget>,
    /// The scroll positions of the list the answer scrolled, before and after: put back
    /// if the answer is another when the way back begins ([`nav_recheck`]).
    scrolled: Vec<(gtk::Adjustment, f64, f64)>,
}

/// One transition of the navigation view being followed.
struct NavRun {
    view: gtk::Widget,
    lower: gtk::Widget,
    upper: gtk::Widget,
    /// Towards the upper page (a push): the progress is how much of it is in. Otherwise
    /// (a pop, a swipe back) how much of it is out.
    to_upper: bool,
    transition: SharedTransition,
    /// When it was first seen (the clock's time).
    since: f64,
    /// The upper page has been seen away from its resting place.
    seen_offset: bool,
    /// The pages don't slide (the self-check): the progress runs on its own curve.
    own: bool,
    /// The registry as it was when the keys were last paired.
    generation: Option<u64>,
    /// The view's visible page as last seen.
    visible: Option<gtk::Widget>,
    /// The page it is heading for has been the visible page. (A push or a pop shows it
    /// from the start; a swipe shows it when it is let go far enough or fast enough.)
    reached: bool,
    /// Frames it has been followed for.
    frames: u32,
    /// Keys on the page it leaves only, that the layer has asked about.
    asked: std::collections::HashSet<SharedKey>,
}

thread_local! {
    /// A test's stand-in for a navigation view that doesn't slide its pages.
    static NAV_BLIND: Cell<bool> = const { Cell::new(false) };
}

/// For tests: follow navigation views as if they never slid their pages (what the
/// self-check is for).
#[doc(hidden)]
pub fn set_nav_blind(on: bool) {
    NAV_BLIND.set(on);
}

/// How long a navigation transition may show no slide before the elements stop waiting
/// for one and run on their own curve (seconds).
const NAV_SELF_CHECK: f64 = 0.12;

fn type_named(name: &str) -> Option<glib::Type> {
    glib::Type::from_name(name)
}

/// The mapped pages of a navigation view, in drawing order (the upper one last).
fn nav_pages(view: &gtk::Widget) -> Vec<gtk::Widget> {
    let Some(page_type) = type_named("AdwNavigationPage") else { return Vec::new() };
    let mut pages = Vec::new();
    let mut child = view.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        if c.type_().is_a(page_type) && c.is_mapped() {
            pages.push(c);
        }
    }
    pages
}

impl Nav {
    pub(crate) fn set_widget(&mut self, widget: Option<&gtk::Widget>) {
        self.widget.set(widget);
        self.view.set(None);
        self.current.set(None);
        self.unwatch();
    }

    /// Watch the `hiding` of every page of `view` (see [`nav_hiding`]).
    fn watch(&mut self, layer: &TransitionLayer, view: &gtk::Widget) {
        self.watched.retain(|(page, _)| page.upgrade().is_some());
        let Some(page_type) = type_named("AdwNavigationPage") else { return };
        let mut child = view.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if !c.type_().is_a(page_type) || self.watched.iter().any(|(page, _)| page.upgrade().as_ref() == Some(&c)) {
                continue;
            }
            let handler = c.connect_local(
                "hiding",
                false,
                glib::clone!(
                    #[weak]
                    layer,
                    #[weak]
                    c,
                    #[upgrade_or]
                    None,
                    move |_| {
                        nav_hiding(&layer, &c);
                        None
                    }
                ),
            );
            self.watched.push((c.downgrade(), handler));
        }
    }

    fn unwatch(&mut self) {
        for (page, handler) in self.watched.drain(..) {
            if let Some(page) = page.upgrade() {
                page.disconnect(handler);
            }
        }
        self.early.clear();
        self.prepared.clear();
        self.prepare_seen = None;
    }

    /// The navigation view to follow: the widget itself, or one just under it (a
    /// collapsed `AdwNavigationSplitView` keeps its pages in a navigation view of its
    /// own).
    fn view(&mut self) -> Option<gtk::Widget> {
        let widget = self.widget.upgrade()?;
        let view_type = type_named("AdwNavigationView")?;
        if widget.type_().is_a(view_type) {
            return Some(widget);
        }
        if let Some(view) = self.view.upgrade()
            && view.is_mapped()
            && view.is_ancestor(&widget)
        {
            return Some(view);
        }
        // Not through pages: what a page holds is the app's.
        fn find(widget: &gtk::Widget, view_type: glib::Type, depth: u32) -> Option<gtk::Widget> {
            let mut child = widget.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                if !c.is_mapped() {
                    continue;
                }
                if c.type_().is_a(view_type) {
                    return Some(c);
                }
                if depth > 0
                    && type_named("AdwNavigationPage").is_none_or(|t| !c.type_().is_a(t))
                    && let Some(found) = find(&c, view_type, depth - 1)
                {
                    return Some(found);
                }
            }
            None
        }
        let found = find(&widget, view_type, 2);
        self.view.set(found.as_ref());
        found
    }

    /// Leave out (`on`) what the view draws around a sliding page: the shade over the
    /// lower page, the shadow at the upper page's edge, the border and outline of high
    /// contrast. libadwaita draws them with children of the view that aren't pages
    /// (CSS nodes `dimming`, `shadow`, `border`, `outline`) and sets how opaque they
    /// are whenever it lays out a frame of the slide, so this is said again in every
    /// frame, after layout; a libadwaita without them is left alone. Off again: each is
    /// as opaque as it was.
    fn hush(&mut self, on: bool) {
        if !on {
            for (widget, opacity) in self.hushed.drain(..) {
                if let Some(widget) = widget.upgrade()
                    && widget.opacity() == 0.0
                {
                    widget.set_opacity(opacity);
                }
            }
            return;
        }
        let Some(run) = self.run.as_ref() else { return };
        let page_type = type_named("AdwNavigationPage");
        let mut child = run.view.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if page_type.is_some_and(|t| c.type_().is_a(t)) || !matches!(c.css_name().as_str(), "dimming" | "shadow" | "border" | "outline") {
                continue;
            }
            if c.opacity() != 0.0 {
                if !self.hushed.iter().any(|(w, _)| w.upgrade().as_ref() == Some(&c)) {
                    self.hushed.push((c.downgrade(), c.opacity()));
                }
                c.set_opacity(0.0);
            }
        }
    }

    /// Whether the view shows two pages now: a transition to follow.
    fn in_transition(&mut self) -> bool {
        self.view().is_some_and(|view| nav_pages(&view).len() >= 2)
    }
}

impl Shared {
    pub(crate) fn register(&mut self, key: &SharedKey, element: &SharedElement) {
        let list = self.elements.entry(key.clone()).or_default();
        list.retain(|e| e.upgrade().is_some_and(|e| &e != element));
        list.push(element.downgrade());
        self.generation += 1;
        if primes(element) && !self.pictures.primed {
            self.pictures.prime_later(element);
        }
    }

    /// List `element`, mapped without a key, or take it off the list.
    pub(crate) fn list_unkeyed(&mut self, element: &SharedElement, listed: bool) {
        self.unkeyed.retain(|e| e.upgrade().is_some_and(|e| &e != element));
        if listed {
            self.unkeyed.push(element.downgrade());
        }
    }

    pub(crate) fn unregister(&mut self, key: &SharedKey, element: &SharedElement) {
        self.generation += 1;
        if let Some(list) = self.elements.get_mut(key) {
            list.retain(|e| e.upgrade().is_some_and(|e| &e != element));
            if list.is_empty() {
                self.elements.remove(key);
            }
        }
    }

    /// Whether each element registered with `key` leaves a gap now: it has `leave-gap`,
    /// and another mapped element with the key doesn't (and isn't inside it).
    fn gaps(&self, key: &SharedKey) -> Vec<(SharedElement, bool)> {
        let there = self.elements(key);
        let all = self.elements.get(key).map(|l| l.iter().filter_map(|e| e.upgrade()).collect::<Vec<_>>()).unwrap_or_default();
        all.into_iter()
            .map(|e| {
                let gap = e.leave_gap() && e.is_there() && there.iter().any(|o| o != &e && !o.leave_gap() && !o.is_under(&e));
                (e, gap)
            })
            .collect()
    }

    /// The mapped elements with `key`.
    fn elements(&self, key: &SharedKey) -> Vec<SharedElement> {
        self.elements.get(key).map(|l| l.iter().filter_map(|e| e.upgrade()).filter(|e| e.is_there()).collect()).unwrap_or_default()
    }

    pub(crate) fn is_ticking(&self) -> bool {
        self.tick.is_some()
    }

    fn is_idle(&self) -> bool {
        self.transitions.is_empty() && self.flights.is_empty() && self.scrolls.is_empty() && self.dialogs.runs.is_empty()
    }

    /// Every flight of `transition` goes on from where it is drawn, with its speed (what
    /// drives its progress changed).
    fn rebase(&mut self, transition: &SharedTransition) {
        for flight in self.flights.iter_mut().filter(|f| &f.transition == transition && f.stage == Stage::Flying) {
            if flight.drawn.is_some() {
                flight.adopt = Some(flight.adoption());
            }
        }
    }

    fn drop_carries(&mut self, transition: &SharedTransition) {
        for flight in self.flights.iter_mut().filter(|f| &f.transition == transition) {
            flight.carry = None;
            flight.mix_carry = None;
            flight.adopt = None;
        }
    }

    pub(crate) fn flight_info(&self) -> Vec<FlightInfo> {
        self.flights
            .iter()
            .map(|f| FlightInfo {
                key: f.key.clone(),
                rect: f.drawn_rect(),
                source: f.source.rect,
                target: f.target.as_ref().map(|t| t.rect),
                progress: f.progress,
                stage: match f.stage {
                    Stage::Waiting => "waiting",
                    Stage::Flying => "flying",
                    Stage::Fading(_) => "fading",
                },
                crossfade: f.crossfade,
                as_picture: f.from_picture,
                bounds: f.container.is_some() && !f.crossfade,
                openness: f.openness(f.mix_now().clamp(0.0, 1.0)),
                to_place: f.target.as_ref().is_some_and(|t| t.place_only),
                lost: f.lost.is_some(),
                clip: f.clip(Rect::new(0.0, 0.0, f64::MAX / 4.0, f64::MAX / 4.0)),
                in_window: f.in_dialog(),
                beneath: f.beneath.is_some(),
                glyphs: glyphs_way(f, f.drawn_rect()).map(|(r, _)| r),
                time: f.drawn.map_or(0.0, |(_, t)| t),
            })
            .collect()
    }

    pub(crate) fn n_registered(&self, key: &SharedKey) -> usize {
        self.elements(key).len()
    }

    /// Pictures taken, and frames drawn from one that was already there.
    pub(crate) fn picture_counts(&self) -> (u64, u64) {
        (self.pictures.takes, self.pictures.hits)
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
        // (A navigation's is over when the navigation is: an element may join it late,
        // when the list has been scrolled to its row.)
        let followed = self.nav.run.as_ref().map(|run| &run.transition);
        let dialogs = &self.dialogs.runs;
        let mut done = Vec::new();
        self.transitions.retain(|t| {
            let imp = t.imp();
            if imp.phase.get() != Phase::Running || flights.iter().any(|f| &f.transition == t) || followed == Some(t) || dialogs.iter().any(|r| &r.transition == t && !r.released) {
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
        imp.beneath.borrow_mut().clear();
        let committed = committed.unwrap_or_else(|| imp.committed.get());
        self.events.push(Event::Finished(transition.clone(), committed));
    }
}

/// Every element registered with `key` in `layer` leaves a gap or not, as another
/// element has the key now or not (see `SharedElement`'s `leave-gap`). Asked when an
/// element with the key comes or goes, takes or leaves it, or its `leave-gap` changes.
/// (A gap that a flight's target takes over draws nothing until the flight lands: the
/// row that a pane closes into is drawn again when the pane is there.)
pub(crate) fn refresh_gaps(layer: &TransitionLayer, key: &SharedKey) {
    let gaps = layer.imp().shared.borrow().gaps(key);
    for (element, gap) in gaps {
        element.set_gap(gap);
    }
}

/// Whether `element` is on its way out: under a `GtkStack` page that isn't the visible
/// child any more (still mapped while the stack's own transition runs), or in a
/// `GtkRevealer` that is closing.
fn is_outgoing(element: &SharedElement, layer: &TransitionLayer) -> bool {
    let Some(mut widget) = element.tree_widget() else { return true };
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

/// Whether a flight can be drawn to or from `element`: anywhere but in a dialog, and in a
/// dialog when its window has the hook ([`TransitionLayer::snapshot_window`]).
fn reachable(element: &SharedElement, layer: &TransitionLayer) -> bool {
    let Some(widget) = element.tree_widget() else { return true };
    crate::adw_runtime::dialog_of(&widget).is_none() || layer.root().is_some_and(|r| TransitionLayer::has_window_hook(r.upcast_ref()))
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
            self.imp().clock_now.set(shared.clock.tick(&frame_clock));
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
    if layer.imp().shared.try_borrow_mut().is_err() {
        // From inside the layer's frame (a widget's drawing it records): what is shown
        // can't be captured now, and the change is made in this frame. As with
        // animations off, it is over: right after the drawing.
        imp.keys.replace(Vec::new());
        let t = transition.clone();
        layer.imp().later(move |layer| {
            layer.imp().shared.borrow_mut().finished(&t, Some(true));
            layer.schedule_flush();
        });
        return transition;
    }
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
        let all: Vec<SharedElement> = shared.elements.keys().filter(|k| wanted(k)).flat_map(|key| shared.elements(key)).collect();
        for key in shared.elements.keys().filter(|k| wanted(k)) {
            for element in shared.elements(key) {
                if let Some(rect) = element.bounds_in(layer) {
                    // (A change in this turn of the main loop may have left it waiting
                    // for its layout.)
                    element.lay_out_now();
                    let content = element.record();
                    let parts: Vec<SharedElement> = all.iter().filter(|e| *e != &element && e.is_under(&element)).cloned().collect();
                    let holed = (!parts.is_empty()).then(|| element.record_without(&parts)).flatten().map(|c| (c, parts.iter().filter_map(|e| e.shared_key()).collect()));
                    let policy = element.picture();
                    let picture = content.as_ref().filter(|_| policy != SharedPicture::Never).and_then(|c| element.warm_picture(c));
                    captured.push(Capture {
                        key: key.clone(),
                        element: element.downgrade(),
                        rect,
                        content,
                        spec: element.resize_spec(),
                        picture,
                        policy,
                        container: element.container_look(),
                        radius: element.radius(),
                        motion: element.motion_in(layer),
                        holed,
                    });
                }
            }
        }
        let interrupted = shared
            .flights
            .iter()
            .filter(|f| wanted(&f.key))
            .filter_map(|f| {
                let target = f.target.as_ref()?;
                // A container transform draws each end's own content: what goes on is
                // what was drawn of its target in its last frame, or, if nothing was
                // (that end hadn't faded in yet, or it was still held at its source),
                // that end's content as it is now. One content moved and scaled goes on
                // with what it drew.
                let container = f.container.or(target.container).or(f.source.container).is_some();
                let drawn = f.last_content.clone().filter(|_| !container || f.stage == Stage::Flying);
                let now = || {
                    let element = target.element.upgrade()?;
                    captured.iter().find(|c| c.element.upgrade().as_ref() == Some(&element)).and_then(|c| Some((c.content.clone()?, c.spec)))
                };
                let (content, spec) = match drawn {
                    Some((content, spec)) => (Some(content), spec),
                    None if container => match now().or_else(|| Some((target.content.clone()?, target.spec))) {
                        Some((content, spec)) => (Some(content), spec),
                        None => (f.source.content.clone(), f.source.spec),
                    },
                    None => (f.source.content.clone(), f.source.spec),
                };
                Some(Interrupted {
                    key: f.key.clone(),
                    drawn: f.drawn_rect(),
                    velocity: f.velocity(),
                    content,
                    spec,
                    target: target.element.clone(),
                    target_rect: target.rect,
                    container: target.container,
                    radius: target.radius,
                    mix: f.mix_now(),
                    mix_velocity: f.mix_velocity(),
                    glyphs: target.glyphs(),
                })
            })
            .collect();
        // What the elements without a key show (in `Bounds` mode: the ends of a
        // container transform), for the one that takes a key now; and what is drawn
        // under the flights this one takes over from.
        let mut beneath: Vec<Beneath> = shared
            .unkeyed
            .iter()
            .filter_map(|e| e.upgrade())
            .filter(|e| e.container_look().is_some() && e.is_there())
            .filter_map(|e| {
                e.lay_out_now();
                Some(Beneath { rect: e.bounds_in(layer)?, content: e.record()?, element: e.downgrade() })
            })
            .collect();
        beneath.extend(shared.flights.iter().filter(|f| wanted(&f.key)).filter_map(|f| f.beneath.clone()));
        imp.beneath.replace(beneath);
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
    // (In the order the app named them, if it did: the order the flights are drawn in,
    // see [`parts_of`].)
    for key in asked.iter().flatten().chain(captured.iter().map(|c| &c.key)).chain(interrupted.iter().map(|i| &i.key)) {
        if !keys.contains(key) {
            keys.push(key.clone());
        }
    }
    let mut flying = Vec::new();
    // (Sources captured with holes where their parts were: which look they fly with is
    // known once every key has its flight.)
    let mut holed: Vec<(SharedKey, Content, Vec<SharedKey>)> = Vec::new();
    // (The elements whose content at the start flies from where they were.)
    let mut flown_from: Vec<SharedElement> = Vec::new();
    for key in keys {
        let there: Vec<SharedElement> = shared.elements(&key);
        let before: Vec<&Capture> = captured.iter().filter(|c| c.key == key).collect();
        let was_captured = |e: &SharedElement| before.iter().any(|c| c.element.upgrade().as_ref() == Some(e));
        let incoming = |e: &&SharedElement| !is_outgoing(e, layer) && reachable(e, layer);
        let old = interrupted.iter().find(|i| i.key == key);

        // The source: what was flying (it carries on from where it is drawn), else an
        // element that was there and is gone or on its way out.
        let (source, adopt, target) = if let Some(old) = old {
            let leaving = old.target.upgrade();
            let target = there.iter().filter(incoming).find(|e| Some(*e) != leaving.as_ref()).cloned();
            let rect = before.iter().find(|c| c.element.upgrade() == leaving && leaving.is_some()).map_or(old.target_rect, |c| c.rect);
            // (What it drew last is what it goes on with, picture or not.)
            let source = End {
                element: old.target.clone(),
                rect,
                content: old.content.clone(),
                spec: old.spec,
                live: false,
                picture: None,
                policy: SharedPicture::Never,
                container: old.container,
                radius: old.radius,
                page: None,
                scroller: Vec::new(),
                clip: None,
                place_only: false,
                anchor: None,
                searching: None,
                motion: None,
                glyphs_at: Some(old.glyphs),
                sheet: None,
            };
            // (Its new source is what it was flying to: it looks like its new target
            // as much as it didn't look like the old one.)
            let adopt = Adopt { rect: old.drawn, velocity: old.velocity, mix: 1.0 - old.mix, mix_velocity: -old.mix_velocity, since: None };
            (Some(source), Some(adopt), target)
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
            if let Some((content, parts)) = capture.and_then(|c| c.holed.clone()) {
                holed.push((key.clone(), content, parts));
            }
            if let Some(element) = capture.and_then(|c| c.element.upgrade()) {
                flown_from.push(element);
            }
            let source = capture.map(|c| {
                // Still shown (a stack's own transition keeps the old page mapped):
                // measured on. What was captured is its content from then on otherwise,
                // and so it is for an element that has another key by now (a pane that
                // shows another item: it leaves the old key as it was at the start, and
                // what it shows now is the new key's).
                let live = c.element.upgrade().is_some_and(|e| e.is_placed() && e.shared_key().as_ref() == Some(&key));
                End {
                    element: c.element.clone(),
                    rect: c.rect,
                    content: c.content.clone(),
                    spec: c.spec,
                    live,
                    picture: c.picture.clone(),
                    policy: c.policy,
                    container: c.container,
                    radius: c.radius,
                    page: None,
                    scroller: c.element.upgrade().as_ref().map(scroller_of).unwrap_or_default(),
                    clip: None,
                    place_only: false,
                    anchor: None,
                    searching: None,
                    motion: c.motion,
                    glyphs_at: None,
                    sheet: None,
                }
            });
            (source, None, target)
        };
        let Some(source) = source else { continue };
        // (Out of a dialog only with the window's hook to draw it.)
        if source.element.upgrade().is_some_and(|e| !reachable(&e, layer)) {
            continue;
        }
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
        let mut flight = Flight::new(key.clone(), transition.clone(), source, target, adopt);
        if flight.target.is_none() {
            flight.asked = true;
            shared.requests.push(Request { key: key.clone(), transition: transition.clone(), page: None, source: None, quiet: false });
        }
        flight.hold();
        shared.flights.push(flight);
        flying.push(key);
    }
    // A source that is gone (or has another key by now) and whose parts all fly too is
    // drawn with holes where they were, as one still shown is: they are drawn on their
    // own way, not twice. (A part that doesn't fly stays in its picture.)
    for (key, content, parts) in holed {
        if !parts.iter().all(|part| shared.flights.iter().any(|f| &f.key == part && &f.transition == transition)) {
            continue;
        }
        if let Some(flight) = shared.flights.iter_mut().find(|f| f.key == key && &f.transition == transition) {
            flight.source.content = Some(content);
            flight.source.picture = None;
        }
    }
    // What an element showed before it took a key it is the target of now, unless that
    // flies itself, is drawn in its place under the flights (see [`Beneath`]).
    for beneath in imp.beneath.take() {
        let Some(element) = beneath.element.upgrade().filter(|e| !flown_from.contains(e) && e.container_look().is_some()) else { continue };
        let target_is = |f: &Flight| f.target.as_ref().is_some_and(|t| t.element.upgrade().as_ref() == Some(&element));
        if let Some(flight) = shared.flights.iter_mut().find(|f| &f.transition == transition && f.beneath.is_none() && target_is(f)) {
            flight.beneath = Some(beneath);
        }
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
    let following = {
        let mut shared = imp.shared.borrow_mut();
        let can_follow = can_follow_dialogs(layer);
        let following = shared.nav.run.is_some() || (shared.nav.widget.upgrade().is_some() && shared.nav.in_transition()) || shared.dialogs.busy(can_follow);
        if !can_follow {
            shared.dialogs.note_rest();
        }
        if !following {
            // The page that rests now is where the next navigation starts from.
            if shared.nav.widget.upgrade().is_some()
                && let Some(view) = shared.nav.view()
            {
                let page = nav_pages(&view).pop();
                shared.nav.current.set(page.as_ref());
                nav_prepare_later(&mut shared, layer);
            }
            if shared.is_idle() {
                shared.backdrop = None;
                shared.nav.hush(false);
                return;
            }
        }
        following
    };
    if following {
        // Time has to run from this frame on (it is the first to show the navigation).
        layer.ensure_shared_tick(true);
    }
    let mut guard = imp.shared.borrow_mut();
    let shared = &mut *guard;
    let now = shared.clock.now();
    let unpaced = shared.clock.unpaced_now();
    if following {
        nav_frame(shared, layer, now);
        dialog_frame(shared, layer, now);
    }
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
            let found = shared.elements(&key).into_iter().find(|e| Some(e) != source.as_ref() && !is_outgoing(e, layer) && reachable(e, layer));
            if let Some(element) = found {
                let rect = element.bounds_in(layer).unwrap_or(shared.flights[n].source.rect);
                shared.flights[n].target = Some(End::of(&element, rect));
                shared.flights[n].hold();
            }
        }
        let flight = &mut shared.flights[n];
        let waited = wall - flight.waiting_since.max(flight.transition.imp().begun.get()) >= timeout;
        let target = flight.target.as_ref().and_then(|t| t.element.upgrade());
        let ready = flight.target.as_ref().is_some_and(|t| t.place_only) || target.as_ref().is_some_and(|e| e.is_placed() && e.shared_key().as_ref() == Some(&key));
        let postponed = target.as_ref().is_some_and(|e| e.postponed());
        if ready && (!postponed || waited) {
            take_off(flight, layer, now);
        } else if waited {
            // It never came: the picture held at the source fades out there.
            flight.stage = Stage::Fading(now);
        }
    }
    // Both ends are measured. An end that had its element until now and whose screen is
    // still shown lost it to the list it is in (its row shows another item now, or is
    // gone): the key is looked for again, by name and item, never by widget. Found in
    // another element, the flight goes on to that one from where it is drawn. A target
    // that isn't found is asked about ([`answer`]).
    let mut requests = Vec::new();
    for n in 0..shared.flights.len() {
        let key = shared.flights[n].key.clone();
        {
            let flight = &mut shared.flights[n];
            let source_was = flight.source.live;
            flight.source.measure(&key, layer);
            if flight.source.live {
                flight.source.motion = flight.source.element_with(&key).and_then(|e| e.motion_in(layer));
            } else if source_was {
                flight.lost_moving_source(now);
            }
            if source_was && !flight.source.live && flight.source.page.is_some() && flight.source.side_shown() {
                flight.source.searching = Some(wall + timeout);
            }
            // A target that is waited for may not be laid out yet: it is measured when
            // the flight takes off.
            if flight.stage != Stage::Waiting
                && let Some(target) = flight.target.as_mut()
            {
                let was = target.live;
                target.measure(&key, layer);
                if was && !target.live && target.side_shown() {
                    target.searching = Some(wall + timeout);
                }
            }
        }
        for is_target in [false, true] {
            let flight = &shared.flights[n];
            let (end, other) = if is_target { (flight.target.as_ref(), Some(&flight.source)) } else { (Some(&flight.source), flight.target.as_ref()) };
            let Some(end) = end else { continue };
            let Some(until) = end.searching else { continue };
            let shown = end.side_shown();
            let other = other.and_then(|e| e.element.upgrade());
            let page = end.page.as_ref().and_then(|(page, _)| page.upgrade());
            let found = shown
                .then(|| {
                    shared.elements(&key).into_iter().find(|e| {
                        Some(e) != other.as_ref()
                            && e.is_placed()
                            && match &page {
                                Some(page) => e.is_under(page),
                                None => !is_outgoing(e, layer),
                            }
                    })
                })
                .flatten();
            let flight = &mut shared.flights[n];
            let flying = flight.stage == Stage::Flying && flight.drawn.is_some();
            let from = flight.adoption_at(now);
            let Some(end) = (if is_target { flight.target.as_mut() } else { Some(&mut flight.source) }) else { continue };
            match found {
                Some(element) => {
                    end.element = element.downgrade();
                    end.live = true;
                    end.searching = None;
                    end.place_only = false;
                    end.anchor = None;
                    end.scroller = scroller_of(&element);
                    end.clip = None;
                    end.measure(&key, layer);
                    flight.lost = None;
                    if flying {
                        flight.adopt = Some(from);
                    }
                    flight.hold();
                }
                None if !shown => end.searching = None,
                None if is_target => {
                    let waited = wall >= until;
                    if waited {
                        end.searching = None;
                    }
                    if waited || !std::mem::replace(&mut flight.asked, true) {
                        let page = flight.target.as_ref().and_then(|t| t.page.clone());
                        requests.push(Request { key: key.clone(), transition: flight.transition.clone(), page, source: None, quiet: waited });
                    }
                }
                None if wall >= until => end.searching = None,
                None => {}
            }
        }
    }
    shared.requests.append(&mut requests);
    for flight in shared.flights.iter_mut() {
        let progress = flight.transition.progress_at(now);
        flight.progress = progress;
        let (rect, mix) = if flight.stage == Stage::Flying && flight.target.is_some() {
            let base = flight.base(progress);
            if let Some(adopt) = flight.adopt.take() {
                let curve = flight.transition.curve();
                // (What it carries is the difference to its base: so is its speed. From
                // a moment before this frame: from its base then.)
                let speed = flight.transition.speed_at(now);
                let (start, from, from_base) = match adopt.since {
                    Some((at, then)) => (at.min(now), then, flight.base(then)),
                    None => (now, progress, base),
                };
                let v = flight.base_velocity(from, speed);
                let velocity = [adopt.velocity[0] - v[0], adopt.velocity[1] - v[1], adopt.velocity[2] - v[2], adopt.velocity[3] - v[3]];
                flight.carry = Some(BoxChannels::moving(curve, start, Rect::default(), minus(adopt.rect, from_base), velocity));
                // (The look never overshoots: a fade has nowhere to go beyond its end.)
                flight.mix_carry = Some(Channel::moving(curve.for_fading(), start, 0.0, (adopt.mix - from) * UNITS, (adopt.mix_velocity - speed) * UNITS));
            }
            let rect = match &flight.carry {
                Some(carry) => plus(base, carry.rect_at(now)),
                None => base,
            };
            (rect, progress + flight.mix_carry.as_ref().map_or(0.0, |c| c.value(now) / UNITS))
        } else {
            flight.adopt.map_or((flight.source.rect, 0.0), |a| (a.rect, a.mix))
        };
        if flight.drawn.is_none_or(|(_, t)| t != now) {
            flight.before = flight.drawn;
            flight.mix_before = flight.mix;
            flight.unpaced[1] = flight.unpaced[0];
        }
        flight.drawn = Some((rect, now));
        flight.unpaced[0] = Some(unpaced);
        flight.mix = Some((mix, now));
    }
    // (Before the view is drawn in this frame.)
    shared.backdrop = backdrop(&shared.nav, &shared.flights, layer);
    let replaces_slide = shared.backdrop.is_some();
    shared.nav.hush(replaces_slide);
}

/// Follow the navigation view for one frame: begin a transition when two of its pages
/// are shown, set its progress from the upper page's offset, end it when one is left.
fn nav_frame(shared: &mut Shared, layer: &TransitionLayer, now: f64) {
    let Some(view) = shared.nav.view() else {
        if let Some(run) = shared.nav.run.take() {
            nav_end(shared, run, None, now);
        }
        return;
    };
    shared.nav.watch(layer, &view);
    let mut pages = nav_pages(&view);
    if pages.len() < 2 {
        let remaining = pages.pop();
        if let Some(run) = shared.nav.run.take() {
            nav_end(shared, run, remaining.as_ref(), now);
        }
        shared.nav.current.set(remaining.as_ref());
        nav_prepare_later(shared, layer);
        return;
    }
    let upper = pages.pop().expect("two pages");
    let lower = pages.pop().expect("two pages");
    let width = (view.width() as f64).max(1.0);
    let offset = if NAV_BLIND.get() { 0.0 } else { page_offset(&upper, &view).0 };
    // How much of the upper page is in.
    let shown = (1.0 - offset.abs() / width).clamp(0.0, 1.0);
    let level = motion::level(layer);
    let visible = view.find_property("visible-page").and_then(|_| view.property::<Option<gtk::Widget>>("visible-page"));
    let mut run = shared.nav.run.take();
    if run.as_ref().is_some_and(|r| r.lower != lower || r.upper != upper)
        && let Some(old) = run.take()
    {
        nav_interrupted(shared, old, now);
    }
    if run.is_none() {
        // With reduced motion libadwaita crossfades its pages (nothing slides, and the
        // elements fade with their pages); with animations off it switches at once.
        // Only a swipe moves then, with the fingers: that is followed.
        if level != MotionLevel::Full && offset == 0.0 {
            return;
        }
        // A push shows the upper page: it is the visible page and wasn't there before.
        // (A swipe back starts with the upper page visible too, but it was the page.)
        let to_upper = visible.as_ref() == Some(&upper)
            && match shared.nav.current.upgrade() {
                Some(current) => current != upper,
                None => shown < 0.5,
            };
        let transition = SharedTransition::new(layer, level);
        let imp = transition.imp();
        imp.followed.set(true);
        // It follows the pages (and the fingers on them): it moves at any motion level.
        imp.sought.set(true);
        imp.phase.set(Phase::Running);
        imp.keys.replace(Vec::new());
        shared.transitions.push(transition.clone());
        shared.events.push(Event::Started(transition.clone()));
        shared.clock.started();
        let reached = visible.as_ref() == Some(if to_upper { &upper } else { &lower });
        run = Some(NavRun { view: view.clone(), lower, upper, to_upper, transition, since: now, seen_offset: false, own: false, generation: None, visible: visible.clone(), reached, frames: 0, asked: Default::default() });
    }
    let mut run = run.expect("a run");
    // (A page that hasn't been seen anywhere but in its place says nothing yet: a push
    // starts with the page out at the edge, so this isn't one that slides. The
    // elements stay at their sources until the self-check below gives up waiting.)
    let progress = if !run.seen_offset && offset == 0.0 {
        0.0
    } else if run.to_upper {
        shown
    } else {
        1.0 - shown
    };
    if run.visible != visible {
        // A swipe let go past its point shows the page it was heading for, for the first
        // time: the page carries on from under the fingers, and the elements with it.
        // Any other change of the visible page is the view turning around (a pop in the
        // middle of a push, or a push again): its page jumps (see `Nav`), and every
        // element goes on from where it was, with its speed, instead.
        let target = if run.to_upper { &run.upper } else { &run.lower };
        let let_go = visible.as_ref() == Some(target) && !run.reached;
        run.reached |= visible.as_ref() == Some(target);
        let old_visible = std::mem::replace(&mut run.visible, visible);
        // In the frame of the turn each element goes on from where it was drawn last,
        // with its speed then, and its carry starts there. That frame is a refresh
        // interval after the last one when it comes on time. One that comes late shows
        // what frames on time would have: the carry started a refresh interval after the
        // last frame and has been at work since, with the page where it was then (the
        // view finished the animation it was running when it turned, and the new one
        // started from that end, from rest, at the last frame's time: libadwaita's
        // page spring). Going on at full speed for all of a late frame would carry it
        // past its end and beyond (a frame 66 ms late: to a height below zero).
        let refresh = layer.frame_clock().map_or(0, |c| c.refresh_info(c.frame_time()).0);
        let refresh = if refresh > 0 { refresh as f64 / 1e6 } else { 1.0 / 60.0 };
        let jumped_to = if (old_visible.as_ref() == Some(&run.upper)) == run.to_upper { 1.0 } else { 0.0 };
        let page_then = Channel::moving(Preset::Navigation.into(), 0.0, (1.0 - jumped_to) * UNITS, jumped_to * UNITS, 0.0).value(refresh) / UNITS;
        for flight in shared.flights.iter_mut().filter(|f| !let_go && f.transition == run.transition && f.stage == Stage::Flying) {
            let (Some((drawn, drawn_at)), Some(_), Some(at)) = (flight.drawn, flight.target.as_ref(), flight.unpaced[0]) else { continue };
            // (On the view's time, as the page moves: see `Flight::frame_gap`.)
            let velocity = flight.velocity();
            let dt = (shared.clock.unpaced_now() - at).max(0.0);
            let late = dt > 1.5 * refresh;
            let step = if late { refresh } else { dt };
            let expected = plus(drawn, Rect::new(velocity[0] * step, velocity[1] * step, velocity[2] * step, velocity[3] * step));
            let mix_velocity = flight.mix_velocity();
            let since = late.then_some((drawn_at + refresh, page_then));
            flight.adopt = Some(Adopt { rect: expected, velocity, mix: flight.mix_now() + mix_velocity * step, mix_velocity, since });
        }
    }
    if offset != 0.0 {
        run.seen_offset = true;
        if std::mem::take(&mut run.own) {
            // The pages slide after all: back to following them, from where it is.
            shared.rebase(&run.transition);
        }
    } else if !run.seen_offset && !run.own && now - run.since > NAV_SELF_CHECK {
        // The self-check: two pages, and nothing slides (a libadwaita that animates its
        // pages another way). The elements go on their own curve.
        run.own = true;
        let curve = run.transition.curve();
        run.transition.imp().driver.replace(Driver::Running(Channel::moving(curve, now, UNITS, 0.0, 0.0)));
    }
    if !run.own {
        run.transition.imp().driver.replace(Driver::Followed(progress));
    }
    run.frames += 1;
    if run.generation != Some(shared.generation) {
        run.generation = Some(shared.generation);
        nav_pair(shared, layer, &mut run, &view);
    }
    shared.nav.run = Some(run);
}

/// A page of the followed view begins to leave (libadwaita's `hiding`). In a pop that is
/// after the view has shown the page that comes (child-visible, mapped) and given the
/// focus back to it, and before it starts its animation, whose clock starts when it
/// does. So the keys that the page that leaves has alone are asked about now, not in the
/// navigation's second frame, and a list that an answer scrolls (`Reveal`, `ScrollTo`,
/// or the app's own scroll with `Wait`) is laid out now: the rows of its new place are
/// bound, measured and placed before the pop's first frame, which delays its start by
/// that much and keeps every frame of it on time (what a postponed return transition is
/// on Android, and the layout before a transition starts on iOS). The answers are kept
/// for the requests of the navigation's first frames ([`answer`]), so nobody is asked
/// twice. Not on the way in, not for a swipe (the page that comes isn't shown yet when
/// it begins; a scroll waits for a frame then, see [`Scroll`]), not in the middle of a
/// navigation, and not with reduced motion or animations off (nothing is asked then).
/// Usually the page that comes was made ready while the page that leaves rested
/// ([`nav_prepare`]), and asked again first ([`nav_recheck`], for a swipe too): its
/// keys are there, or what was said is kept and used here.
fn nav_hiding(layer: &TransitionLayer, leaving: &gtk::Widget) {
    {
        let mut shared = layer.imp().shared.borrow_mut();
        shared.nav.early.clear();
        if shared.nav.run.is_some() || motion::level(layer) != MotionLevel::Full {
            return;
        }
    }
    nav_recheck(layer, leaving);
    let (view, comes, keys) = {
        let mut guard = layer.imp().shared.borrow_mut();
        let shared = &mut *guard;
        let Some(view) = shared.nav.view() else { return };
        if leaving.parent().as_ref() != Some(&view) {
            return;
        }
        let Some(comes) = view.property::<Option<gtk::Widget>>("visible-page") else { return };
        // On the way back the page that comes is under the page that leaves (and shown).
        let under = std::iter::successors(comes.next_sibling(), |w| w.next_sibling()).any(|w| &w == leaving);
        if &comes == leaving || !under || !comes.is_child_visible() || !comes.is_mapped() {
            return;
        }
        let keys: Vec<SharedKey> = shared
            .elements
            .iter()
            .filter(|(key, list)| {
                let on = |page: &gtk::Widget| list.iter().filter_map(|e| e.upgrade()).any(|e| e.is_there() && e.is_under(page));
                !shared.flights.iter().any(|f| &f.key == *key) && on(leaving) && !on(&comes)
            })
            .map(|(key, _)| key.clone())
            .collect();
        (view, comes, keys)
    };
    if keys.is_empty() {
        return;
    }
    let asks = glib::subclass::SignalId::lookup("resolve", TransitionLayer::static_type()).is_some_and(|id| glib::signal::signal_has_handler_pending(layer, id, None, false));
    let mut scrolled = false;
    let mut early = Vec::new();
    for key in keys {
        let kept = take_prepared(&mut layer.imp().shared.borrow_mut(), &key, leaving);
        let said = match kept {
            Some(said) => said,
            None if asks => layer.emit_by_name::<Option<Resolve>>("resolve", &[&key]).unwrap_or_default(),
            None => Resolve::Auto,
        };
        match &said {
            Resolve::Reveal => {
                if let Some(found) = find_key(layer, &key, Some((Some(comes.clone()), Some(view.clone())))) {
                    scrolled |= resolve::reveal(&found.list, found.position);
                }
            }
            Resolve::ScrollTo { list, position } => scrolled |= resolve::reveal(list, *position),
            Resolve::Wait => scrolled = true,
            _ => {}
        }
        early.push((key, said, comes.downgrade()));
    }
    layer.imp().shared.borrow_mut().nav.early = early;
    let (width, height) = (view.width(), view.height());
    if scrolled && width > 0 && height > 0 {
        // Where the view puts it in the pop (the lower page doesn't move): the view's
        // layout in the first frame finds it laid out at that size and leaves it.
        let _ = comes.measure(gtk::Orientation::Vertical, width);
        let _ = comes.measure(gtk::Orientation::Horizontal, height);
        comes.allocate(width, height, -1, None);
    }
}

/// Look ahead of the way back from the page the followed view rests on, soon (see
/// [`nav_prepare`]): once the view has come to rest on a page, and again when the
/// registry has changed since (a page that goes on to another item).
fn nav_prepare_later(shared: &mut Shared, layer: &TransitionLayer) {
    if shared.nav.prepare_scheduled {
        return;
    }
    let Some(page) = shared.nav.current.upgrade() else { return };
    if shared.nav.prepare_seen.as_ref().is_some_and(|(generation, seen)| *generation == shared.generation && seen.upgrade().as_ref() == Some(&page)) {
        return;
    }
    // (What was asked while another page rested is for that visit only: a page shown
    // again is asked again.)
    shared.nav.prepared.retain(|p| p.page.upgrade().as_ref() == Some(&page));
    // (Nothing under the first page: a list scrolled on it changes the registry in
    // every frame.)
    if let Some(view) = shared.nav.view()
        && nav_previous(&view, &page).is_none()
    {
        shared.nav.prepare_seen = Some((shared.generation, page.downgrade()));
        return;
    }
    shared.nav.prepare_scheduled = true;
    // (After the frames that are due: an idle of low priority.)
    glib::idle_add_local_full(
        glib::Priority::DEFAULT_IDLE,
        glib::clone!(
            #[weak]
            layer,
            #[upgrade_or]
            glib::ControlFlow::Break,
            move || {
                nav_prepare(&layer);
                glib::ControlFlow::Break
            }
        ),
    );
}

/// The followed view rests on a page, with the page a pop or a swipe back would show
/// under it, hidden. The keys with an item that the page has alone, whose item a list
/// view on the page under it has in its model with no row built for it (the list was
/// scrolled, the page went on to another item), are asked about now, ahead of the way
/// back, and a list that an answer scrolls (`Reveal`, `ScrollTo`, or the app's own
/// scroll with `Wait`) is scrolled and laid out now, while that page is hidden: its rows
/// are bound, measured and placed at the view's size. When the way back begins, the row
/// is built and the key is on both pages: it pairs like a row that was there all along,
/// and nothing is bound or laid out in a frame of a swipe (which libadwaita begins with
/// the event that starts it, so nothing can be done between its start and its first
/// frame), or before a pop starts ([`nav_hiding`]). The answers are kept for the first
/// way back from the page, which asks again when it begins and does what was done here
/// only if the answer is the same ([`nav_recheck`]; `Wait` is asked again later: what
/// the app does then is for the page that is shown). Each key is asked once while the
/// page rests.
/// Not in the middle of a navigation, not while something flies (looked at again a
/// little later), not with reduced motion or animations off (nothing is asked then).
fn nav_prepare(layer: &TransitionLayer) {
    let (view, page, comes, keys) = {
        let mut guard = layer.imp().shared.borrow_mut();
        let shared = &mut *guard;
        shared.nav.prepare_scheduled = false;
        if shared.nav.run.is_some() || motion::level(layer) != MotionLevel::Full {
            return;
        }
        let Some(view) = shared.nav.view() else { return };
        if nav_pages(&view).len() != 1 {
            return;
        }
        let Some(page) = view.find_property("visible-page").and_then(|_| view.property::<Option<gtk::Widget>>("visible-page")) else { return };
        if !page.is_mapped() {
            return;
        }
        if !shared.flights.is_empty() || !shared.requests.is_empty() || !shared.expecting.is_empty() || !shared.scrolls.is_empty() {
            // (Something still flies or waits: looked at again when it has landed.)
            drop(guard);
            glib::timeout_add_local_once(
                std::time::Duration::from_millis(100),
                glib::clone!(
                    #[weak]
                    layer,
                    move || {
                        let mut shared = layer.imp().shared.borrow_mut();
                        nav_prepare_later(&mut shared, &layer);
                    }
                ),
            );
            return;
        }
        shared.nav.prepare_seen = Some((shared.generation, page.downgrade()));
        if page.find_property("can-pop").is_some() && !page.property::<bool>("can-pop") {
            return;
        }
        let Some(comes) = nav_previous(&view, &page) else { return };
        if comes.is_mapped() || comes.is_child_visible() {
            return;
        }
        let prepared = &shared.nav.prepared;
        // (Keys with an item only: a row of a list is what may have no widget.)
        let keys: Vec<SharedKey> = shared
            .elements
            .iter()
            .filter(|(key, list)| key.as_item().is_some() && !prepared.iter().any(|p| &p.key == *key) && list.iter().filter_map(|e| e.upgrade()).any(|e| e.is_there() && e.is_under(&page)))
            .map(|(key, _)| key.clone())
            .collect();
        if keys.is_empty() {
            return;
        }
        (view, page, comes, keys)
    };
    // The elements of a hidden page aren't known to the layer (they are while mapped):
    // a key with an element there that shows with it has a row already.
    let there = keys_in_hidden(&comes);
    let keys: Vec<(SharedKey, (gtk::Widget, u32))> = keys.into_iter().filter(|key| !there.contains(key)).filter_map(|key| Some((key.clone(), find_key_hidden(layer, &key, &comes)?))).collect();
    if keys.is_empty() {
        return;
    }
    let asks = glib::subclass::SignalId::lookup("resolve", TransitionLayer::static_type()).is_some_and(|id| glib::signal::signal_has_handler_pending(layer, id, None, false));
    if !asks {
        return;
    }
    let mut scrolled = false;
    let mut asked = Vec::new();
    for (key, (list, position)) in keys {
        let said = layer.emit_by_name::<Option<Resolve>>("resolve", &[&key]).unwrap_or_default();
        // (`Wait` is asked again on the way back: what the app does then, a scroll that
        // takes the focus for one, is for the page that is shown.)
        let kept = (said != Resolve::Wait).then(|| said.clone());
        // (The scroll positions before, to put back if the answer is another when the
        // way back begins.)
        let target = match &said {
            Resolve::Reveal => Some((list, position)),
            Resolve::ScrollTo { list, position } => Some((list.clone(), *position)),
            _ => None,
        };
        let before = target.as_ref().map(|(list, _)| adjustments(list)).unwrap_or_default();
        if let Some((list, position)) = &target {
            scrolled |= resolve::reveal(list, *position);
        }
        scrolled |= said == Resolve::Wait;
        asked.push(Prepared { key: key.clone(), said: kept, page: page.downgrade(), scrolled: before.into_iter().map(|(a, value)| (a, value, value)).collect() });
    }
    let (width, height) = (view.width(), view.height());
    if scrolled && width > 0 && height > 0 && !comes.is_mapped() {
        // Where the view puts it when it is shown (a pop or a swipe back doesn't move
        // the lower page but for its parallax): the view's layout then finds it laid
        // out at that size and leaves it.
        let _ = comes.measure(gtk::Orientation::Vertical, width);
        let _ = comes.measure(gtk::Orientation::Horizontal, height);
        comes.allocate(width, height, -1, None);
    }
    for prepared in &mut asked {
        for (adjustment, _, after) in &mut prepared.scrolled {
            *after = adjustment.value();
        }
    }
    layer.imp().shared.borrow_mut().nav.prepared.extend(asked);
    // (The rows bound just now changed the registry: that is seen.)
    let mut shared = layer.imp().shared.borrow_mut();
    if shared.nav.prepare_seen.as_ref().is_some_and(|(_, seen)| seen.upgrade().as_ref() == Some(&page)) {
        shared.nav.prepare_seen = Some((shared.generation, page.downgrade()));
    }
}

/// The page under `page` in `view`'s navigation stack: the one a pop shows.
fn nav_previous(view: &gtk::Widget, page: &gtk::Widget) -> Option<gtk::Widget> {
    view.find_property("navigation-stack")?;
    let stack = view.property::<gtk::gio::ListModel>("navigation-stack");
    let at: u32 = (0..stack.n_items()).find(|&i| stack.item(i).as_ref() == Some(page.upcast_ref::<glib::Object>()))?;
    stack.item(at.checked_sub(1)?).and_downcast::<gtk::Widget>()
}

/// The keys of the elements under `page`, a page that is hidden, that show when it
/// does.
fn keys_in_hidden(page: &gtk::Widget) -> std::collections::HashSet<SharedKey> {
    fn walk(widget: &gtk::Widget, found: &mut std::collections::HashSet<SharedKey>) {
        if let Some(key) = widget.downcast_ref::<SharedElement>().and_then(|e| e.shared_key()) {
            found.insert(key);
        }
        let mut child = widget.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if c.is_visible() && c.is_child_visible() {
                walk(&c, found);
            }
        }
    }
    let mut found = std::collections::HashSet::new();
    walk(page, &mut found);
    found
}

/// `key`'s item in the list views of a page that is hidden: the list and the position.
/// A list with the key's elements (by name) in its rows first, as in [`find_key`].
fn find_key_hidden(layer: &TransitionLayer, key: &SharedKey, page: &gtk::Widget) -> Option<(gtk::Widget, u32)> {
    let item = key.as_item()?;
    let lists = resolve::lists_in_hidden(page);
    let keyed: Vec<SharedElement> = {
        let shared = layer.imp().shared.borrow();
        shared.elements.iter().filter(|(k, _)| k.as_name() == key.as_name() && k.as_item().is_some()).flat_map(|(_, list)| list.iter().filter_map(|e| e.upgrade())).collect()
    };
    let (with, without): (Vec<gtk::Widget>, Vec<gtk::Widget>) = lists.into_iter().partition(|list| keyed.iter().any(|element| element.is_under(list)));
    let wanted: std::collections::HashSet<usize> = [resolve::ptr(item)].into();
    with.into_iter().chain(without).find_map(|list| {
        let model = resolve::model_of(&list)?;
        let position = *resolve::positions(&model, &wanted).get(&resolve::ptr(item))?;
        Some((list, position))
    })
}

/// What `resolve` said about `request`'s key when its pop began ([`nav_hiding`]), or
/// while the page it leaves was at rest ([`nav_prepare`]).
fn early_answer(layer: &TransitionLayer, request: &Request) -> Option<Resolve> {
    let mut shared = layer.imp().shared.borrow_mut();
    let page = request.page.as_ref().and_then(|(page, _)| page.upgrade());
    if let Some(page) = page
        && let Some(at) = shared.nav.early.iter().position(|(key, _, comes)| *key == request.key && comes.upgrade().as_ref() == Some(&page))
    {
        return Some(shared.nav.early.remove(at).1);
    }
    let leaves = request.source.as_ref().and_then(|(_, page)| page.upgrade())?;
    take_prepared(&mut shared, &request.key, &leaves)
}

/// What `resolve` said about `key` while `leaves` was at rest ([`nav_prepare`]), once:
/// for the first way back from it.
fn take_prepared(shared: &mut Shared, key: &SharedKey, leaves: &gtk::Widget) -> Option<Resolve> {
    shared.nav.prepared.iter_mut().find(|p| &p.key == key && p.page.upgrade().as_ref() == Some(leaves)).and_then(|p| p.said.take())
}

/// The scroll positions of `list` (a list view, or the animator around one): its
/// adjustments and their values.
fn adjustments(list: &gtk::Widget) -> Vec<(gtk::Adjustment, f64)> {
    let Some(scrollable) = resolve::list_of(list).and_then(|l| l.dynamic_cast::<gtk::Scrollable>().ok()) else { return Vec::new() };
    [scrollable.hadjustment(), scrollable.vadjustment()].into_iter().flatten().map(|a| (a.clone(), a.value())).collect()
}

/// A way back from `leaving` begins (its `hiding`: a pop, or the start of a swipe), and
/// keys were asked about ahead of it while the page rested ([`nav_prepare`]): they are
/// asked again, as the answer is the app's and may have changed since (a setting changed
/// on the page). The same answer: what was done ahead stands. Another: that is kept for
/// the way back instead, and a list the first answer scrolled is scrolled back where it
/// was (if nothing has scrolled it since) and the page under laid out again, so a scroll
/// the new answer asks for is done as when nothing was asked ahead ([`nav_hiding`] for a
/// pop, between two frames for a swipe), and a key the new answer sends elsewhere has no
/// row built for it.
fn nav_recheck(layer: &TransitionLayer, leaving: &gtk::Widget) {
    let (view, keys) = {
        let mut shared = layer.imp().shared.borrow_mut();
        let Some(view) = shared.nav.view() else { return };
        let keys: Vec<SharedKey> = shared.nav.prepared.iter().filter(|p| p.said.is_some() && p.page.upgrade().as_ref() == Some(leaving)).map(|p| p.key.clone()).collect();
        (view, keys)
    };
    if keys.is_empty() {
        return;
    }
    let mut back = Vec::new();
    for key in keys {
        let said = layer.emit_by_name::<Option<Resolve>>("resolve", &[&key]).unwrap_or_default();
        let mut shared = layer.imp().shared.borrow_mut();
        let Some(prepared) = shared.nav.prepared.iter_mut().find(|p| p.key == key && p.page.upgrade().as_ref() == Some(leaving)) else { continue };
        if prepared.said.as_ref() == Some(&said) {
            continue;
        }
        // (`Wait`: asked again when the way back needs it, as when it was said ahead.)
        prepared.said = (said != Resolve::Wait).then_some(said);
        back.append(&mut prepared.scrolled);
    }
    // (The page under it: in a pop the view has taken the page that leaves off its
    // stack already, and shows the one that comes.)
    let comes = nav_previous(&view, leaving).or_else(|| view.property::<Option<gtk::Widget>>("visible-page").filter(|page| page != leaving));
    let Some(comes) = comes else { return };
    let (width, height) = (view.width(), view.height());
    if back.is_empty() || width <= 0 || height <= 0 {
        return;
    }
    // (As where the page was made ready: see `nav_prepare`. A list the app scrolled
    // since, while hidden, takes its new place when it is laid out: done first, so a
    // scroll of the app's is seen and left alone.)
    let lay_out = || {
        let _ = comes.measure(gtk::Orientation::Vertical, width);
        let _ = comes.measure(gtk::Orientation::Horizontal, height);
        comes.allocate(width, height, -1, None);
    };
    lay_out();
    let mut moved = false;
    // (The list binds its rows as it scrolls: their elements register.)
    for (adjustment, before, after) in back {
        if adjustment.value() == after && before != after {
            adjustment.set_value(before);
            moved = true;
        }
    }
    if moved {
        lay_out();
    }
}

/// Pair the keys that have an element on both pages of `run` and don't fly yet. Keys on
/// the page that is left only (the row a page was opened from has no widget any more)
/// are asked about in the next update ([`answer`]).
fn nav_pair(shared: &mut Shared, layer: &TransitionLayer, run: &mut NavRun, view: &gtk::Widget) {
    let mut pairs = Vec::new();
    let mut orphans = Vec::new();
    for (key, list) in &shared.elements {
        // Keys of an app's own transition are its own; keys this run flies stay.
        if shared.flights.iter().any(|f| &f.key == key && (!f.transition.imp().followed.get() || f.transition.imp().dialog.get() || f.transition == run.transition)) {
            continue;
        }
        let on = |page: &gtk::Widget| list.iter().filter_map(|e| e.upgrade()).find(|e| e.is_there() && e.is_under(page));
        match (on(&run.lower), on(&run.upper)) {
            (Some(low), Some(up)) => pairs.push((key.clone(), low, up)),
            // On the way back, a key the page that leaves has alone is asked about (its
            // row may not be built). Not on the way in: the page that is left then is
            // the list, and its other rows go nowhere.
            (None, Some(up)) if !run.to_upper && !run.asked.contains(key) => orphans.push((key.clone(), up)),
            _ => {}
        }
    }
    let (leaves, comes) = if run.to_upper { (&run.lower, &run.upper) } else { (&run.upper, &run.lower) };
    for (key, from) in orphans {
        run.asked.insert(key.clone());
        shared.requests.push(Request {
            key,
            transition: run.transition.clone(),
            page: Some((comes.downgrade(), view.downgrade())),
            source: Some((from.downgrade(), leaves.downgrade())),
            quiet: false,
        });
    }
    // A pair that turns up when the navigation is under way (a row the list was
    // scrolled to): the element starts where it is drawn now, on its page, and catches
    // up from there.
    let late = run.frames > 1;
    for (key, low, up) in pairs {
        let ((from, source_page), (target, target_page)) = if run.to_upper { ((low, &run.lower), (up, &run.upper)) } else { ((up, &run.upper), (low, &run.lower)) };
        let Some(source) = End::on_page(&from, layer, source_page, view) else { continue };
        // A target that isn't laid out yet is waited for (measured when it takes off).
        let mut target_end = End::of(&target, source.rect);
        target_end.page = Some((target_page.downgrade(), view.downgrade()));
        // A flight of the transition before (the view went on to another page): the
        // element carries on from where it is drawn.
        let adopt = shared.take_flight(&key).map(|old| {
            // (The transition it is taken from didn't get this element to its target.)
            old.transition.imp().committed.set(false);
            // How much it looks like its new target: what it flew to before is where it
            // comes from now (the view turned around), or it goes on the same way.
            let mut adopt = old.adoption();
            if old.target.as_ref().is_some_and(|t| t.element.upgrade().as_ref() == Some(&from)) {
                adopt.mix = 1.0 - adopt.mix;
                adopt.mix_velocity = -adopt.mix_velocity;
            } else if old.source.element.upgrade().as_ref() != Some(&from) {
                adopt.mix = 0.0;
                adopt.mix_velocity = 0.0;
            }
            adopt
        });
        let adopt = adopt.or_else(|| late.then(|| from.bounds_in(layer)).flatten().map(|rect| Adopt { rect, velocity: [0.0; 4], mix: 0.0, mix_velocity: 0.0, since: None }));
        let flight = Flight::new(key.clone(), run.transition.clone(), source, Some(target_end), adopt);
        flight.hold();
        shared.flights.push(flight);
        run.transition.imp().keys.borrow_mut().push(key);
    }
}

/// The view shows one page again (`remaining`): the transition is over, at its targets
/// if that is the page it was heading for.
fn nav_end(shared: &mut Shared, run: NavRun, remaining: Option<&gtk::Widget>, now: f64) {
    shared.nav.early.clear();
    let target_page = if run.to_upper { &run.upper } else { &run.lower };
    let committed = remaining == Some(target_page);
    let imp = run.transition.imp();
    imp.committed.set(committed);
    let _ = now;
    if !(run.own && committed) {
        imp.driver.replace(Driver::Running(Channel::at_rest(if committed { UNITS } else { 0.0 })));
    }
    if !committed {
        // Back where it started: what still waited for its target has nowhere to go.
        shared.flights.retain(|f| {
            let waiting = f.transition == run.transition && f.stage == Stage::Waiting;
            if waiting {
                f.release();
            }
            !waiting
        });
    }
}

/// The view went on to other pages in the middle of `run`: its elements finish by
/// themselves, towards the end whose page is still shown (the new run takes over the
/// keys it shares).
fn nav_interrupted(shared: &mut Shared, run: NavRun, now: f64) {
    shared.nav.early.clear();
    let (target_page, source_page) = if run.to_upper { (&run.upper, &run.lower) } else { (&run.lower, &run.upper) };
    let imp = run.transition.imp();
    let progress = run.transition.progress_at(now);
    let towards = if target_page.is_mapped() {
        Some(true)
    } else if source_page.is_mapped() {
        Some(false)
    } else {
        None
    };
    match towards {
        Some(commit) => {
            imp.committed.set(commit);
            let curve = run.transition.curve();
            imp.driver.replace(Driver::Running(Channel::moving(curve, now, if commit { UNITS } else { 0.0 }, progress * UNITS, 0.0)));
            shared.rebase(&run.transition);
        }
        None => {
            imp.committed.set(false);
            shared.flights.retain(|f| {
                let gone = f.transition == run.transition;
                if gone {
                    f.release();
                }
                !gone
            });
        }
    }
}

/// The dialogs with shared elements in them, and the ones opening or closing now.
///
/// **Following a dialog.** An `AdwDialog` is shown in a sheet that libadwaita opens and
/// closes on a spring of its own: a floating sheet scales the dialog from 0.8 and fades
/// it in, a bottom sheet slides it up (and down under the fingers). Whatever closes it
/// (its close button, Escape, `close()`, a swipe down) goes through that sheet, so the
/// layer doesn't need to be told: it reads how far open the sheet is in every frame
/// ([`crate::adw_runtime::openness`]), and while the sheet moves, keys with an element in
/// the dialog and one outside it fly between them on that progress, as with a followed
/// navigation view. The dialog's own movement (the scale, the overshoot) is the target's:
/// it is measured where it is drawn. A dialog turned around in the middle (opened again
/// as it closes, or a swipe let go early) goes back the way it came, as a cancelled
/// swipe does.
///
/// **On a curve of its own.** With the layer's `dialog_curve` set, a sheet that starts
/// to open or close by itself (not pulled by a swipe) begins a transition whose progress
/// runs on that curve from that frame, as an app's own transition does, while the sheet
/// goes on with its spring and its dimming. A dialog whose element covers its whole
/// sheet (a container transform into the dialog) would show twice, the box growing over
/// an empty sheet that is already there, so the layer hides the sheet (not its dimming)
/// for as long as the transition lasts ([`crate::adw_runtime::hide_sheet`]), and its
/// elements are measured where they rest, with the sheet's scale or slide taken out:
/// the box lands where the dialog will be, and the sheet is shown in the frame the box
/// is gone, once it draws the dialog there (the elements are held until it does). A
/// closing sheet stays hidden until it has closed: the box is the dialog from the close
/// on. Without that, the sheet shows as libadwaita draws it, and its elements are
/// measured where it draws them. The sheet turned around (closed as it opens, presented
/// again as it closes, also after it was gone) begins a transition the other way that
/// goes on from where the elements are drawn, with their speed.
///
/// A dialog is watched once one of its elements is shown (registered with the layer of
/// its window, see [`TransitionLayer::above`]); its `closed` signal (emitted as the
/// sheet starts to close) and the window's hook (a sheet that moves under the fingers)
/// make the layer look at it in the next frame.
#[derive(Default)]
pub(crate) struct Dialogs {
    watched: Vec<DialogWatch>,
    runs: Vec<DialogRun>,
}

struct DialogWatch {
    dialog: glib::WeakRef<gtk::Widget>,
    sheet: glib::WeakRef<gtk::Widget>,
    kind: SheetKind,
    /// How it was when it last didn't move: open, or closed.
    rest_open: bool,
    closed: Option<glib::SignalHandlerId>,
    /// What the ends in its dialog share with it.
    state: Rc<SheetState>,
    /// How tall a bottom sheet rests (see [`crate::adw_runtime::sheet_motion`]).
    rest_height: Cell<Option<f64>>,
}

/// A watched dialog's sheet as of this frame, shared with the ends of the flights in its
/// dialog.
struct SheetState {
    dialog: glib::WeakRef<gtk::Widget>,
    /// The layer hides the sheet (see [`Dialogs`]).
    hidden: Cell<bool>,
    /// How the sheet draws the dialog now, and the sheet's top left corner in the
    /// layer (`None`: that can't be told now).
    motion: Cell<Option<(SheetMotion, (f64, f64))>>,
}

impl SheetState {
    /// Where a box the sheet draws at `rect` (layer coordinates) rests, if that can be
    /// told now.
    fn rest(&self, rect: Rect) -> Option<Rect> {
        let (motion, (x, y)) = self.motion.get()?;
        let r = motion.rest(Rect::new(rect.x - x, rect.y - y, rect.w, rect.h));
        Some(Rect::new(r.x + x, r.y + y, r.w, r.h))
    }
}

/// One opening or closing of a dialog.
struct DialogRun {
    dialog: gtk::Widget,
    sheet: gtk::Widget,
    /// Opening: the progress is how far open the sheet is. Otherwise how far closed.
    to_upper: bool,
    transition: SharedTransition,
    /// The registry as it was when the keys were last paired.
    generation: Option<u64>,
    frames: u32,
    /// Its progress runs on the layer's dialog curve (see [`Dialogs`]).
    own: bool,
    /// On its own curve, its elements have all landed: the transition ends, and the run
    /// only waits for the sheet to be at rest.
    released: bool,
}

/// Where a sheet is at rest: open, or closed (it moves otherwise). Open from the moment
/// it is all the way open: what its spring does beyond that (the floating sheet's
/// overshoot, a bottom sheet springing back after a swipe let go) is the dialog's own
/// movement, which its elements, drawn in place by then, make with it.
fn sheet_rest(open: bool, openness: f64, sheet: &gtk::Widget) -> Option<bool> {
    if !sheet.is_mapped() || (!open && openness.abs() < 1e-6) {
        Some(false)
    } else if open && openness >= 1.0 - 1e-6 {
        Some(true)
    } else {
        None
    }
}

/// How far from open a sheet that is open must be pulled before that is a swipe to
/// follow, not its spring settling (libadwaita's springs dip below open by under 1%).
const SHEET_SETTLE: f64 = 0.03;

/// Whether a sheet that was at rest (`rest_open`) starts to move: one that was closed
/// opens; one that was open closes (its close button, Escape, `close()`) or is pulled
/// away by a swipe.
fn sheet_starts(rest_open: bool, open: bool, openness: f64) -> bool {
    if rest_open { !open || openness < 1.0 - SHEET_SETTLE } else { open }
}

impl Dialogs {
    /// Whether a dialog moves, followed or not yet (`can_follow`: one that starts to
    /// move now would be followed; otherwise nothing will fly with it).
    fn busy(&self, can_follow: bool) -> bool {
        !self.runs.is_empty() || (can_follow && self.watched.iter().any(|w| w.moves_unfollowed()))
    }

    /// Note where the watched sheets are at rest (while they aren't followed: they are
    /// where the next transition starts from once they are).
    fn note_rest(&mut self) {
        for w in &mut self.watched {
            let Some(sheet) = w.sheet.upgrade() else { continue };
            let (open, openness) = (crate::adw_runtime::is_open(&sheet), crate::adw_runtime::openness(&sheet, w.kind));
            if let Some(at) = sheet_rest(open, openness, &sheet) {
                w.rest_open = at;
            }
        }
    }
}

/// Whether a dialog that starts to move now would be followed: full motion, and a window
/// with the hook (to draw the flights above the dialog).
fn can_follow_dialogs(layer: &TransitionLayer) -> bool {
    motion::level(layer) == MotionLevel::Full && layer.root().is_some_and(|r| TransitionLayer::has_window_hook(r.upcast_ref()))
}

impl DialogWatch {
    /// Its sheet moves away from where it was at rest.
    fn moves_unfollowed(&self) -> bool {
        let Some(sheet) = self.sheet.upgrade() else { return false };
        let (open, openness) = (crate::adw_runtime::is_open(&sheet), crate::adw_runtime::openness(&sheet, self.kind));
        let rest = sheet_rest(open, openness, &sheet);
        rest.is_some_and(|at| at != self.rest_open) || (rest.is_none() && sheet_starts(self.rest_open, open, openness))
    }

    /// The layer hides its sheet, or shows it again as libadwaita has it.
    fn hide(&self, hide: bool) {
        if self.state.hidden.replace(hide) == hide && !hide {
            return;
        }
        if let Some(sheet) = self.sheet.upgrade() {
            crate::adw_runtime::hide_sheet(&sheet, self.kind, hide);
        }
    }

    /// It isn't watched any more: its sheet shows as libadwaita has it, and its dialog
    /// is let go of.
    fn let_go(self) {
        self.hide(false);
        if let (Some(d), Some(h)) = (self.dialog.upgrade(), self.closed) {
            d.disconnect(h);
        }
    }
}

/// `element` is in a dialog and was just shown: the dialog is watched from now on.
pub(crate) fn watch_dialog(layer: &TransitionLayer, element: &SharedElement) {
    let Some(widget) = element.tree_widget() else { return };
    let Some(dialog) = crate::adw_runtime::dialog_of(&widget) else { return };
    let Some((sheet, kind)) = crate::adw_runtime::sheet_of(&widget, &dialog) else { return };
    {
        let mut shared = layer.imp().shared.borrow_mut();
        let dialogs = &mut shared.dialogs;
        // (Dialogs closed and gone from their windows are let go of.)
        let (keep, gone): (Vec<DialogWatch>, Vec<DialogWatch>) = std::mem::take(&mut dialogs.watched)
            .into_iter()
            .partition(|w| w.dialog.upgrade().is_some_and(|d| d.parent().is_some()) && w.sheet.upgrade().is_some() || dialogs.runs.iter().any(|r| w.sheet.upgrade().as_ref() == Some(&r.sheet)));
        dialogs.watched = keep;
        for w in gone {
            w.let_go();
        }
        if !dialogs.watched.iter().any(|w| w.sheet.upgrade().as_ref() == Some(&sheet)) {
            let open = crate::adw_runtime::is_open(&sheet);
            let rest_open = sheet_rest(open, crate::adw_runtime::openness(&sheet, kind), &sheet) == Some(true);
            let l = layer.downgrade();
            let closed = glib::subclass::signal::SignalId::lookup("closed", dialog.type_()).map(|_| {
                dialog.connect_local("closed", false, move |_| {
                    if let Some(layer) = l.upgrade() {
                        layer.queue_draw();
                    }
                    None
                })
            });
            let state = Rc::new(SheetState { dialog: dialog.downgrade(), hidden: Cell::new(false), motion: Cell::new(None) });
            dialogs.watched.push(DialogWatch { dialog: dialog.downgrade(), sheet: sheet.downgrade(), kind, rest_open, closed, state, rest_height: Cell::new(None) });
        }
    }
    layer.queue_draw();
}

/// Follow the watched dialogs for one frame: begin a transition when one starts to open
/// or close, set its progress from how far open the sheet is (or let it run on its own
/// curve), end it when the sheet is at rest again.
fn dialog_frame(shared: &mut Shared, layer: &TransitionLayer, now: f64) {
    let level = motion::level(layer);
    let hook = layer.root().is_some_and(|r| TransitionLayer::has_window_hook(r.upcast_ref()));
    let curve = layer.imp().dialog_curve.get();
    let device = layer.scale_factor() as f64;
    let mut n = 0;
    while n < shared.dialogs.watched.len() {
        let w = &shared.dialogs.watched[n];
        let (Some(dialog), Some(sheet)) = (w.dialog.upgrade(), w.sheet.upgrade()) else {
            shared.dialogs.watched.remove(n).let_go();
            continue;
        };
        let kind = w.kind;
        let rest_open = w.rest_open;
        let open = crate::adw_runtime::is_open(&sheet);
        let openness = crate::adw_runtime::openness(&sheet, kind);
        let rest = sheet_rest(open, openness, &sheet);
        let shown = openness.clamp(0.0, 1.0);
        let motion = crate::adw_runtime::sheet_motion(&sheet, kind, &w.rest_height);
        let origin = sheet.compute_point(layer, &graphene::Point::zero()).map(|p| (p.x() as f64, p.y() as f64));
        w.state.motion.set(motion.zip(origin));
        if w.state.hidden.get() {
            // (Its spring may have set its opacity again in this frame's update.)
            w.hide(true);
        }
        match shared.dialogs.runs.iter().position(|r| r.sheet == sheet) {
            Some(r) if shared.dialogs.runs[r].own => {
                let run = &mut shared.dialogs.runs[r];
                run.frames += 1;
                if open != run.to_upper {
                    // Turned around: a transition the other way goes on from where the
                    // elements are drawn.
                    let run = shared.dialogs.runs.remove(r);
                    run.transition.imp().held.set(false);
                    begin_dialog_run(shared, layer, level, curve, n, dialog, sheet, open, false, shown, now);
                } else {
                    let hidden = shared.dialogs.watched[n].state.hidden.get();
                    // (Its elements land once the hidden sheet draws the dialog where
                    // they land.)
                    run.transition.imp().held.set(hidden && run.to_upper && !crate::adw_runtime::drawn_at_rest(&sheet, motion, device));
                    if !run.released && run.generation != Some(shared.generation) {
                        let mut run = shared.dialogs.runs.remove(r);
                        run.generation = Some(shared.generation);
                        dialog_pair(shared, layer, &mut run, n, now);
                        shared.dialogs.runs.push(run);
                    }
                    let r = shared.dialogs.runs.iter().position(|r| r.sheet == sheet).expect("the run");
                    let run = &shared.dialogs.runs[r];
                    let flying = shared.flights.iter().any(|f| f.transition == run.transition);
                    if !run.released && !flying && run.transition.settled_at(now) {
                        shared.dialogs.runs[r].released = true;
                    }
                    let run = &shared.dialogs.runs[r];
                    if run.released {
                        // (Opened: the elements landed where the sheet draws the dialog,
                        // and the sheet shows in that frame. Closed: once it has.)
                        if run.to_upper {
                            shared.dialogs.watched[n].hide(false);
                        }
                        if let Some(at) = rest {
                            shared.dialogs.runs.remove(r);
                            let w = &mut shared.dialogs.watched[n];
                            w.rest_open = at;
                            w.hide(false);
                        }
                    }
                }
            }
            Some(r) => {
                let run = &mut shared.dialogs.runs[r];
                let progress = if run.to_upper { shown } else { 1.0 - shown };
                run.transition.imp().driver.replace(Driver::Followed(progress));
                run.frames += 1;
                match rest {
                    Some(at) => {
                        let run = shared.dialogs.runs.remove(r);
                        shared.dialogs.watched[n].rest_open = at;
                        dialog_end(shared, run, at, now);
                    }
                    None => {
                        if run.generation != Some(shared.generation) {
                            let mut run = shared.dialogs.runs.remove(r);
                            run.generation = Some(shared.generation);
                            dialog_pair(shared, layer, &mut run, n, now);
                            shared.dialogs.runs.push(run);
                        }
                    }
                }
            }
            None => {
                if let Some(at) = rest {
                    let w = &mut shared.dialogs.watched[n];
                    w.rest_open = at;
                    w.hide(false);
                } else if level == MotionLevel::Full && hook && sheet_starts(rest_open, open, openness) {
                    // It starts to open (it was closed) or to close (the close button,
                    // Escape, a swipe down).
                    // (A swipe has pulled it some way already: the elements start where
                    // they are. Opened or closed, the first frame may be a step in, and
                    // they are in step with the sheet from it, as with a navigation.)
                    let pulled = rest_open && open;
                    begin_dialog_run(shared, layer, level, curve, n, dialog, sheet, !rest_open, pulled, shown, now);
                }
                // (With reduced motion libadwaita fades the dialog in and out, and with
                // animations off it is there at once: nothing flies. Without the hook a
                // flight couldn't be drawn above the dialog: the same.)
            }
        }
        n += 1;
    }
}

/// The sheet of watched dialog `watch` starts to open (`to_upper`) or to close: a
/// transition begins that follows it, or runs on `curve` (unless the sheet is `pulled`
/// by a swipe, which is followed).
#[allow(clippy::too_many_arguments)]
fn begin_dialog_run(shared: &mut Shared, layer: &TransitionLayer, level: MotionLevel, curve: Option<Curve>, watch: usize, dialog: gtk::Widget, sheet: gtk::Widget, to_upper: bool, pulled: bool, shown: f64, now: f64) {
    let own = curve.filter(|_| !pulled);
    let transition = SharedTransition::new(layer, level);
    let imp = transition.imp();
    imp.followed.set(true);
    imp.dialog.set(true);
    imp.sought.set(true);
    imp.phase.set(Phase::Running);
    imp.keys.replace(Vec::new());
    match own {
        Some(curve) => {
            imp.own.set(true);
            imp.curve.set(curve);
            imp.driver.replace(Driver::Running(Channel::moving(curve, now, UNITS, 0.0, 0.0)));
        }
        None => {
            // (Following the sheet, it shows as libadwaita has it.)
            shared.dialogs.watched[watch].hide(false);
            imp.driver.replace(Driver::Followed(if to_upper { shown } else { 1.0 - shown }));
        }
    }
    shared.transitions.push(transition.clone());
    shared.events.push(Event::Started(transition.clone()));
    shared.clock.started();
    let mut run = DialogRun { dialog, sheet, to_upper, transition, generation: Some(shared.generation), frames: if pulled { 2 } else { 0 }, own: own.is_some(), released: false };
    dialog_pair(shared, layer, &mut run, watch, now);
    shared.dialogs.runs.push(run);
}

/// Pair the keys that have an element in `run`'s dialog and one outside it (on the
/// screen the dialog opens over) and don't fly with it yet. On its own curve, a dialog
/// whose element covers its whole sheet has the sheet hidden from now on (see
/// [`Dialogs`]).
fn dialog_pair(shared: &mut Shared, layer: &TransitionLayer, run: &mut DialogRun, watch: usize, now: f64) {
    let mut pairs = Vec::new();
    for (key, list) in &shared.elements {
        // Keys of an app's own transition are its own; keys this run flies stay.
        if shared.flights.iter().any(|f| &f.key == key && (!f.transition.imp().followed.get() || f.transition == run.transition)) {
            continue;
        }
        let elements: Vec<SharedElement> = list.iter().filter_map(|e| e.upgrade()).filter(|e| e.is_there()).collect();
        let inside = elements.iter().find(|e| e.is_under(&run.dialog)).cloned();
        let outside = elements.iter().find(|e| e.tree_widget().is_some_and(|w| crate::adw_runtime::dialog_of(&w).is_none()) && !is_outgoing(e, layer)).cloned();
        if let (Some(inside), Some(outside)) = (inside, outside) {
            pairs.push((key.clone(), inside, outside));
        }
    }
    let w = &shared.dialogs.watched[watch];
    if run.own && !w.state.hidden.get() && pairs.iter().any(|(_, inside, _)| covers_sheet(inside, &run.sheet, layer)) {
        w.hide(true);
    }
    let state = w.state.clone();
    let late = run.frames > 1;
    for (key, inside, outside) in pairs {
        let (from, to) = if run.to_upper { (outside, inside) } else { (inside, outside) };
        let Some(drawn) = from.bounds_in(layer) else { continue };
        let at_rest = |rect: Rect| if state.hidden.get() { state.rest(rect).unwrap_or(rect) } else { rect };
        let rect = if run.to_upper { drawn } else { at_rest(drawn) };
        let mut source = End::of(&from, rect);
        // (A target that isn't laid out yet is waited for, and measured when it takes off.)
        let mut target = End::of(&to, source.rect);
        if run.to_upper {
            target.sheet = Some(state.clone());
        } else {
            source.sheet = Some(state.clone());
        }
        let adopt = shared.take_flight(&key).map(|old| {
            old.transition.imp().committed.set(false);
            // (On a curve, from where its way puts it now, not where it was drawn last.)
            let mut adopt = if run.own { old.adoption_at(now) } else { old.adoption() };
            if old.target.as_ref().is_some_and(|t| t.element.upgrade().as_ref() == Some(&from)) {
                adopt.mix = 1.0 - adopt.mix;
                adopt.mix_velocity = -adopt.mix_velocity;
            } else if old.source.element.upgrade().as_ref() != Some(&from) {
                adopt.mix = 0.0;
                adopt.mix_velocity = 0.0;
            }
            adopt
        });
        let adopt = adopt.or_else(|| late.then_some(Adopt { rect, velocity: [0.0; 4], mix: 0.0, mix_velocity: 0.0, since: None }));
        let flight = Flight::new(key.clone(), run.transition.clone(), source, Some(target), adopt);
        flight.hold();
        shared.flights.push(flight);
        run.transition.imp().keys.borrow_mut().push(key);
    }
}

/// Whether `element` covers the whole of `sheet`'s own child that holds the dialog (as
/// drawn now; to half a pixel): it is all of the dialog's content.
fn covers_sheet(element: &SharedElement, sheet: &gtk::Widget, layer: &TransitionLayer) -> bool {
    let (Some(e), Some(b)) = (element.bounds_in(layer), crate::adw_runtime::sheet_bin(sheet).and_then(|bin| bin.compute_bounds(layer))) else { return false };
    let (bx, by, bw, bh) = (b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64);
    bw > 0.0 && bh > 0.0 && e.x <= bx + 0.5 && e.y <= by + 0.5 && e.x + e.w >= bx + bw - 0.5 && e.y + e.h >= by + bh - 0.5
}

/// The sheet is at rest again, open (`open`) or closed: the transition is over, at its
/// targets if that is where it was heading.
fn dialog_end(shared: &mut Shared, run: DialogRun, open: bool, now: f64) {
    let committed = open == run.to_upper;
    let imp = run.transition.imp();
    imp.committed.set(committed);
    let _ = now;
    imp.driver.replace(Driver::Running(Channel::at_rest(if committed { UNITS } else { 0.0 })));
    if !committed {
        shared.flights.retain(|f| {
            let waiting = f.transition == run.transition && f.stage == Stage::Waiting;
            if waiting {
                f.release();
            }
            !waiting
        });
    }
}

/// A waiting flight starts to move: its target is there and laid out.
fn take_off(flight: &mut Flight, layer: &TransitionLayer, now: f64) {
    let Some(target) = flight.target.as_mut() else { return };
    let key = flight.key.clone();
    target.measure(&key, layer);
    flight.stage = Stage::Flying;
    flight.crossfade = !flight.transition.moves();
    // One content is drawn on the way: the larger end's, so nothing is scaled up.
    let area = |r: Rect| r.w * r.h;
    // (A place that isn't an element has no content of its own, nor has a box registered
    // without a drawing: the other end's is drawn.)
    let (target_has, source_has) = (target.record().is_some(), flight.source.record().is_some());
    // (Text that is text at both ends: the end whose glyphs are larger, see [`glyphs_way`].)
    let (larger, smaller) = match (target.glyphs(), flight.source.glyphs()) {
        (Some(t), Some(s)) if t.alike(&s) => (area(t.ink), area(s.ink)),
        _ => (area(target.rect), area(flight.source.rect)),
    };
    flight.content_from_target = (larger >= smaller && target_has) || !source_has;
    // A container transform if either end asks for one; the look is the open (larger)
    // end's if it has one.
    let (open, closed) = if flight.content_from_target { (&*target, &flight.source) } else { (&flight.source, &*target) };
    flight.container = open.container.or(closed.container);
    // Held at the source until now: it catches up from there. (Not when it follows a
    // navigation view and takes off in the first frame: the view's first frame is
    // already a step in, and the element is in step with the page from the start.)
    let followed = flight.transition.imp().followed.get() && !flight.transition.imp().own.get();
    if flight.adopt.is_none() && (flight.drawn.is_some() || !followed) {
        let (rect, velocity) = source_departure(flight, layer, now);
        flight.adopt = Some(Adopt { rect, velocity, mix: 0.0, mix_velocity: 0.0, since: None });
    }
    flight.hold();
}

/// Where a flight that takes off now leaves its source from, and how fast: where it was
/// drawn last, at rest; or, when an `AnimatedContainer` is moving the source (a reorder,
/// a resize, a child flying in from another container, one coming back), from where the
/// source is drawn now with its speed. A source still measured is followed on the way
/// (the flight's base starts from it), so it gives the part of its speed the base
/// doesn't carry; one that isn't (its screen went away with the change) was captured
/// with its speed a frame or so ago and goes on from where that speed puts it now. A
/// crossfade (reduced motion) doesn't move.
fn source_departure(flight: &mut Flight, layer: &TransitionLayer, now: f64) -> (Rect, [f64; 4]) {
    let at_rest = (flight.drawn_rect(), [0.0; 4]);
    if flight.crossfade {
        return at_rest;
    }
    let key = flight.key.clone();
    if flight.source.live {
        flight.source.measure(&key, layer);
        flight.source.motion = flight.source.element_with(&key).and_then(|e| e.motion_in(layer));
        let Some((v, _)) = flight.source.motion.filter(|_| flight.source.live) else { return at_rest };
        // (The base moves with the source by 1 − progress of its speed.)
        let p = flight.transition.progress_at(now).clamp(0.0, 1.0);
        return (flight.source.rect, v.map(|v| v * p));
    }
    // Held at the source until now: that stood still.
    if flight.drawn.is_some() {
        return at_rest;
    }
    let Some((v, at)) = flight.source.motion else { return at_rest };
    let Some(clock) = layer.frame_clock() else { return at_rest };
    let frame_time = clock.frame_time();
    let interval = clock.refresh_info(frame_time).0;
    let interval = if interval > 0 { interval } else { 16_667 };
    // (The frame that shows the change counts no longer than a refresh interval, as
    // for every animation here: see `AnimationClock`.)
    let dt = (frame_time - at).clamp(0, interval) as f64 / 1e6;
    let r = flight.source.rect;
    (Rect::new(r.x + v[0] * dt, r.y + v[1] * dt, r.w + v[2] * dt, r.h + v[3] * dt), v)
}

/// Whether content of `size` scaled by `(sx, sy)` is drawn within half a device pixel
/// of its own size, on a grid of `device` pixels per unit.
fn at_its_size(sx: f64, sy: f64, size: (f64, f64), device: f64) -> bool {
    (sx - 1.0).abs() * size.0 * device < 0.5 && (sy - 1.0).abs() * size.1 * device < 0.5
}

/// Append `content` with its top left corner at `(x, y)`, scaled by `(sx, sy)`, at
/// `opacity`. With software rendering (`grid`: device pixels per unit), content drawn
/// at its size (within half a device pixel) is drawn at its size on whole pixels (as a
/// moving child's cached image is), and a picture drawn smaller from its copy of the
/// right size (see [`Raster`](crate::picture::Raster)).
#[allow(clippy::too_many_arguments)]
fn append_scaled(snapshot: &gtk::Snapshot, content: &Content, x: f64, y: f64, sx: f64, sy: f64, opacity: f64, grid: Option<f64>) -> Option<(f64, f64, f64, f64)> {
    if opacity <= 0.0 {
        return None;
    }
    let (x, y, sx, sy) = placement(content, x, y, sx, sy, grid);
    let scaled = (sx - 1.0).abs() > 1e-6 || (sy - 1.0).abs() > 1e-6;
    let smaller = content.raster.as_ref().zip(grid).filter(|_| scaled).and_then(|(raster, device)| raster.scaled_node(sx * device, sy * device));
    if opacity < 1.0 {
        snapshot.push_opacity(opacity);
    }
    snapshot.save();
    snapshot.translate(&graphene::Point::new(x as f32, y as f32));
    if scaled {
        snapshot.scale(sx as f32, sy as f32);
    }
    snapshot.append_node(smaller.as_ref().unwrap_or(&content.node));
    snapshot.restore();
    if opacity < 1.0 {
        snapshot.pop();
    }
    Some((x, y, sx, sy))
}

/// Where [`append_scaled`] draws `content` asked at `x`, `y` scaled `sx`, `sy`: at its
/// size on whole device pixels with software rendering (`grid`) when it is at its size
/// there.
fn placement(content: &Content, x: f64, y: f64, sx: f64, sy: f64, grid: Option<f64>) -> (f64, f64, f64, f64) {
    match grid.filter(|&device| at_its_size(sx, sy, content.size, device)) {
        Some(device) => ((x * device).round() / device, (y * device).round() / device, 1.0, 1.0),
        None => (x, y, sx, sy),
    }
}

/// With software rendering (`grid`), an end whose content is drawn at its size
/// (`scale` says how much content of a size is scaled) is drawn live, on whole pixels:
/// that is what GTK draws of it when nothing moves, it costs what drawing it in place
/// costs, and no picture is rendered for it, nor copied in every frame (the Cairo
/// renderer copies a texture before it draws it). Not an end that flies as a picture
/// (`always`, or one that is frozen already). Its content then, else `None`.
fn drawn_live(end: &mut End, frozen: &Option<Content>, grid: Option<f64>, scale: impl Fn(&Content) -> (f64, f64)) -> Option<Content> {
    let device = grid?;
    if frozen.is_some() {
        return None;
    }
    let policy = end.element.upgrade().filter(|_| end.live).map_or(end.policy, |e| e.picture());
    if policy == SharedPicture::Always {
        return None;
    }
    let live = end.record()?;
    let (sx, sy) = scale(&live);
    at_its_size(sx, sy, live.size, device).then_some(live)
}

/// Content of size `content.size` drawn into `rect` by `spec`, at `opacity`.
fn draw_content(snapshot: &gtk::Snapshot, content: &Content, spec: ResizeSpec, rect: Rect, opacity: f64, grid: Option<f64>) {
    let size = &content.size;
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
            let _ = append_scaled(snapshot, content, x, y, 1.0, 1.0, opacity, grid);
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
            let (sx, sy) = if fitted.is_identity() { (1.0, 1.0) } else { (fitted.sx, fitted.sy) };
            let _ = append_scaled(snapshot, content, rect.x + fitted.dx, rect.y + fitted.dy, sx, sy, opacity, grid);
            if clip {
                snapshot.pop();
            }
        }
    }
}

/// Content drawn where its element is (stretched if a transform above it scales it).
fn draw_in_place(snapshot: &gtk::Snapshot, content: &Content, rect: Rect, opacity: f64, grid: Option<f64>) {
    let spec = ResizeSpec { resize: SharedResize::Scale, fit: crate::fit::ScaleFit::Fill, align: (0.0, 0.0) };
    draw_content(snapshot, content, spec, rect, opacity, grid);
}

/// The last step of the layer's snapshot: the flights, above the content.
pub(crate) fn draw(layer: &TransitionLayer, snapshot: &gtk::Snapshot) {
    if layer.imp().shared.borrow().flights.is_empty() {
        warm(layer);
        return;
    }
    draw_flights(layer, snapshot, None);
}

/// The window hook's part ([`TransitionLayer::snapshot_window`]): the flights into and
/// out of the window's dialogs, above them (in `window`'s coordinates). And a dialog
/// that starts to move without the layer knowing (a sheet under the fingers) makes the
/// layer look at it in the next frame.
pub(crate) fn draw_in_window(layer: &TransitionLayer, window: &gtk::Widget, snapshot: &gtk::Snapshot) {
    let (unfollowed, any) = {
        let shared = layer.imp().shared.borrow();
        let dialogs = &shared.dialogs;
        // (Not at reduced motion, nor without the hook: nothing would fly with it.)
        let unfollowed = can_follow_dialogs(layer) && dialogs.watched.iter().any(|w| !dialogs.runs.iter().any(|r| w.sheet.upgrade().as_ref() == Some(&r.sheet)) && w.moves_unfollowed());
        (unfollowed, shared.flights.iter().any(|f| f.in_dialog()))
    };
    if unfollowed {
        // (Not from here: the window's snapshot ends by marking it drawn, and a layer
        // marked for drawing under it would never ask the window for a frame again. In
        // the next frame's update instead.)
        layer.add_tick_callback(|layer, _| {
            layer.queue_draw();
            glib::ControlFlow::Break
        });
    }
    if !any {
        return;
    }
    let Some(m) = layer.compute_transform(window) else { return };
    snapshot.save();
    snapshot.transform(Some(&transform_2d(&m)));
    draw_flights(layer, snapshot, Some(window));
    snapshot.restore();
}

/// `m` as a transform GTK's Cairo renderer draws: a translation, a scale or a 2D matrix
/// (a 3D matrix it can't draw; one made from a `graphene::Matrix` counts as that, even a
/// plain translation).
pub(crate) fn transform_2d(m: &graphene::Matrix) -> gsk::Transform {
    if let Some((xx, yx, xy, yy, x0, y0)) = m.to_2d() {
        let t = gsk::Transform::new().translate(&graphene::Point::new(x0 as f32, y0 as f32));
        if xy == 0.0 && yx == 0.0 {
            return if xx == 1.0 && yy == 1.0 { t } else { t.scale(xx as f32, yy as f32) };
        }
        if let Ok(t2) = gsk::Transform::parse(format!("matrix({xx}, {yx}, {xy}, {yy}, {x0}, {y0})")) {
            return t2;
        }
    }
    gsk::Transform::new().matrix(m)
}

/// The flights the layer draws (`window`: `None`), or the window's hook (the ones with
/// an end in a dialog), in the layer's coordinates.
fn draw_flights(layer: &TransitionLayer, snapshot: &gtk::Snapshot, window: Option<&gtk::Widget>) {
    let imp = layer.imp();
    let mut guard = imp.shared.borrow_mut();
    let now = guard.clock.now();
    // (Above a dialog, the flight may go anywhere in the window: it is cut off there.)
    let bounds = match window {
        Some(window) => window.compute_bounds(layer).unwrap_or_else(|| graphene::Rect::new(0.0, 0.0, layer.width() as f32, layer.height() as f32)),
        None => graphene::Rect::new(0.0, 0.0, layer.width() as f32, layer.height() as f32),
    };
    snapshot.push_clip(&bounds);
    let Shared { flights, pictures, nav, backdrop: found, .. } = &mut *guard;
    if window.is_none() {
        pictures.new_frame();
    }
    let layer_rect = Rect::new(bounds.x() as f64, bounds.y() as f64, bounds.width() as f64, bounds.height() as f64);
    let rise = imp.fallback.get().rise();
    // (Software rendering on whole device pixels: shadows the cheaper way.)
    let (grid, device, place) = crate::software::pixels_of(layer.upcast_ref());
    let software = Software { grid, device, light: device.is_some() && imp.software_effects.get() == crate::SharedEffects::Light };
    let drawn: Vec<usize> = (0..flights.len()).filter(|&n| flights[n].drawn.is_some() && flights[n].in_dialog() == window.is_some()).collect();
    // (One flight is no part of another: the usual case, with nothing to look through.)
    let (parents, roots) = if drawn.len() <= 1 {
        (vec![None; flights.len()], drawn.clone())
    } else {
        let parents = parts_of(flights, &drawn);
        let roots = in_drawing_order(flights, drawn.iter().copied().filter(|&n| parents[n].is_none()).collect());
        (parents, roots)
    };
    // (The one this frame's `frame` found, while it still names a flight drawn as the
    // whole page; above the dialogs, none.)
    let backdrop = match window {
        Some(_) => None,
        None => match found.take() {
            Some(b) if flights.get(b.4).is_some_and(|f| f.stage == Stage::Flying && f.container.is_some()) => Some(b),
            Some(_) => backdrop(nav, flights, layer),
            None => None,
        },
    };
    // (Under a whole-page transform the flights are drawn first, aside, so what its box
    // covers is known when the page under it is drawn; then put above the page.)
    let aside = backdrop.as_ref().map(|_| gtk::Snapshot::new());
    // (Only what a box drew in this frame counts.)
    for flight in flights.iter_mut() {
        flight.covers = None;
    }
    // What the targets showed before they took their keys, in their places, under every
    // flight (see [`Beneath`]).
    for &n in &drawn {
        let flight = &flights[n];
        let (Some(beneath), Some(target)) = (&flight.beneath, &flight.target) else { continue };
        // (Only while the target draws nothing there itself.)
        if !target.element_with(&flight.key).is_some_and(|e| e.is_there() && e.is_hidden_in_place()) {
            continue;
        }
        let into = aside.as_ref().unwrap_or(snapshot);
        // (Where the target is now, cut off where it is.)
        let rect = Rect::new(target.rect.x, target.rect.y, beneath.rect.w, beneath.rect.h);
        let cut = match target.clip.filter(|_| target.is_cut()) {
            Some(clip) => overlap(target.rect, clip),
            None => target.rect,
        };
        into.push_clip(&to_graphene(cut));
        draw_in_place(into, &beneath.content, rect, 1.0, software.grid);
        into.pop();
    }
    let mut draw = Draw { snapshot: aside.as_ref().unwrap_or(snapshot), flights, pictures, layer, bounds: &bounds, layer_rect, rise, now, software, place, window: window.is_some(), parents: &parents };
    for &n in &roots {
        draw.one(n);
    }
    let Some(((view, page, origin, upper, n), aside)) = backdrop.zip(aside) else {
        snapshot.pop();
        return;
    };
    snapshot.push_clip(&upper);
    snapshot.save();
    snapshot.translate(&origin);
    // (With the Cairo renderer, the page's blurred shadows on whole device pixels
    // from images: GSK draws each of them through a clip of its outline, and under
    // the scrim the whole page is drawn again in every frame.)
    let lighter = software.device.and_then(|device| {
        let tmp = gtk::Snapshot::new();
        view.snapshot_child(&page, &tmp);
        let node = tmp.to_node()?;
        let at = |o: f32, d: f64| o as f64 * device.scale + d;
        let frame = layer.frame_clock().map_or(0, |c| c.frame_counter());
        Some(crate::scaled_cache::shadows_on_grid(&node, device.scale, (at(origin.x(), device.offset.0), at(origin.y(), device.offset.1)), frame).unwrap_or(node))
    });
    // (What the opening or closing box covers whole with opaque pixels is left out: it
    // is drawn over in this frame. Not when it is a part of another box, cut off by it.)
    let hole = flights[n].covers.filter(|_| roots.contains(&n)).and_then(|h| h.intersection(&upper)).map(|h| h.offset_r(-origin.x(), -origin.y()));
    let node = match (lighter, hole) {
        (Some(node), _) => Some(node),
        (None, Some(_)) => {
            let tmp = gtk::Snapshot::new();
            view.snapshot_child(&page, &tmp);
            tmp.to_node()
        }
        (None, None) => None,
    };
    let grid = place.map(|d| crate::occlusion::Grid { scale: d.scale, offset: (origin.x() as f64 * d.scale + d.offset.0, origin.y() as f64 * d.scale + d.offset.1), split: software.device.is_some() });
    let flown = aside.to_node();
    match (node, hole.zip(grid)) {
        (Some(node), Some((hole, grid))) => {
            let lighter = crate::occlusion::without_covered(&node, &hole, grid);
            if crate::occlusion::is_checking()
                && lighter.as_ref().is_none_or(|l| l.as_ptr() != node.as_ptr())
                && let (Some(renderer), Some(device)) = (layer.native().and_then(|n| n.renderer()), place)
            {
                // (Measuring and tests: this frame both ways.)
                let both = |page: Option<&gsk::RenderNode>| {
                    let s = gtk::Snapshot::new();
                    s.push_clip(&bounds);
                    s.push_clip(&upper);
                    s.translate(&origin);
                    if let Some(page) = page {
                        s.append_node(page);
                    }
                    s.translate(&graphene::Point::new(-origin.x(), -origin.y()));
                    s.pop();
                    if let Some(flown) = &flown {
                        s.append_node(flown);
                    }
                    s.pop();
                    s.to_node()
                };
                if let (Some(with), Some(without)) = (both(lighter.as_ref()), both(Some(&node))) {
                    crate::occlusion::check(&renderer, &with, &without, &bounds, device.scale);
                }
            }
            if let Some(node) = lighter {
                snapshot.append_node(&node);
            }
        }
        (Some(node), None) => snapshot.append_node(&node),
        (None, _) => view.snapshot_child(&page, snapshot),
    }
    snapshot.restore();
    snapshot.pop();
    if let Some(node) = flown {
        snapshot.append_node(&node);
    }
    snapshot.pop();
}

/// Which container transform each flight is a part of, if any (by index into
/// `flights`; only the flights in `drawn` are looked at): the innermost flight that
/// draws a box (its ends in `Bounds` mode) whose ends hold the flight's ends, the source
/// in its source and the target in its target. A part is drawn right after its
/// container, above its box and cut off by it (Compose's `ParentClip`), so a row that
/// opens into a page never covers the title and the picture that fly inside it, in
/// whatever order the flights began; flights that aren't parts of one another are drawn
/// as [`in_drawing_order`] says, each with its parts. By the boxes, not by the widgets:
/// an end that is gone (a pane built again for another item) was where it was
/// captured.
fn parts_of(flights: &[Flight], drawn: &[usize]) -> Vec<Option<usize>> {
    let holds = |outer: Rect, inner: Rect| {
        const SLACK: f64 = 0.5;
        inner.x >= outer.x - SLACK && inner.y >= outer.y - SLACK && inner.x + inner.w <= outer.x + outer.w + SLACK && inner.y + inner.h <= outer.y + outer.h + SLACK
    };
    let is_box = |f: &Flight| f.container.is_some() || f.source.container.is_some() || f.target.as_ref().is_some_and(|t| t.container.is_some());
    let size = |f: &Flight| f.source.rect.w * f.source.rect.h + f.target.as_ref().map_or(0.0, |t| t.rect.w * t.rect.h);
    let mut parents = vec![None; flights.len()];
    for &n in drawn {
        let part = &flights[n];
        let inside = |c: &Flight| {
            holds(c.source.rect, part.source.rect)
                && match (&c.target, &part.target) {
                    (Some(a), Some(b)) => holds(a.rect, b.rect),
                    (None, None) => true,
                    _ => false,
                }
        };
        // (Two boxes that hold each other, the same ends: the one that began first is
        // the container.)
        let held = |c: &Flight| {
            holds(part.source.rect, c.source.rect)
                && match (&part.target, &c.target) {
                    (Some(a), Some(b)) => holds(a.rect, b.rect),
                    _ => true,
                }
        };
        parents[n] = drawn
            .iter()
            .copied()
            .filter(|&m| m != n && is_box(&flights[m]) && inside(&flights[m]))
            .filter(|&m| m < n || !is_box(part) || !held(&flights[m]))
            .min_by(|&a, &b| size(&flights[a]).total_cmp(&size(&flights[b])).then(a.cmp(&b)));
    }
    // (Never a loop, however the boxes lie within half a pixel of each other: a flight
    // whose containers lead back to it is drawn in its own place.)
    for n in 0..parents.len() {
        let mut seen = vec![n];
        let mut at = parents[n];
        while let Some(m) = at {
            if seen.contains(&m) {
                parents[n] = None;
                break;
            }
            seen.push(m);
            at = parents[m];
        }
    }
    parents
}

/// Flights that aren't parts of one another (`order`: by index into `flights`, in the
/// order they began) in the order they are drawn: as they began, but for container
/// transforms, where one that opens (towards its larger end) comes above one that
/// closes, wherever they are in the order: the screen that comes is drawn above the one
/// that goes, as a pane that closes into its row while another row opens into the pane.
/// The others keep their places.
fn in_drawing_order(flights: &[Flight], mut order: Vec<usize>) -> Vec<usize> {
    let boxed = |f: &Flight| f.stage == Stage::Flying && !f.crossfade && f.container.is_some() && f.target.is_some();
    let slots: Vec<usize> = (0..order.len()).filter(|&i| boxed(&flights[order[i]])).collect();
    let mut boxes: Vec<usize> = slots.iter().map(|&i| order[i]).collect();
    boxes.sort_by_key(|&n| flights[n].content_from_target);
    for (slot, n) in slots.into_iter().zip(boxes) {
        order[slot] = n;
    }
    order
}

/// What [`draw_flights`] draws with, for one flight and the parts in it.
struct Draw<'a> {
    snapshot: &'a gtk::Snapshot,
    flights: &'a mut Vec<Flight>,
    pictures: &'a mut Pictures,
    layer: &'a TransitionLayer,
    bounds: &'a graphene::Rect,
    layer_rect: Rect,
    rise: f64,
    now: f64,
    software: Software,
    /// Where the layer is on the device pixels, with any renderer.
    place: Option<crate::software::Device>,
    /// For the window's hook (above the dialogs).
    window: bool,
    /// What each flight is a part of ([`parts_of`]).
    parents: &'a [Option<usize>],
}

impl Draw<'_> {
    /// Flight `n`, then the parts in it, above its box and cut off by it.
    fn one(&mut self, n: usize) {
        let snapshot = self.snapshot;
        let flight = &mut self.flights[n];
        let Some((rect, _)) = flight.drawn else { return };
        // One that has nothing to fly to any more goes on, a little larger and fainter
        // in every frame, until it is gone (it stays out of sight then: its source has
        // a hole until the transition is over).
        let gone = match (flight.lost, flight.stage) {
            (Some(since), _) | (None, Stage::Fading(since)) => Some(((self.now - since) / LOST_FADE).clamp(0.0, 1.0)),
            _ => None,
        };
        let mut outline = None;
        let clip = flight.clip(self.layer_rect);
        if gone != Some(1.0) {
            let rect = gone.map_or(rect, |gone| {
                let more = self.rise * gone;
                Rect::new(rect.x - rect.w * more / 2.0, rect.y - rect.h * more / 2.0, rect.w * (1.0 + more), rect.h * (1.0 + more))
            });
            let look = flight.container.filter(|_| flight.stage == Stage::Flying && !flight.crossfade && flight.target.is_some());
            if let Some(gone) = gone {
                snapshot.push_opacity(1.0 - gone);
            }
            if let Some(look) = look {
                // (A dialog dims the window itself: no scrim of the transform's above it.)
                outline = draw_container(snapshot, flight, &look, rect, self.bounds, clip, self.pictures, self.layer, self.software, self.place.filter(|_| gone.is_none()), !self.window);
            } else {
                if let Some(clip) = clip {
                    snapshot.push_clip(&to_graphene(clip));
                }
                draw_plain(snapshot, flight, rect, self.pictures, self.layer, self.software.grid);
                if clip.is_some() {
                    snapshot.pop();
                }
            }
            if gone.is_some() {
                snapshot.pop();
            }
        }
        let parts = in_drawing_order(self.flights, (0..self.parents.len()).filter(|&m| self.parents[m] == Some(n)).collect());
        if parts.is_empty() {
            return;
        }
        // (Cut off where the box is drawn as a box; else only drawn above it.)
        let cut = outline.map(|outline| (outline, clip));
        if let Some((outline, clip)) = &cut {
            if let Some(clip) = clip {
                snapshot.push_clip(&to_graphene(*clip));
            }
            snapshot.push_rounded_clip(outline);
        }
        for m in parts {
            self.one(m);
        }
        if let Some((_, clip)) = &cut {
            snapshot.pop();
            if clip.is_some() {
                snapshot.pop();
            }
        }
    }
}

/// Where the glyphs of a flight that is text at both ends are drawn in this frame
/// (`rect`: its box; layer coordinates), and the source's glyphs (what the content drawn
/// has to be like). `None` unless both ends show the same text laid out alike (see
/// [`Glyphs::alike`]).
///
/// The box of a label is rarely its text: a minimum width, the height of the row it is
/// in, its alignment in a wider box. Two boxes' ratio is then not the ratio of the two
/// font sizes, and content scaled from one box into the other lands with glyphs of
/// another size than the end's. So text is flown by its glyphs: where they are in each
/// end's box (as parts of the box) goes from the source's to the target's with the
/// flight's look (0 at the source, 1 at the target), in the box as it is drawn, and the
/// content's glyphs are scaled into that by the element's `scale-fit`. In the first
/// frame they are the source's glyphs, in the last the target's, whatever the boxes.
/// (Compose's `sharedBounds` of a `Text` and Android's `ChangeBounds` of a `TextView`
/// have the text's box be its text: wrap-content text, a box that is the glyphs' line.)
fn glyphs_way(flight: &Flight, rect: Rect) -> Option<(Rect, Glyphs)> {
    let target = flight.target.as_ref()?;
    let (from, to) = (flight.source.glyphs()?, target.glyphs()?);
    let (a, b) = (flight.source.rect, target.rect);
    if !from.alike(&to) || a.w <= 0.0 || a.h <= 0.0 || b.w <= 0.0 || b.h <= 0.0 {
        return None;
    }
    let part = |g: Glyphs, r: Rect| [g.ink.x / r.w, g.ink.y / r.h, g.ink.w / r.w, g.ink.h / r.h];
    let (pa, pb) = (part(from, a), part(to, b));
    let m = flight.mix_now().clamp(0.0, 1.0);
    let p: [f64; 4] = std::array::from_fn(|i| pa[i] + (pb[i] - pa[i]) * m);
    Some((Rect::new(rect.x + p[0] * rect.w, rect.y + p[1] * rect.h, p[2] * rect.w, p[3] * rect.h), from))
}

/// Where content is drawn to put its glyphs where `way` ([`glyphs_way`]) says: its top
/// left corner and its scale. `None` for content that isn't that text, or isn't scaled
/// (`SharedResize::Clip`).
fn by_glyphs(way: Option<(Rect, Glyphs)>, content: &Content, spec: ResizeSpec) -> Option<(f64, f64, f64, f64)> {
    let (t, from) = way?;
    let drawn = content.text().filter(|g| g.alike(&from) && spec.resize == SharedResize::Scale)?;
    let fitted = spec.fit.place((drawn.ink.w, drawn.ink.h), (t.w, t.h), spec.align);
    Some((t.x + fitted.dx - drawn.ink.x * fitted.sx, t.y + fitted.dy - drawn.ink.y * fitted.sy, fitted.sx, fitted.sy))
}

/// One flight that isn't a container transform: held at its source, crossfading in
/// place, or one content moved and scaled.
fn draw_plain(snapshot: &gtk::Snapshot, flight: &mut Flight, rect: Rect, pictures: &mut Pictures, layer: &TransitionLayer, grid: Option<f64>) {
    match flight.stage {
        Stage::Waiting | Stage::Fading(_) => {
            // Held at the source, drawn by the layer only when the element doesn't
            // draw itself there (it is gone, or hidden for the flight).
            let shows_itself = flight.source.element_with(&flight.key).is_some_and(|e| e.is_there() && !e.is_hidden_in_place());
            if shows_itself {
                return;
            }
            let spec = flight.source.spec;
            if let Some(content) = flight.source.record() {
                draw_in_place(snapshot, &content, rect, 1.0, grid);
                flight.last_content = Some((content, spec));
            }
        }
        Stage::Flying if flight.crossfade => {
            let p = flight.progress.clamp(0.0, 1.0);
            let source_rect = flight.source.rect;
            if let Some(content) = flight.source.record() {
                draw_in_place(snapshot, &content, source_rect, 1.0 - p, grid);
            }
            if let Some(target) = flight.target.as_mut() {
                let target_rect = target.rect;
                let spec = target.spec;
                if let Some(content) = target.record() {
                    draw_in_place(snapshot, &content, target_rect, p, grid);
                    flight.last_content = Some((content, spec));
                }
            }
        }
        Stage::Flying => {
            let way = glyphs_way(flight, rect);
            let end = if flight.content_from_target { flight.target.as_mut() } else { Some(&mut flight.source) };
            let Some(end) = end else { return };
            let spec = end.spec;
            let frozen = &mut flight.frozen[flight.content_from_target as usize];
            let live = drawn_live(end, frozen, grid, |content| match spec.resize {
                SharedResize::Clip => (1.0, 1.0),
                _ => match by_glyphs(way, content, spec) {
                    Some((_, _, sx, sy)) => (sx, sy),
                    None => {
                        let fitted = spec.fit.place(content.size, (rect.w, rect.h), spec.align);
                        (fitted.sx, fitted.sy)
                    }
                },
            });
            if let Some((content, picture)) = live.map(|live| (live, false)).or_else(|| flown(end, frozen, pictures, layer, false)) {
                match by_glyphs(way, &content, spec) {
                    Some((x, y, sx, sy)) => {
                        let _ = append_scaled(snapshot, &content, x, y, sx, sy, 1.0, grid);
                    }
                    None => draw_content(snapshot, &content, spec, rect, 1.0, grid),
                }
                flight.last_content = Some((content, spec));
                flight.from_picture = picture;
            }
        }
    }
}

/// What to draw under the container transforms of the navigation that is followed, if
/// one of them is all of the upper page: the lower page, where the view draws the upper
/// one (the view, the page, where the view is in the layer, and the upper page's box
/// there).
///
/// The view slides the upper page in over the lower one and cuts the lower one off at
/// its edge. With its content flying, the upper page is nothing but the background, and
/// what should be seen behind the box is the screen it opens from. The lower page stays
/// where it is during a navigation, so drawing it again where the upper page is (its
/// render node as the view drew it in this frame) puts that screen back, whole.
/// The navigation view and its lower page, where the view is in the layer, the upper
/// page's part of it, and the flight drawn as the whole upper page (see [`backdrop`]).
type Backdrop = (gtk::Widget, gtk::Widget, graphene::Point, graphene::Rect, usize);

fn backdrop(nav: &Nav, flights: &[Flight], layer: &TransitionLayer) -> Option<Backdrop> {
    let run = nav.run.as_ref()?;
    if !run.lower.is_mapped() || !run.upper.is_mapped() {
        return None;
    }
    let area = run.view.compute_bounds(layer)?;
    let covers = |r: Rect| {
        r.x <= area.x() as f64 + 0.5 && r.y <= area.y() as f64 + 0.5 && r.x + r.w >= (area.x() + area.width()) as f64 - 0.5 && r.y + r.h >= (area.y() + area.height()) as f64 - 0.5
    };
    let whole_page = flights.iter().position(|f| {
        let open = if f.content_from_target { f.target.as_ref() } else { Some(&f.source) };
        f.transition == run.transition
            && f.stage == Stage::Flying
            && !f.crossfade
            && f.container.is_some()
            && open.is_some_and(|end| covers(end.rect) && end.page.as_ref().is_some_and(|(page, _)| page.upgrade().as_ref() == Some(&run.upper)))
    });
    let n = whole_page?;
    // (A page still all out at the edge, as in the first frame of a push, covers nothing
    // of the view yet; the box still takes the place of the slide. Without it the view's
    // shade was put back for that frame, at the opacity it had when it was left out.)
    let upper = run.upper.compute_bounds(layer)?.intersection(&area).unwrap_or_else(graphene::Rect::zero);
    Some((run.view.clone(), run.lower.clone(), graphene::Point::new(area.x(), area.y()), upper, n))
}

/// How the flights are drawn with software rendering (GTK's Cairo renderer).
#[derive(Clone, Copy)]
struct Software {
    /// Device pixels per unit, where the full look can be drawn the cheaper way (see
    /// [`crate::software::pixels_of`]).
    grid: Option<f64>,
    /// Where the layer is on the device pixels, with any software rendering.
    device: Option<crate::software::Device>,
    /// The lighter scrim and shadow ([`crate::SharedEffects::Light`]).
    light: bool,
}

/// The scrim over `layer_bounds`, but for where an opaque box (`inside`: the part of
/// it whose pixels it covers whole) is drawn over it anyway: the same pixels, less to
/// blend with software rendering.
fn append_scrim(snapshot: &gtk::Snapshot, scrim: &gdk::RGBA, layer_bounds: &graphene::Rect, inside: Option<graphene::Rect>) {
    let Some(hole) = inside.filter(|r| r.width() > 0.0 && r.height() > 0.0).and_then(|r| r.intersection(layer_bounds)) else {
        snapshot.append_color(scrim, layer_bounds);
        return;
    };
    let (x0, y0, x1, y1) = (layer_bounds.x(), layer_bounds.y(), layer_bounds.x() + layer_bounds.width(), layer_bounds.y() + layer_bounds.height());
    let (hx0, hy0, hx1, hy1) = (hole.x(), hole.y(), hole.x() + hole.width(), hole.y() + hole.height());
    for (l, t, r, b) in [(x0, y0, x1, hy0), (x0, hy1, x1, y1), (x0, hy0, hx0, hy1), (hx1, hy0, x1, hy1)] {
        if r > l && b > t {
            snapshot.append_color(scrim, &graphene::Rect::new(l, t, r - l, b - t));
        }
    }
}

/// The part of a container transform's box drawn at `rect` (cut off by `clip`) that its
/// colour covers whole, if the colour is opaque: the box inside its rounded corners
/// (each corner's arc meets it at 45°). In the layer's coordinates, not yet on device
/// pixels. Whether anything above the box makes it fainter is the caller's to know.
fn box_inner(flight: &Flight, look: &ContainerTransform, rect: Rect, clip: Option<Rect>) -> Option<Rect> {
    look.color.filter(|c| c.alpha() >= 1.0)?;
    box_interior(flight, look, rect, clip)
}

/// The part of a container transform's box drawn at `rect` (cut off by `clip`) inside
/// its rounded corners, whatever is drawn there.
fn box_interior(flight: &Flight, look: &ContainerTransform, rect: Rect, clip: Option<Rect>) -> Option<Rect> {
    let target = flight.target.as_ref()?;
    let openness = flight.openness(flight.mix_now()).clamp(0.0, 1.0);
    let (closed, open) = if flight.content_from_target { (&flight.source, target) } else { (target, &flight.source) };
    let radius = look.radius(closed.radius, open.radius, openness).min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    let k = radius * (1.0 - std::f64::consts::FRAC_1_SQRT_2);
    let inner = Rect::new(rect.x + k, rect.y + k, rect.w - 2.0 * k, rect.h - 2.0 * k);
    Some(clip.map_or(inner, |c| overlap(inner, c)))
}

/// What the box drawn at `rect` covers whole with opaque pixels, from what was drawn in
/// it (`parts`: its colour and the contents drawn at full opacity where they are opaque,
/// already cut to the box's rounded inside, in the layer's coordinates): the largest of
/// them on whole device pixels, two device pixels in from its edge (so nothing between
/// pixels or sampled from a picture's edge reaches it; see [`crate::occlusion`]). `None`
/// when it may hide nothing: switched off, not on whole device pixels.
fn box_covers(parts: &[Rect], place: Option<crate::software::Device>) -> Option<graphene::Rect> {
    if !crate::occlusion::is_on() {
        return None;
    }
    let device = place?;
    let margin = (2.0 / device.scale) as f32;
    parts
        .iter()
        .map(|r| {
            let inside = device.inside(&to_graphene(*r));
            graphene::Rect::new(inside.x() + margin, inside.y() + margin, inside.width() - 2.0 * margin, inside.height() - 2.0 * margin)
        })
        .filter(|h| h.width() > 0.0 && h.height() > 0.0)
        .max_by(|a, b| (a.width() * a.height()).total_cmp(&(b.width() * b.height())))
}

/// The shadow under a container transform's box: a soft wide one and a tight one
/// (offset down, blur radius, opacity), like the ones libadwaita lifts its cards and
/// dialogs with.
const SHADOWS: [(f32, f32, f32); 2] = [(6.0, 24.0, 0.18), (1.0, 4.0, 0.14)];

/// One flight in `Bounds` mode: the container transform (see [`ContainerTransform`]).
/// From below: the scrim over the whole layer, the box's shadow, and in the box's
/// rounded outline its colour and the two ends' contents, each scaled to the box.
/// `software`: how it is drawn with software rendering; `opaque`: where the layer is on
/// the device pixels when nothing above it is fainter (`None`: a flight fading out, or
/// not on whole device pixels). Records what the box covers whole in `flight.covers`.
#[allow(clippy::too_many_arguments)]
fn draw_container(
    snapshot: &gtk::Snapshot,
    flight: &mut Flight,
    look: &ContainerTransform,
    rect: Rect,
    layer_bounds: &graphene::Rect,
    clip: Option<Rect>,
    pictures: &mut Pictures,
    layer: &TransitionLayer,
    software: Software,
    opaque: Option<crate::software::Device>,
    scrim: bool,
) -> Option<gsk::RoundedRect> {
    let grid = software.grid;
    let opens = flight.content_from_target;
    let openness = flight.openness(flight.mix_now()).clamp(0.0, 1.0);
    let inner = box_inner(flight, look, rect, clip);
    let interior = box_interior(flight, look, rect, clip);
    flight.covers = None;
    let Flight { source, target: Some(target), frozen, looked, .. } = flight else { return None };
    let [frozen_source, frozen_target] = frozen;
    let [looked_source, looked_target] = looked;
    let (closed, open) = if opens {
        ((source, frozen_source, looked_source), (&mut *target, frozen_target, looked_target))
    } else {
        ((&mut *target, frozen_target, looked_target), (source, frozen_source, looked_source))
    };
    let radius = look.radius(closed.0.radius, open.0.radius, openness).min(rect.w / 2.0).min(rect.h / 2.0).max(0.0);
    if let Some(scrim) = look.scrim_at(openness).filter(|_| scrim) {
        // (With software rendering, not under a box that covers it: its colour is
        // opaque, so are the pixels inside its corners.)
        let inside = software.device.filter(|_| (software.light || crate::software::is_on()) && opaque.is_some()).zip(inner).map(|(device, inner)| device.inside(&to_graphene(inner)));
        append_scrim(snapshot, &scrim, layer_bounds, inside);
    }
    if rect.w <= 0.0 || rect.h <= 0.0 {
        return None;
    }
    // (The scrim is over everything; the box is cut off where its ends are.)
    if let Some(clip) = clip {
        snapshot.push_clip(&to_graphene(clip));
    }
    let outline = gsk::RoundedRect::from_rect(to_graphene(rect), radius as f32);
    let lift = look.lift(openness) as f32;
    if lift > 0.0 {
        for (down, blur, opacity) in SHADOWS {
            let color = gdk::RGBA::new(0.0, 0.0, 0.0, opacity * lift);
            // (With software rendering, the same pixels without blurring the whole
            // outline in every frame; see `software`.)
            // (Lighter: kept from frame to frame, on whole pixels.)
            let light = software.device.filter(|_| software.light).and_then(|device| crate::software::light_shadow_node(&outline, &color, down, blur, device));
            // (Full: put together from references kept from frame to frame, once they
            // are rendered between frames; until then the small one blurred again.)
            let kept = light.is_none().then(|| grid.and_then(|scale| crate::software::kept_shadow_node(&outline, &color, down, blur, scale, layer.frame_clock().as_ref()))).flatten();
            if let Some(node) = light.or(kept) {
                snapshot.append_node(&node);
            } else if !grid.is_some_and(|scale| crate::software::shadow(snapshot, &outline, &color, down, blur, scale)) {
                snapshot.append_outset_shadow(&outline, &color, 0.0, down, 0.0, blur);
            }
        }
    }
    let fit = look.fit.resolve((closed.0.rect.w, closed.0.rect.h), (open.0.rect.w, open.0.rect.h));
    let (closed_opacity, open_opacity) = look.opacities(openness);
    // (Which ends show a little further on, either way: an end that isn't seen yet gets
    // its picture a few frames before it shows, not all in the first frame.)
    let (closed_soon, open_soon) = {
        let (a, b) = look.opacities((openness - SOON).max(0.0));
        let (c, d) = look.opacities((openness + SOON).min(1.0));
        (a.max(c) > 0.0, b.max(d) > 0.0)
    };
    let mut from_picture = false;
    // (What covers the box whole with opaque pixels: its colour, and the contents drawn
    // at full opacity where they are opaque.)
    let mut covering: Vec<Rect> = inner.into_iter().collect();
    // (What is drawn of each end in this frame.)
    let mut drawn: [Option<Content>; 2] = [None, None];
    // Two whole screens of content, scaled and faded: text in them is worth a picture
    // from the first frame it is seen in (a frame of scaled text costs more than taking
    // one), and an end that isn't seen yet gets its picture a little ahead of the frame
    // that shows it. (An end that is drawn anew in every frame gets one picture too
    // many, then flies live.) What each end draws in this frame, the lower one first.
    let mut content_of = |(end, frozen, looked): (&mut End, &mut Option<Content>, &mut bool), opacity: f64, soon: bool| -> Option<(Content, bool)> {
        if opacity <= 0.0 && !soon {
            return None;
        }
        let live = drawn_live(end, frozen, grid, |content| {
            let (scale, _, _) = fit.place(content.size, rect);
            (scale, scale)
        });
        let got = match live {
            Some(live) => (live, false),
            None => {
                let eager = !std::mem::replace(looked, true);
                flown(end, frozen, pictures, layer, eager)?
            }
        };
        (opacity > 0.0).then_some(got)
    };
    let (lower, upper) = if look.fade.open_on_top() {
        let lower = content_of(closed, closed_opacity, closed_soon).map(|(c, p)| (c, p, closed_opacity, 0));
        (lower, content_of(open, open_opacity, open_soon).map(|(c, p)| (c, p, open_opacity, 1)))
    } else {
        let lower = content_of(open, open_opacity, open_soon).map(|(c, p)| (c, p, open_opacity, 1));
        (lower, content_of(closed, closed_opacity, closed_soon).map(|(c, p)| (c, p, closed_opacity, 0)))
    };
    let draw_end = |snapshot: &gtk::Snapshot, (content, _, opacity, _): &(Content, bool, f64, usize)| {
        let (scale, x, y) = fit.place(content.size, rect);
        append_scaled(snapshot, content, x, y, scale, scale, *opacity, grid)
    };
    let fill = |snapshot: &gtk::Snapshot| {
        if let Some(color) = look.color {
            snapshot.append_color(&color, &to_graphene(rect));
        }
    };
    // With Cairo, where the upper end covers the box whole with opaque pixels (drawn at
    // full opacity, where GSK says its drawing is opaque, on whole device pixels two in
    // from its edge as in `box_covers`), the box's colour and the lower end below it
    // are drawn only around that: every pixel there is the upper end's (see
    // `crate::occlusion`). Not on the GPU (its filtering of a picture isn't quite
    // opaque, and GSK leaves out what is under an opaque node there itself).
    let hole = upper.as_ref().filter(|u| u.2 >= 1.0 && software.device.is_some()).and_then(|(content, ..)| {
        let (o, interior) = (content.opaque?, interior?);
        let (scale, x, y) = fit.place(content.size, rect);
        let (x, y, sx, sy) = placement(content, x, y, scale, scale, grid);
        let placed = Rect::new(x + o.x() as f64 * sx, y + o.y() as f64 * sy, o.width() as f64 * sx, o.height() as f64 * sy);
        box_covers(&[overlap(placed, interior)], opaque)
    });
    snapshot.push_rounded_clip(&outline);
    let mut lower_at = None;
    match hole.zip(opaque) {
        None => {
            fill(snapshot);
            lower_at = lower.as_ref().and_then(|l| draw_end(snapshot, l));
        }
        Some((hole, device)) => {
            let under = gtk::Snapshot::new();
            fill(&under);
            if let Some(l) = &lower {
                lower_at = draw_end(&under, l);
            }
            if let Some(node) = under.to_node() {
                let grid = crate::occlusion::Grid { scale: device.scale, offset: device.offset, split: true };
                let lighter = crate::occlusion::without_covered(&node, &hole, grid);
                if crate::occlusion::is_checking()
                    && lighter.as_ref().is_none_or(|l| l.as_ptr() != node.as_ptr())
                    && let Some(renderer) = layer.native().and_then(|n| n.renderer())
                {
                    // (Measuring and tests: the box both ways, drawn as it was before.)
                    let both = |below: Option<&gsk::RenderNode>| {
                        let s = gtk::Snapshot::new();
                        s.push_rounded_clip(&outline);
                        match below {
                            Some(below) => s.append_node(below),
                            None => {
                                fill(&s);
                                if let Some(l) = &lower {
                                    draw_end(&s, l);
                                }
                            }
                        }
                        if let Some(u) = &upper {
                            draw_end(&s, u);
                        }
                        s.pop();
                        s.to_node()
                    };
                    let with = match &lighter {
                        Some(l) => both(Some(l)),
                        None => both(Some(&gsk::ContainerNode::new(&[]).upcast())),
                    };
                    if let (Some(with), Some(without)) = (with, both(None)) {
                        crate::occlusion::check(&renderer, &with, &without, layer_bounds, device.scale);
                    }
                }
                if lighter.as_ref().is_none_or(|l| l.as_ptr() != node.as_ptr()) {
                    crate::occlusion::count_box();
                }
                if let Some(node) = lighter {
                    snapshot.append_node(&node);
                }
            }
        }
    }
    let upper_at = upper.as_ref().and_then(|u| draw_end(snapshot, u));
    for (end, at) in [(lower, lower_at), (upper, upper_at)] {
        let Some((content, picture, opacity, which)) = end else { continue };
        from_picture |= picture;
        // (With Cairo only: pixman's interpolation between a picture's opaque pixels
        // comes out opaque, a GPU's texture filtering not quite, so a hair of what is
        // below shows through there and may round a pixel the other way.)
        if let (Some(o), Some((x, y, sx, sy)), Some(interior)) = (content.opaque, at, interior)
            && opacity >= 1.0
            && software.device.is_some()
        {
            let placed = Rect::new(x + o.x() as f64 * sx, y + o.y() as f64 * sy, o.width() as f64 * sx, o.height() as f64 * sy);
            covering.push(overlap(placed, interior));
        }
        drawn[which] = Some(content);
    }
    snapshot.pop();
    if clip.is_some() {
        snapshot.pop();
    }
    flight.from_picture = from_picture;
    flight.covers = box_covers(&covering, opaque);
    // A flight that takes over comes from this one's target, with what was drawn of it
    // (none: that end isn't seen yet, and the flight that takes over records it then).
    let [closed_drawn, open_drawn] = drawn;
    let target_drawn = if opens { open_drawn } else { closed_drawn };
    flight.last_content = target_drawn.zip(flight.target.as_ref().map(|t| t.spec));
    Some(outline)
}

/// Once per frame while anything shared is going on: time moves, what has landed is
/// drawn in place again, what ended is told.
fn tick(layer: &TransitionLayer, frame_clock: &gdk::FrameClock) -> glib::ControlFlow {
    let imp = layer.imp();
    // (The time of this frame, for what the answers start.)
    imp.clock_now.set(imp.shared.borrow_mut().clock.tick(frame_clock));
    // Before this frame is laid out: a list that is scrolled now has its row in it.
    answer(layer);
    let idle = {
        let mut guard = imp.shared.borrow_mut();
        let shared = &mut *guard;
        let now = shared.clock.tick(frame_clock);
        imp.clock_now.set(now);
        let pictures = &mut shared.pictures;
        let mut seen = Vec::new();
        shared.flights.retain(|f| {
            let done = match f.stage {
                Stage::Waiting => false,
                Stage::Fading(since) => now - since >= LOST_FADE,
                // (One that lost its target on the way fades out all the way, even when
                // the transition comes to rest first.)
                Stage::Flying => {
                    f.transition.settled_at(now)
                        && f.carry.as_ref().is_none_or(|c| c.is_settled(now))
                        && f.mix_carry.as_ref().is_none_or(|c| c.is_settled(now))
                        && f.adopt.is_none()
                        && f.lost.is_none_or(|since| now - since >= LOST_FADE)
                }
            };
            if done {
                f.release();
                // Where each end's text was, for a place that stands in for it later.
                if f.stage == Stage::Flying {
                    for end in std::iter::once(&f.source).chain(f.target.as_ref()).filter(|e| e.glyphs_at.is_none() && !e.place_only) {
                        if let Some(glyphs) = end.content.as_ref().and_then(Content::text)
                            && end.element_with(&f.key).is_some()
                        {
                            seen.push(SeenText { key: f.key.clone(), element: end.element.clone(), size: (end.rect.w, end.rect.h), glyphs });
                        }
                    }
                }
                // Content with text that flew live and is still shown: a picture of it,
                // taken now that it has landed, is there for the way back.
                // (A container transform drew both ends.)
                let larger = if f.content_from_target { f.target.as_ref() } else { Some(&f.source) };
                let smaller = if f.content_from_target { Some(&f.source) } else { f.target.as_ref() };
                for end in [larger, smaller.filter(|_| f.container.is_some())] {
                    if f.stage == Stage::Flying
                        && !f.crossfade
                        && let Some(element) = end.filter(|e| e.live).and_then(|e| e.element.upgrade())
                        && element.picture() == SharedPicture::Auto
                        && element.is_there()
                    {
                        pictures.warm_later(&element);
                    }
                }
            }
            !done
        });
        for text in seen {
            shared.seen_text.retain(|s| !(s.key == text.key && s.element == text.element) && s.element.upgrade().is_some());
            shared.seen_text.push(text);
        }
        if shared.seen_text.len() > SEEN_TEXT {
            let extra = shared.seen_text.len() - SEEN_TEXT;
            shared.seen_text.drain(..extra);
        }
        shared.finish_empty();
        let idle = shared.is_idle();
        if idle {
            shared.tick = None;
            shared.clock.stopped();
            crate::scaled_cache::forget_on_grid();
        }
        idle
    };
    flush(layer);
    if idle {
        schedule_warm(layer);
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

/// An element's `picture` changed: one that always flies as a picture gets the renderer
/// ready for it while nothing moves (the first picture a renderer makes takes long).
pub(crate) fn picture_policy_changed(layer: &TransitionLayer, element: &SharedElement) {
    if !primes(element) {
        return;
    }
    {
        let mut shared = layer.imp().shared.borrow_mut();
        if shared.pictures.primed {
            return;
        }
        shared.pictures.prime_later(element);
    }
    schedule_warm(layer);
}

/// Whether `element` is one to get the renderer ready with: it will fly as a picture
/// from its first frame (always one, or a container, whose text is).
fn primes(element: &SharedElement) -> bool {
    match element.picture() {
        SharedPicture::Always => true,
        SharedPicture::Auto => element.mode() == crate::SharedMode::Bounds,
        SharedPicture::Never => false,
    }
}

/// Ask for a frame in which to take a picture, if any are waiting and nothing moves.
fn schedule_warm(layer: &TransitionLayer) {
    {
        let mut shared = layer.imp().shared.borrow_mut();
        if !shared.pictures.waiting() || shared.pictures.warm_scheduled || !shared.is_idle() {
            return;
        }
        shared.pictures.warm_scheduled = true;
    }
    glib::timeout_add_local_once(
        std::time::Duration::from_millis(WARM_PAUSE),
        glib::clone!(
            #[weak]
            layer,
            move || {
                layer.imp().shared.borrow_mut().pictures.warm_scheduled = false;
                // Taken in the layer's snapshot: everything is laid out there.
                if layer.is_mapped() {
                    layer.queue_draw();
                }
            }
        ),
    );
}

/// In a frame in which nothing flies: take one of the pictures that wait.
fn warm(layer: &TransitionLayer) {
    let more = {
        let mut guard = layer.imp().shared.borrow_mut();
        let shared = &mut *guard;
        if !shared.pictures.waiting() || shared.pictures.warm_scheduled || !shared.is_idle() || shared.nav.run.is_some() {
            return;
        }
        // The renderer's first picture first: of the first of them that is on screen
        // (the others are there for nothing else).
        let priming = !shared.pictures.primed && !shared.pictures.prime.is_empty();
        let element = if priming {
            let at = shared.pictures.prime.iter().position(|e| e.upgrade().is_some_and(|e| e.is_mapped() && primes(&e)));
            let element = at.and_then(|at| shared.pictures.prime[at].upgrade());
            shared.pictures.prime.retain(|e| e.upgrade().is_some_and(|e| Some(&e) != element.as_ref()));
            if element.is_none() {
                // None of them is on screen yet: they ask again when they are.
                shared.pictures.prime.clear();
            }
            element
        } else {
            shared.pictures.prime.clear();
            (!shared.pictures.warm.is_empty()).then(|| shared.pictures.warm.remove(0).upgrade()).flatten()
        };
        if let Some(element) = element.filter(|e| e.is_mapped() && e.picture() != SharedPicture::Never)
            && let Some(now) = element.record()
            && element.warm_picture(&now).is_none()
            && (priming || (element.picture() == SharedPicture::Auto && element.has_text(&now.node)))
        {
            shared.pictures.new_frame();
            shared.pictures.take(&element, &now);
            if shared.pictures.primed {
                shared.pictures.prime.clear();
            }
        }
        shared.pictures.waiting()
    };
    if more {
        schedule_warm(layer);
    }
}

/// What a [`Request`] is about, as of now.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Case {
    /// A navigation's key that has no flight (its element is on the page that leaves).
    Unpaired,
    /// A flight held at its source, waiting for a target (an app's own transition).
    Waiting,
    /// A flight whose target went away on the way.
    Midway,
}

/// Ask where the keys that have nowhere to fly to go, and do what the answers say. From
/// the frame clock's update phase, never from a snapshot: a handler scrolls a list.
fn answer(layer: &TransitionLayer) {
    let imp = layer.imp();
    let requests = {
        let mut guard = imp.shared.borrow_mut();
        let shared = &mut *guard;
        let mut requests = std::mem::take(&mut shared.requests);
        // What was said to come and hasn't: the layer does what it can by itself.
        let wall = glib::monotonic_time();
        let flights = &shared.flights;
        let mut late = Vec::new();
        for (request, until) in std::mem::take(&mut shared.expecting) {
            if request.transition.is_finished() || flights.iter().any(|f| f.key == request.key) {
                continue;
            }
            if wall >= until {
                late.push(request);
            } else {
                shared.expecting.push((request, until));
            }
        }
        requests.append(&mut late);
        requests
    };
    if requests.is_empty() {
        return;
    }
    let asks = glib::subclass::SignalId::lookup("resolve", TransitionLayer::static_type()).is_some_and(|id| glib::signal::signal_has_handler_pending(layer, id, None, false));
    for request in requests {
        if request.transition.is_finished() {
            continue;
        }
        let Some(case) = case_of(layer, &request) else { continue };
        let said = match early_answer(layer, &request) {
            Some(said) => said,
            None if asks && !request.quiet => layer.emit_by_name::<Option<Resolve>>("resolve", &[&request.key]).unwrap_or_default(),
            None => Resolve::Auto,
        };
        // (A handler may have changed anything.)
        if case_of(layer, &request) != Some(case) {
            continue;
        }
        carry_out(layer, request, case, said);
    }
    layer.queue_draw();
}

fn case_of(layer: &TransitionLayer, request: &Request) -> Option<Case> {
    let shared = layer.imp().shared.borrow();
    match shared.flights.iter().find(|f| f.key == request.key) {
        Some(flight) if flight.transition != request.transition => None,
        Some(flight) => match &flight.target {
            None if flight.stage == Stage::Waiting => Some(Case::Waiting),
            Some(target) if !target.live && !target.place_only && flight.lost.is_none() && flight.stage == Stage::Flying => Some(Case::Midway),
            _ => None,
        },
        None => (request.source.is_some() && shared.nav.run.as_ref().is_some_and(|run| run.transition == request.transition)).then_some(Case::Unpaired),
    }
}

/// A list view that has a key's item: where, and where the item's element is beyond
/// the list's edge (with what the list shows of itself).
struct Found {
    list: gtk::Widget,
    position: u32,
    edge: Option<(Rect, Rect)>,
}

/// Look for `request`'s item in the list views on the screen its target would be on.
fn find(layer: &TransitionLayer, request: &Request) -> Option<Found> {
    let pages = request.page.as_ref().map(|(page, view)| (page.upgrade(), view.upgrade()));
    find_key(layer, &request.key, pages)
}

/// Look for `key`'s item in the list views on a page of a navigation view (the page and
/// the view), or else under the layer.
fn find_key(layer: &TransitionLayer, key: &SharedKey, pages: Option<(Option<gtk::Widget>, Option<gtk::Widget>)>) -> Option<Found> {
    let item = key.as_item()?;
    let root = match &pages {
        Some((page, _)) => page.clone()?,
        None => layer.child()?,
    };
    let lists = resolve::lists_under(&root);
    if lists.is_empty() {
        return None;
    }
    // The elements that are there with an item for a key (and the same name): their
    // rows say where the others are.
    let keyed: Vec<(SharedElement, usize)> = {
        let shared = layer.imp().shared.borrow();
        shared
            .elements
            .iter()
            .filter(|(k, _)| k.as_name() == key.as_name())
            .filter_map(|(key, list)| Some((resolve::ptr(key.as_item()?), list)))
            .flat_map(|(item, list)| list.iter().filter_map(|e| e.upgrade()).filter(|e| e.is_placed()).map(move |e| (e, item)))
            .collect()
    };
    // (Everything at rest: without the slide of the page it is on.)
    let (dx, dy) = match &pages {
        Some((Some(page), Some(view))) => page_offset(page, view),
        _ => (0.0, 0.0),
    };
    let at_rest = |b: graphene::Rect| Rect::new(b.x() as f64 - dx, b.y() as f64 - dy, b.width() as f64, b.height() as f64);
    // A list with the key's elements in its rows first: another list on the same model
    // (without them) says nothing about where they are.
    let (with, without): (Vec<gtk::Widget>, Vec<gtk::Widget>) = lists.into_iter().partition(|list| keyed.iter().any(|(element, _)| element.is_under(list)));
    for list in with.into_iter().chain(without) {
        let Some(model) = resolve::model_of(&list) else { continue };
        let here: Vec<&(SharedElement, usize)> = keyed.iter().filter(|(element, _)| element.is_under(&list)).collect();
        let mut wanted: std::collections::HashSet<usize> = here.iter().map(|(_, item)| *item).collect();
        wanted.insert(resolve::ptr(item));
        let positions = resolve::positions(&model, &wanted);
        let Some(&position) = positions.get(&resolve::ptr(item)) else { continue };
        let rows: Vec<(u32, Rect)> = here.iter().filter_map(|(element, item)| {
            let r = element.bounds_in(layer)?;
            Some((*positions.get(item)?, at_rest(graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32))))
        }).collect();
        let shows = |w: &gtk::Widget| w.compute_bounds(layer).map(at_rest);
        let edge = shows(&resolve::rows_area(&list)).zip(shows(&list)).map(|(rows, list)| overlap(rows, list)).and_then(|view| {
            let rtl = list.direction() == gtk::TextDirection::Rtl;
            Some((resolve::edge_place(view, &rows, position, resolve::is_vertical(&list), rtl)?, view))
        });
        return Some(Found { list, position, edge });
    }
    None
}

/// Do what `said` says about `request`.
fn carry_out(layer: &TransitionLayer, request: Request, case: Case, said: Resolve) {
    let imp = layer.imp();
    let until = glib::monotonic_time() + imp.postpone_timeout.get() as i64 * 1000;
    // Where it flies: a box, maybe a widget's from now on, maybe cut off by a list's
    // edge. Or the other end is on its way; or there is none.
    let place = match said {
        Resolve::Bounds(rect) => Some((rect, None, None)),
        Resolve::Widget(widget) => Some((Rect::default(), Some(widget), None)),
        Resolve::Lost => return lose(layer, &request, case),
        Resolve::Wait => return expect(layer, request, case, until),
        Resolve::ScrollTo { list, position } if resolve::can_reveal(&list, position) => return scroll_later(layer, Scroll { list, position, request, case, frames: 0 }),
        Resolve::Reveal => {
            return match find(layer, &request) {
                Some(found) if resolve::can_reveal(&found.list, found.position) => scroll_later(layer, Scroll { list: found.list, position: found.position, request, case, frames: 0 }),
                _ => lose(layer, &request, case),
            };
        }
        Resolve::Auto | Resolve::ScrollTo { .. } => None,
    };
    // (Where its row would be in a list: the list and the row's position.)
    let mut row = None;
    let place = place.or_else(|| {
        let found = find(layer, &request)?;
        let (rect, view) = found.edge?;
        row = Some((found.list, found.position));
        Some((rect, None, Some(view)))
    });
    let Some((rect, anchor, clip)) = place else {
        // (A key that an app's own transition named is waited for, as ever.)
        if case != Case::Waiting {
            lose(layer, &request, case);
        }
        return;
    };
    // The row that isn't built, built off the screen to see where its text would be,
    // unless that was seen already (it flew).
    let seen = imp.shared.borrow().seen_text.iter().any(|s| s.key == request.key && same_size(s.size, rect));
    let probed = row.filter(|_| !seen).and_then(|(list, position)| row_glyphs(layer, &list, position, &request.key, rect));
    let mut guard = imp.shared.borrow_mut();
    let shared = &mut *guard;
    let now = shared.clock.now();
    let place = |like: &End, page: Option<(glib::WeakRef<gtk::Widget>, glib::WeakRef<gtk::Widget>)>| {
        let mut end = End::place(rect, anchor.as_ref(), like);
        end.page = page;
        end.clip = clip;
        // (Where the widget is now.)
        end.measure(&request.key, layer);
        // Text that was where it stands in for: there as it was.
        if let Some(glyphs) = seen_glyphs(&shared.seen_text, &request.key, end.rect, like).or(probed) {
            end.glyphs_at = Some(Some(glyphs));
        }
        end
    };
    match case {
        Case::Unpaired => {
            let Some((from, leaves)) = request.source.as_ref().and_then(|(from, page)| Some((from.upgrade()?, page.upgrade()?))) else { return };
            let Some(view) = request.page.as_ref().and_then(|(_, view)| view.upgrade()) else { return };
            if from.shared_key().as_ref() != Some(&request.key) {
                return;
            }
            let Some(drawn) = from.bounds_in(layer) else { return };
            let Some(source) = End::on_page(&from, layer, &leaves, &view) else { return };
            let target = place(&source, request.page.clone());
            // It is on its page until now, wherever that has slid to: from there.
            let adopt = Adopt { rect: drawn, velocity: [0.0; 4], mix: 0.0, mix_velocity: 0.0, since: None };
            let mut flight = Flight::new(request.key.clone(), request.transition.clone(), source, Some(target), Some(adopt));
            flight.asked = true;
            flight.hold();
            shared.flights.push(flight);
            request.transition.imp().keys.borrow_mut().push(request.key.clone());
        }
        Case::Waiting | Case::Midway => {
            let Some(flight) = shared.flights.iter_mut().find(|f| f.key == request.key) else { return };
            let from = flight.adoption_at(now);
            let mut end = place(&flight.source, request.page.clone());
            if let Some(old) = flight.target.take() {
                // What it was flying to is what it looks like on the rest of the way.
                end.content = old.content;
                end.picture = old.picture;
                end.spec = old.spec;
                end.container = old.container;
                end.radius = old.radius;
                end.page = old.page;
                end.glyphs_at = old.glyphs_at;
                flight.adopt = Some(from);
            }
            flight.target = Some(end);
        }
    }
}

/// Scroll a list to a key's row once a frame leaves time for it (see [`Scroll`]).
fn scroll_later(layer: &TransitionLayer, scroll: Scroll) {
    let Some(clock) = layer.frame_clock() else {
        // (Not drawn: nothing to wait for.)
        return scroll_now(layer, scroll);
    };
    let mut shared = layer.imp().shared.borrow_mut();
    shared.scrolls.push(scroll);
    if shared.scroll_hooks.as_ref().is_some_and(|h| h.clock == clock) {
        return;
    }
    if let Some(old) = shared.scroll_hooks.take() {
        old.disconnect();
    }
    // (Asked in a frame that has begun: its frame time is about when.)
    let began = std::rc::Rc::new(std::cell::Cell::new(clock.frame_time().min(glib::monotonic_time())));
    let b = began.clone();
    let before = clock.connect_before_paint(move |_| b.set(glib::monotonic_time()));
    let after = clock.connect_after_paint(glib::clone!(
        #[weak]
        layer,
        move |clock| scroll_after_frame(&layer, clock)
    ));
    shared.scroll_hooks = Some(ScrollHooks { clock, handlers: [before, after], began });
}

impl ScrollHooks {
    fn disconnect(self) {
        for handler in self.handlers {
            self.clock.disconnect(handler);
        }
    }
}

/// A frame was drawn: scroll the lists that wait, if it left half its refresh free.
fn scroll_after_frame(layer: &TransitionLayer, clock: &gdk::FrameClock) {
    let (due, hooks) = {
        let mut guard = layer.imp().shared.borrow_mut();
        let shared = &mut *guard;
        let Some(hooks) = shared.scroll_hooks.as_ref() else { return };
        let interval = match clock.refresh_info(clock.frame_time()).0 {
            i if i > 0 => i,
            _ => 16_667,
        };
        let free = hooks.began.get() + interval - glib::monotonic_time();
        let quiet = 2 * free >= interval;
        let mut due = Vec::new();
        for mut scroll in std::mem::take(&mut shared.scrolls) {
            scroll.frames += 1;
            if quiet || scroll.frames >= SCROLL_HOLD {
                due.push(scroll);
            } else {
                shared.scrolls.push(scroll);
            }
        }
        let hooks = if shared.scrolls.is_empty() { shared.scroll_hooks.take() } else { None };
        (due, hooks)
    };
    if let Some(hooks) = hooks {
        hooks.disconnect();
    } else {
        // (Another frame to look at.)
        layer.queue_draw();
    }
    for scroll in due {
        scroll_now(layer, scroll);
    }
}

/// Scroll `scroll`'s list now, if its key still has nowhere to go, and expect the row.
fn scroll_now(layer: &TransitionLayer, scroll: Scroll) {
    let Scroll { list, position, request, case, .. } = scroll;
    if request.transition.is_finished() || case_of(layer, &request) != Some(case) {
        return;
    }
    if resolve::reveal(&list, position) {
        let until = glib::monotonic_time() + layer.imp().postpone_timeout.get() as i64 * 1000;
        expect(layer, request, case, until);
    } else {
        lose(layer, &request, case);
    }
    layer.queue_draw();
}

/// The other end of `request`'s key is on its way (a list was scrolled to it): it is
/// waited for until `until`.
fn expect(layer: &TransitionLayer, mut request: Request, case: Case, until: i64) {
    let mut shared = layer.imp().shared.borrow_mut();
    match case {
        // (The pairing of the navigation's keys finds it when it is there.)
        Case::Unpaired => {
            request.quiet = true;
            shared.expecting.push((request, until));
        }
        // (A flight held at its source looks for its target in every frame, and gives
        // up by itself.)
        Case::Waiting => {}
        Case::Midway => {
            if let Some(target) = shared.flights.iter_mut().find(|f| f.key == request.key).and_then(|f| f.target.as_mut()) {
                target.searching = Some(until);
            }
        }
    }
}

/// There is nothing for `request`'s key to fly to.
fn lose(layer: &TransitionLayer, request: &Request, case: Case) {
    let mut guard = layer.imp().shared.borrow_mut();
    let shared = &mut *guard;
    let now = shared.clock.now();
    let Some(flight) = shared.flights.iter_mut().find(|f| f.key == request.key) else { return };
    match case {
        // (Its element stays part of its page.)
        Case::Unpaired => {}
        Case::Waiting => flight.stage = Stage::Fading(now),
        Case::Midway => {
            flight.lost = Some(now);
            if let Some(target) = flight.target.as_mut() {
                target.searching = None;
            }
        }
    }
}

/// The layer goes away (unmapped, or `disposed`): every element lands where it is. The
/// dialogs opening or closing now are followed no longer (a sheet still moving when the
/// layer is back is a transition of its own); disposed, the dialogs aren't watched
/// either.
pub(crate) fn stop(layer: &TransitionLayer, disposed: bool) {
    let imp = layer.imp();
    {
        let mut guard = imp.shared.borrow_mut();
        let shared = &mut *guard;
        for flight in shared.flights.drain(..) {
            flight.release();
        }
        for run in shared.dialogs.runs.drain(..) {
            // (Where it was at rest is where it moved from: it starts again from there.)
            if let Some(w) = shared.dialogs.watched.iter_mut().find(|w| w.sheet.upgrade().as_ref() == Some(&run.sheet)) {
                w.rest_open = !run.to_upper;
            }
        }
        // (A sheet the layer hid shows as libadwaita has it.)
        for w in &shared.dialogs.watched {
            w.hide(false);
        }
        if disposed {
            shared.nav.unwatch();
            for w in shared.dialogs.watched.drain(..) {
                w.let_go();
            }
        }
        shared.nav.run = None;
        shared.nav.hush(false);
        shared.nav.early.clear();
        shared.requests.clear();
        shared.expecting.clear();
        shared.scrolls.clear();
        if let Some(hooks) = shared.scroll_hooks.take() {
            hooks.disconnect();
        }
        shared.pictures.warm.clear();
        shared.pictures.prime.clear();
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


/// What `introspect` reads of a layer's shared element state (feature `introspect`).
#[cfg(feature = "introspect")]
impl Shared {
    /// A transition, a flight, a scroll or a request still going, or the tick running.
    pub(crate) fn introspect_busy(&self) -> bool {
        !self.is_idle() || !self.requests.is_empty() || !self.expecting.is_empty() || self.tick.is_some()
    }

    /// The flights, each with what its two ends are: the element (a widget), or a canvas
    /// box's accessible object for a box of `register_bounds`.
    pub(crate) fn introspect_flights(&self) -> Vec<(FlightInfo, Option<glib::Object>, Option<glib::Object>)> {
        let end = |e: &End| {
            let element = e.element.upgrade()?;
            let stand_in = element.stand_in_accessible().map(|a| a.upcast::<glib::Object>());
            Some(stand_in.unwrap_or_else(|| element.upcast()))
        };
        self.flight_info().into_iter().zip(&self.flights).map(|(info, f)| (info, end(&f.source), f.target.as_ref().and_then(end))).collect()
    }
}
