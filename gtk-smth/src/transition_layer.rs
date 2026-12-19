//! `TransitionLayer`: a wrapper that draws children in flight above everything inside it.
//!
//! A child that moves from one container to another (or, later, a shared element) has to
//! be drawn above both while it flies, and outside every clip on the way: a
//! `GtkScrolledWindow`, `AdwNavigationView`, `AdwToolbarView` or `AdwBreakpointBin` hides
//! what overflows it. GTK only lets a widget draw its own children, so the layer can't
//! draw the flying child itself; instead the container that owns it records the child's
//! drawing in its own snapshot (which runs inside the layer's, in the same frame) and
//! hands the render node over; the layer draws its content and then those nodes, each
//! through the transform from the container to the layer (so scrolling during the flight
//! is followed). The child stays where it is in the widget tree: input, focus and
//! accessibility are untouched, and nothing is drawn twice. This is the pattern of
//! `AdwTabOverview` (a wrapper whose snapshot draws its child, then the moving thumbnail).
//!
//! Without a layer, a container draws its flying children itself, on top of its other
//! children, clipped by its ancestors.

use std::cell::{Cell, RefCell};

use gtk::{glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::container_transform::SharedEffects;
use crate::motion::Curve;
use crate::resolve::{Resolve, SharedFallback};
use crate::shared::{self, SharedTransition};
use crate::layout_manager::Rect;
use crate::shared_element::{SharedBounds, SharedKey};

/// The default of `postpone-timeout` (ms).
const DEFAULT_POSTPONE_TIMEOUT: u32 = 300;

/// The qdata key a window that calls the window hook is marked with.
const HOOK_KEY: &str = "smth-window-hook";

thread_local! {
    /// The mapped layers, in the order they were mapped: what a window's hook draws, and
    /// where an element in a dialog (which has no layer above it) registers.
    static LAYERS: RefCell<Vec<glib::WeakRef<TransitionLayer>>> = const { RefCell::new(Vec::new()) };
}

/// A change asked for while the layer was busy (see `imp::TransitionLayer::busy`), made
/// right after.
type Deferred = Box<dyn FnOnce(&TransitionLayer)>;

mod imp {
    use super::*;

    pub struct TransitionLayer {
        /// The content (the `child` property).
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// What each container flying children asked to be drawn, in its coordinates.
        pub(super) flights: RefCell<Vec<(glib::WeakRef<gtk::Widget>, gsk::RenderNode)>>,
        /// The shared elements below, and their transitions.
        pub(crate) shared: RefCell<shared::Shared>,
        /// `shared`'s clock time as of its last tick, for what asks while a frame holds
        /// `shared` (a target drawn as its flight takes off).
        pub(crate) clock_now: Cell<f64>,
        /// How long a transition waits for a target that isn't ready (ms).
        pub(crate) postpone_timeout: Cell<u32>,
        /// What an element with nothing to fly to looks like as it fades out.
        pub(crate) fallback: Cell<SharedFallback>,
        /// How the scrim and the shadow are drawn with software rendering.
        pub(crate) software_effects: Cell<SharedEffects>,
        /// The curve flights into and out of dialogs run on (`None`: the sheet's own
        /// progress).
        pub(crate) dialog_curve: Cell<Option<Curve>>,
        /// The navigation view followed (`shared`'s), for what asks while a frame holds
        /// `shared`.
        pub(super) nav_view: glib::WeakRef<gtk::Widget>,
        /// The layer is drawing (its `snapshot`). See `busy`.
        pub(crate) drawing: Cell<bool>,
        /// Changes asked for while busy, made in order right after (see `later`).
        pub(crate) deferred: RefCell<Vec<Deferred>>,
    }

    impl Default for TransitionLayer {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                flights: RefCell::default(),
                shared: RefCell::default(),
                clock_now: Cell::new(0.0),
                postpone_timeout: Cell::new(DEFAULT_POSTPONE_TIMEOUT),
                fallback: Cell::new(SharedFallback::default()),
                software_effects: Cell::new(SharedEffects::default()),
                dialog_curve: Cell::new(None),
                nav_view: glib::WeakRef::new(),
                drawing: Cell::new(false),
                deferred: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TransitionLayer {
        const NAME: &'static str = "SmthTransitionLayer";
        type Type = super::TransitionLayer;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("transitionlayer");
            klass.set_accessible_role(gtk::AccessibleRole::Generic);
        }
    }

    impl ObjectImpl for TransitionLayer {
        fn properties() -> &'static [glib::ParamSpec] {
            use std::sync::OnceLock;
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| {
                vec![
                    glib::ParamSpecObject::builder::<gtk::Widget>("child")
                        .blurb("The content: usually all of a window's content")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecObject::builder::<gtk::Widget>("navigation-view")
                        .blurb("The AdwNavigationView (or AdwNavigationSplitView) whose page transitions shared elements follow")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecUInt::builder("postpone-timeout")
                        .blurb("How long a shared element transition waits for a target that isn't ready, in ms")
                        .default_value(DEFAULT_POSTPONE_TIMEOUT)
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecEnum::builder_with_default("fallback", SharedFallback::default())
                        .blurb("What a shared element with nothing to fly to looks like as it fades out")
                        .explicit_notify()
                        .build(),
                    glib::ParamSpecEnum::builder_with_default("software-effects", SharedEffects::default())
                        .blurb("How the container transform's scrim and shadow are drawn when the layer is rendered in software")
                        .explicit_notify()
                        .build(),
                ]
            })
        }

        fn signals() -> &'static [glib::subclass::Signal] {
            use std::sync::OnceLock;
            static SIGNALS: OnceLock<Vec<glib::subclass::Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                vec![
                    glib::subclass::Signal::builder("transition-started").param_types([SharedTransition::static_type()]).build(),
                    glib::subclass::Signal::builder("transition-finished")
                        .param_types([SharedTransition::static_type(), bool::static_type()])
                        .build(),
                    // Where a key goes whose other end isn't shown: the first handler
                    // that says anything but `Auto` has the say.
                    glib::subclass::Signal::builder("resolve")
                        .param_types([SharedKey::static_type()])
                        .return_type::<Resolve>()
                        .accumulator(|_hint, _so_far, said| match said.get::<Option<Resolve>>() {
                            Ok(Some(Resolve::Auto)) | Ok(None) | Err(_) => std::ops::ControlFlow::Continue(Resolve::Auto.to_value()),
                            Ok(Some(_)) => std::ops::ControlFlow::Break(said.clone()),
                        })
                        .run_last()
                        .build(),
                    // A box of a widget that draws itself (see `register_bounds`) is
                    // drawn elsewhere now, or not any more.
                    glib::subclass::Signal::builder("element-hidden").param_types([SharedKey::static_type(), bool::static_type()]).build(),
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => self.set_child(value.get().expect("a widget")),
                "navigation-view" => self.obj().set_navigation_view(value.get::<Option<gtk::Widget>>().expect("a widget").as_ref()),
                "postpone-timeout" => self.obj().set_postpone_timeout(value.get().expect("a number")),
                "fallback" => self.obj().set_fallback(value.get().expect("a fallback")),
                "software-effects" => self.obj().set_software_effects(value.get().expect("effects")),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                "navigation-view" => self.nav_view.upgrade().to_value(),
                "postpone-timeout" => self.postpone_timeout.get().to_value(),
                "fallback" => self.fallback.get().to_value(),
                "software-effects" => self.software_effects.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            shared::stop(&self.obj(), true);
            if let Some(child) = self.child.take() {
                child.unparent();
            }
            self.flights.take();
        }
    }

    impl WidgetImpl for TransitionLayer {
        fn map(&self) {
            self.parent_map();
            let obj = self.obj();
            LAYERS.with_borrow_mut(|layers| {
                layers.retain(|l| l.upgrade().is_some_and(|l| l != *obj));
                layers.push(obj.downgrade());
            });
        }

        fn unmap(&self) {
            // Nothing is drawn any more: shared elements land where they are.
            shared::stop(&self.obj(), false);
            let obj = self.obj();
            LAYERS.with_borrow_mut(|layers| layers.retain(|l| l.upgrade().is_some_and(|l| l != *obj)));
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let was = self.drawing.replace(true);
            self.draw(snapshot);
            self.drawing.set(was);
        }
    }

    impl TransitionLayer {
        fn draw(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            // Layout is done: shared element transitions measure their ends, and
            // elements that start or stop flying are told before they draw.
            shared::frame(&obj);
            // The content first: containers with flying children record them meanwhile.
            let child = self.child.borrow().clone();
            if let Some(child) = child {
                obj.snapshot_child(&child, snapshot);
            }
            self.flights.borrow_mut().retain(|(w, _)| w.upgrade().is_some_and(|w| w.is_mapped()));
            for (widget, node) in self.flights.borrow().iter() {
                let Some(widget) = widget.upgrade() else { continue };
                let Some(m) = widget.compute_transform(&*obj) else { continue };
                snapshot.save();
                snapshot.transform(Some(&shared::transform_2d(&m)));
                snapshot.append_node(node);
                snapshot.restore();
            }
            // Shared elements in flight, above everything.
            shared::draw(&obj, snapshot);
        }
    }

    impl BuildableImpl for TransitionLayer {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                Some(widget) => self.set_child(Some(widget.clone())),
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl TransitionLayer {
        /// Whether a change to the transitions has to wait: the layer is drawing (from
        /// a widget's drawing in it: a target recorded as its flight takes off, or the
        /// content), or its shared state is borrowed (a frame records an element).
        /// What it would change is in use by the drawing, which would be left half done.
        pub(crate) fn busy(&self) -> bool {
            self.drawing.get() || self.shared.try_borrow_mut().is_err() || !self.deferred.borrow().is_empty()
        }

        /// Make a change asked for while busy right after the drawing: in order with
        /// the others asked for then, from an idle at high priority (so before the next
        /// frame, at the same clock time: its outcome is the same as the call's right
        /// after the frame would have been).
        pub(crate) fn later(&self, f: impl FnOnce(&super::TransitionLayer) + 'static) {
            let first = {
                let mut deferred = self.deferred.borrow_mut();
                deferred.push(Box::new(f));
                deferred.len() == 1
            };
            if first {
                self.run_deferred_later();
            }
        }

        fn run_deferred_later(&self) {
            glib::idle_add_local_full(
                glib::Priority::HIGH,
                glib::clone!(#[weak(rename_to = obj)] self.obj(), #[upgrade_or] glib::ControlFlow::Break, move || {
                    obj.imp().run_deferred();
                    glib::ControlFlow::Break
                }),
            );
        }

        fn run_deferred(&self) {
            let obj = self.obj();
            loop {
                if self.drawing.get() || self.shared.try_borrow_mut().is_err() {
                    // (Only from inside a drawing; but should an idle run there, the
                    // changes wait for the next one.)
                    self.run_deferred_later();
                    return;
                }
                let jobs = std::mem::take(&mut *self.deferred.borrow_mut());
                if jobs.is_empty() {
                    return;
                }
                for job in jobs {
                    job(&obj);
                }
            }
        }

        pub(super) fn set_child(&self, child: Option<gtk::Widget>) {
            if *self.child.borrow() == child {
                return;
            }
            if let Some(old) = self.child.take() {
                old.unparent();
            }
            if let Some(child) = &child {
                child.set_parent(&*self.obj());
            }
            self.child.replace(child);
            self.obj().notify("child");
        }
    }
}

glib::wrapper! {
    /// A wrapper that draws children in flight above everything inside it, outside every
    /// clip: put it around a window's content (`window.set_child(Some(&layer))`,
    /// `layer.set_child(Some(&content))`), or around the part that holds the containers a
    /// child moves between.
    ///
    /// An [`AnimatedContainer`](crate::AnimatedContainer) whose child arrives from another
    /// container ([`Departure`](crate::Departure)) draws it through the nearest layer above
    /// it while it flies: above both containers, not cut off by the scrolled windows or
    /// pages they are in. The child stays in its container's widget tree (input, focus and
    /// accessibility as usual); only its drawing is lifted. Without a layer the container
    /// draws it on top of its own children, clipped by its ancestors.
    ///
    /// It takes the size of its child (like `AdwBin`) and has no accessible role of its
    /// own. CSS node: `transitionlayer`.
    pub struct TransitionLayer(ObjectSubclass<imp::TransitionLayer>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for TransitionLayer {
    fn default() -> Self {
        Self::new()
    }
}

impl TransitionLayer {
    /// An empty layer.
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Put `child` in (the content: usually all of a window's content), instead of the
    /// one before.
    pub fn set_child(&self, child: Option<&impl IsA<gtk::Widget>>) {
        if self.imp().busy() {
            // (From inside its drawing: right after, see `busy`.)
            let child = child.map(|c| c.as_ref().clone());
            self.imp().later(move |layer| layer.set_child(child.as_ref()));
            return;
        }
        self.imp().set_child(child.map(|c| c.as_ref().clone()));
    }

    /// The content.
    pub fn child(&self) -> Option<gtk::Widget> {
        self.imp().child.borrow().clone()
    }

    /// Draw `node` (in `from`'s coordinates) above the content from now on, instead of
    /// what `from` handed over before; `None` stops. Called from `from`'s snapshot, which
    /// runs inside the layer's, so it shows in the same frame.
    pub(crate) fn set_flight(&self, from: &gtk::Widget, node: Option<gsk::RenderNode>) {
        let mut flights = self.imp().flights.borrow_mut();
        let found = flights.iter().position(|(w, _)| w.upgrade().as_ref() == Some(from));
        match (found, node) {
            (Some(n), Some(node)) => flights[n].1 = node,
            (Some(n), None) => {
                flights.remove(n);
            }
            (None, Some(node)) => flights.push((from.downgrade(), node)),
            (None, None) => {}
        }
    }

    /// Whether `from` has a flight here (for tests and the demos' checks).
    #[doc(hidden)]
    pub fn n_flights(&self) -> usize {
        self.imp().flights.borrow().len()
    }

    /// Begin a shared element transition for every [`SharedElement`](crate::SharedElement)
    /// shown below this layer now: call it **before** changing what is shown (switching
    /// a `GtkStack` page, opening a panel, swapping a child), like Android's
    /// `beginDelayedTransition`. What is shown now is captured as the sources; in the
    /// layer's next frame, when the new screen is laid out, every key that was there
    /// before and is there now in another element flies from the old one to the new
    /// one. Keys without a counterpart are left alone.
    ///
    /// Which element is the source when both are still shown (a `GtkStack` keeps the
    /// old page mapped during its own transition): the one that was there before and is
    /// gone, or sits on a stack page that isn't the visible child any more, or in a
    /// `GtkRevealer` that is closing; the target is the other one. When neither can be
    /// told from the other (both stay shown, nothing new), nothing flies.
    ///
    /// A new transition takes over the keys of a running one: each element carries on
    /// from where it is drawn, with its speed.
    ///
    /// With animations off (`gtk-enable-animations`) the returned transition is already
    /// over; with reduced motion the elements crossfade in place instead of moving. Begun
    /// from inside the layer's frame (a widget's drawing the layer records as a flight
    /// takes off), what is shown can't be captured: the transition is over right after
    /// that drawing, as with animations off.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # fn f(layer: &gtk_smth::TransitionLayer, stack: &gtk::Stack) {
    /// let transition = layer.begin_transition();
    /// stack.set_visible_child_name("detail");
    /// transition.connect_finished(|_, committed| println!("landed: {committed}"));
    /// # }
    /// ```
    pub fn begin_transition(&self) -> SharedTransition {
        shared::begin(self, None)
    }

    /// Like [`begin_transition`](Self::begin_transition), for `keys` only. A key named
    /// here is also waited for: if its target isn't there in the next frame (a page
    /// built later), the element is held at its source until the target shows up, at
    /// most for the `postpone-timeout`; then it fades out there.
    pub fn begin_transition_for<K: Into<SharedKey>>(&self, keys: impl IntoIterator<Item = K>) -> SharedTransition {
        shared::begin(self, Some(keys.into_iter().map(Into::into).collect()))
    }

    /// Follow a navigation view: libadwaita's `AdwNavigationView`, or an
    /// `AdwNavigationSplitView` (whose pages are in a navigation view of its own while it
    /// is collapsed), somewhere under this layer. Nothing else is needed then: when the
    /// view pushes or pops a page, or a page is swiped back, every key with a
    /// [`SharedElement`](crate::SharedElement) on both pages flies from one to the
    /// other, on the view's own progress: in step with the page sliding in, following
    /// the fingers of a swipe, back to where it was if the swipe is let go early, and
    /// turning around with the view when a pop interrupts a push.
    ///
    /// By default an element flies between its resting places on the two pages (the
    /// pages slide under it); [`ride-page`](crate::SharedElement::set_ride_page) makes
    /// it go to where it is on the sliding page instead. A target that is
    /// [`postponed`](crate::SharedElement::set_postponed) can't hold the view back: the
    /// element waits at its source, above the pages, and catches up when the target is
    /// ready (or after the [`postpone-timeout`](Self::set_postpone_timeout)).
    ///
    /// With reduced motion libadwaita crossfades its pages, and the elements fade with
    /// them, in place; a swipe still slides with the fingers and is followed. With
    /// animations off there is nothing between the pages. To fly then, or across a view
    /// whose `animate-transitions` is off, begin a transition yourself
    /// ([`begin_transition_for`](Self::begin_transition_for)) before the push: keys in
    /// a transition of the app's own are left to it.
    ///
    /// The view is found by its type name, so the library needs no libadwaita. It reads
    /// how far the view has slid its upper page, which libadwaita doesn't promise; if a
    /// libadwaita to come animates its pages another way, the elements notice that
    /// nothing slides and fly on their own curve instead.
    pub fn set_navigation_view(&self, view: Option<&impl IsA<gtk::Widget>>) {
        let view = view.map(|v| v.as_ref().clone());
        if self.imp().nav_view.upgrade() == view {
            return;
        }
        if self.imp().busy() {
            self.imp().later(move |layer| layer.set_navigation_view(view.as_ref()));
            return;
        }
        self.imp().nav_view.set(view.as_ref());
        self.imp().shared.borrow_mut().nav.set_widget(view.as_ref());
        self.queue_draw();
        self.notify("navigation-view");
    }

    /// Follow no navigation view any more: the same as
    /// [`set_navigation_view`](Self::set_navigation_view) with `None`, which needs its
    /// type written out (`None::<&gtk::Widget>`).
    pub fn clear_navigation_view(&self) {
        self.set_navigation_view(None::<&gtk::Widget>);
    }

    /// See [`set_navigation_view`](Self::set_navigation_view).
    pub fn navigation_view(&self) -> Option<gtk::Widget> {
        self.imp().nav_view.upgrade()
    }

    /// How long a transition waits for a target that isn't ready, in ms (default 300):
    /// one that isn't there or laid out yet, or is marked
    /// [`postponed`](crate::SharedElement::set_postponed). Meanwhile the element is held
    /// at its source, drawn above everything. After the timeout it flies to the target
    /// as it is (catching up from where it waited), or, if there is none, fades out
    /// where it waited.
    pub fn set_postpone_timeout(&self, ms: u32) {
        if self.imp().postpone_timeout.replace(ms) != ms {
            self.notify("postpone-timeout");
        }
    }

    /// See [`set_postpone_timeout`](Self::set_postpone_timeout).
    pub fn postpone_timeout(&self) -> u32 {
        self.imp().postpone_timeout.get()
    }

    /// What a shared element looks like as it fades out because it has nothing to fly
    /// to: its target never came (a key named in
    /// [`begin_transition_for`](Self::begin_transition_for) that nothing on the new
    /// screen has), or went away on the way (a list row that was removed). By default
    /// it grows a little while it fades ([`SharedFallback::RiseAndFade`]).
    pub fn set_fallback(&self, fallback: SharedFallback) {
        if self.imp().fallback.replace(fallback) != fallback {
            self.notify("fallback");
        }
    }

    /// See [`set_fallback`](Self::set_fallback).
    pub fn fallback(&self) -> SharedFallback {
        self.imp().fallback.get()
    }

    /// How the container transform's scrim and shadow are drawn when the layer is
    /// rendered in software (GTK's Cairo renderer): the full look by default
    /// ([`SharedEffects::Full`]), or [`SharedEffects::Light`], which keeps the shadow
    /// from frame to frame instead of blurring it again in every one. With a GPU
    /// renderer this changes nothing.
    ///
    /// An app that wants the lighter drawing only where it helps sets it once; it costs
    /// nothing with a GPU renderer, so there is no need to look at the renderer first:
    ///
    /// ```no_run
    /// # let layer = gtk_smth::TransitionLayer::new();
    /// layer.set_software_effects(gtk_smth::SharedEffects::Light);
    /// ```
    pub fn set_software_effects(&self, effects: SharedEffects) {
        if self.imp().software_effects.replace(effects) != effects {
            self.notify("software-effects");
            self.queue_draw();
        }
    }

    /// See [`set_software_effects`](Self::set_software_effects).
    pub fn software_effects(&self) -> SharedEffects {
        self.imp().software_effects.get()
    }

    /// Fly elements into and out of dialogs on `curve` instead of in step with the
    /// dialog's sheet.
    ///
    /// By default a flight between an element in an `AdwDialog` and one outside it runs
    /// on the sheet's progress: how far libadwaita's spring has opened or closed it.
    /// That spring is made for a dialog that grows from 0.8 of its size in place, so a
    /// box that travels across the window on it covers nearly all the way in the first
    /// two or three frames. With a curve set here, such a flight runs on the curve from
    /// the frame the sheet starts to open or close (its close button, Escape,
    /// `close()`), as a transition of the app's own does:
    ///
    /// ```no_run
    /// # let layer = gtk_smth::TransitionLayer::new();
    /// layer.set_dialog_curve(gtk_smth::motion::Preset::ExpressiveSpatialDefault);
    /// ```
    ///
    /// The sheet still opens and closes on its own spring, with its dimming:
    /// - When the dialog's element covers its whole sheet (a container transform into
    ///   the dialog), the layer hides the sheet while the box flies: the dialog shows
    ///   where the box lands, once the sheet is still there, and is hidden under the box
    ///   from the first frame of a close. The box flies to and from where the dialog
    ///   rests, the sheet's own scale or slide taken out.
    /// - Otherwise (a photo in a dialog with a title and text) the sheet shows as
    ///   libadwaita draws it, and the element flies to and from where the sheet draws
    ///   its place.
    ///
    /// Closing the dialog while it opens, or presenting it again while it closes, turns
    /// the flight around from where it is drawn, with its speed. A swipe down on a
    /// bottom sheet still follows the fingers and the sheet. With reduced motion and
    /// with animations off nothing flies, as without a curve. The curve applies to each
    /// opening or closing from its start: set it before `present()` or `close()`.
    pub fn set_dialog_curve(&self, curve: impl Into<Curve>) {
        self.imp().dialog_curve.set(Some(curve.into()));
    }

    /// Fly elements into and out of dialogs in step with the dialog's sheet again (the
    /// default; see [`set_dialog_curve`](Self::set_dialog_curve)).
    pub fn clear_dialog_curve(&self) {
        self.imp().dialog_curve.set(None);
    }

    /// The curve set with [`set_dialog_curve`](Self::set_dialog_curve), if any.
    pub fn dialog_curve(&self) -> Option<Curve> {
        self.imp().dialog_curve.get()
    }

    /// Calls `f` for a key that has an element on the screen that is left and none on
    /// the one that is shown next, to ask where it goes (the `resolve` signal). The
    /// usual case is the way back to a row of a `GtkListView` or `GtkGridView` that
    /// has no widget any more: the list was scrolled, the page went on to another
    /// item, the list was sorted. Elements are paired by key (the model item), never by
    /// widget, so a row widget that shows another item now is not the target.
    ///
    /// What `f` returns says what happens ([`Resolve`]): [`Resolve::Reveal`] scrolls the
    /// list to the row and flies to it, [`Resolve::Bounds`] and [`Resolve::Widget`]
    /// name a place, [`Resolve::Lost`] says there is none. Without a handler, and for
    /// [`Resolve::Auto`], the element flies towards where its row is and leaves over
    /// the edge of the list; nothing is scrolled. With several handlers the first that
    /// returns something else than `Auto` has the say.
    ///
    /// It is asked about every such key, so return `Auto` for the ones that aren't
    /// yours. Following a navigation view, a key with an item that the page shown has
    /// alone, whose item a list view on the page under it has with no row built, is
    /// asked about ahead of the way back, while the view rests on the page (once it has
    /// come to rest, and when the page goes on to another item), outside any frame: a
    /// list that the answer scrolls (`Reveal`, `ScrollTo`, or the app's own scroll with
    /// `Wait`) is scrolled and laid out there and then, while its page is hidden (the
    /// app sees it scrolled from then on), so a swipe back or a pop finds the row built
    /// and the element flies into it from the first frame, with no frame of the way
    /// back binding or laying out rows. When the way back begins (a pop, the start of a
    /// swipe) it is asked again, outside any frame, as the answer may have changed while
    /// the page rested: the same answer leaves what was done ahead; another is what
    /// happens (a list scrolled ahead is scrolled back where it was, unless the app
    /// scrolled it since, and a scroll asked for now is done as below). Otherwise, on a
    /// pop it is called when the pop begins, before libadwaita starts its animation
    /// (from the leaving page's `hiding`, after the view has given the focus back): a
    /// list that the answer scrolls is laid out there and then, so the pop starts later
    /// by that much instead of a frame of it coming late. On a swipe back that comes too
    /// soon for that, and in an app's own transition, it is called from the frame
    /// clock's update phase, one frame after the transition was first seen, and a list
    /// the layer scrolls is scrolled between two frames, after one that left time for
    /// it: the element starts from where it is drawn then. With reduced motion a
    /// navigation view crossfades its pages, nothing flies and nothing is asked.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # fn f(layer: &gtk_smth::TransitionLayer, shown: gtk::glib::Object) {
    /// use gtk_smth::Resolve;
    ///
    /// // Back from a page that went on to another item: scroll the list to its row.
    /// layer.connect_resolve(move |_, key| if key.as_item() == Some(&shown) { Resolve::Reveal } else { Resolve::Auto });
    /// # }
    /// ```
    pub fn connect_resolve<F: Fn(&Self, &SharedKey) -> Resolve + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("resolve", false, move |args| {
            let layer = args[0].get::<TransitionLayer>().expect("the layer");
            let key = args[1].get::<SharedKey>().expect("a key");
            Some(f(&layer, &key).to_value())
        })
    }

    /// A box of `widget` (`rect`, in its coordinates) as one end of `key`: for what isn't
    /// a widget of its own, an item on a canvas that draws itself, or a bar of a chart.
    /// `drawing` is what it looks like (a render node in the box's coordinates, its top
    /// left corner at 0, 0), drawn by the layer while it flies; without one the box is a
    /// place, and the other end's content flies into it. See [`SharedBounds`]: keep the
    /// handle while the item is there, [`update`](SharedBounds::update) it when the item
    /// moves or changes, and leave the item out of the widget's drawing while
    /// [`element-hidden`](Self::connect_element_hidden) says so.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # fn f(layer: &gtk_smth::TransitionLayer, canvas: &gtk::DrawingArea) {
    /// use gtk_smth::Rect;
    ///
    /// // A box on the canvas, drawn as a blue rounded square.
    /// let rect = Rect::new(40.0, 60.0, 64.0, 64.0);
    /// let snapshot = gtk::Snapshot::new();
    /// let shape = gtk::gsk::RoundedRect::from_rect(gtk::graphene::Rect::new(0.0, 0.0, 64.0, 64.0), 12.0);
    /// snapshot.push_rounded_clip(&shape);
    /// snapshot.append_color(&gtk::gdk::RGBA::BLUE, &shape.bounds());
    /// snapshot.pop();
    /// let shape_7 = layer.register_bounds("shape-7", canvas, rect, snapshot.to_node().as_ref());
    /// // While it flies, the canvas leaves it out.
    /// let c = canvas.clone();
    /// layer.connect_element_hidden(move |_, key, _| if key.as_name() == Some("shape-7") { c.queue_draw() });
    /// # std::mem::forget(shape_7);
    /// # }
    /// ```
    pub fn register_bounds(&self, key: impl Into<SharedKey>, widget: &impl IsA<gtk::Widget>, rect: Rect, drawing: Option<&gsk::RenderNode>) -> SharedBounds {
        SharedBounds::new(self, key.into(), widget.upcast_ref(), rect, drawing)
    }

    /// Calls `f` when a box registered with [`register_bounds`](Self::register_bounds)
    /// starts being drawn by the layer elsewhere (`hidden` is `true`: the widget leaves
    /// it out of its drawing) and when it is the widget's to draw again (`false`, when the
    /// flight has landed or gone). [`SharedBounds::is_hidden`] says the same at any time.
    ///
    /// It is emitted while the layer draws, before it draws its content, so the widget
    /// that is told leaves the item out of the same frame: queue a draw of the widget in
    /// `f` and nothing else (a change of size or of the widget tree there would only show
    /// in a frame after this one).
    pub fn connect_element_hidden<F: Fn(&Self, &SharedKey, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("element-hidden", false, move |args| {
            let layer = args[0].get::<TransitionLayer>().expect("the layer");
            f(&layer, &args[1].get::<SharedKey>().expect("a key"), args[2].get::<bool>().expect("hidden"));
            None
        })
    }

    /// Calls `f` when a shared element transition has paired its elements and starts
    /// (the frame after it began), also for transitions the layer starts itself.
    pub fn connect_transition_started<F: Fn(&Self, &SharedTransition) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("transition-started", false, move |args| {
            let layer = args[0].get::<TransitionLayer>().expect("the layer");
            f(&layer, &args[1].get::<SharedTransition>().expect("a transition"));
            None
        })
    }

    /// Calls `f` when a shared element transition has ended, with whether it ended at
    /// its targets (see [`SharedTransition::connect_finished`]).
    pub fn connect_transition_finished<F: Fn(&Self, &SharedTransition, bool) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.connect_local("transition-finished", false, move |args| {
            let layer = args[0].get::<TransitionLayer>().expect("the layer");
            f(&layer, &args[1].get::<SharedTransition>().expect("a transition"), args[2].get::<bool>().expect("committed"));
            None
        })
    }

    /// The shared element flights drawn now, in drawing order (for tests and the demos'
    /// checks).
    #[doc(hidden)]
    pub fn shared_flights(&self) -> Vec<shared::FlightInfo> {
        // (From inside the layer's frame: nothing.)
        self.imp().shared.try_borrow().map_or(Vec::new(), |s| s.flight_info())
    }

    /// Whether the layer's shared element tick runs now (for tests).
    #[doc(hidden)]
    pub fn shared_ticking(&self) -> bool {
        // (From inside the layer's frame: nothing.)
        self.imp().shared.try_borrow().is_ok_and(|s| s.is_ticking())
    }

    /// Pictures of shared elements taken so far, and frames drawn from one that was
    /// already there (for tests and the demos' checks).
    #[doc(hidden)]
    pub fn shared_picture_counts(&self) -> (u64, u64) {
        // (From inside the layer's frame: nothing.)
        self.imp().shared.try_borrow().map_or((0, 0), |s| s.picture_counts())
    }

    /// How many mapped shared elements have `key` (for tests and the demos' checks).
    #[doc(hidden)]
    pub fn n_shared_elements(&self, key: impl Into<SharedKey>) -> usize {
        // (From inside the layer's frame: none.)
        self.imp().shared.try_borrow().map_or(0, |s| s.n_registered(&key.into()))
    }

    /// The nearest layer above `widget`; for a widget in an `AdwDialog` with none above
    /// it in the dialog, the layer around the content of the dialog's window (the
    /// outermost one there, not in a dialog itself).
    pub(crate) fn above(widget: &gtk::Widget) -> Option<TransitionLayer> {
        if let Some(layer) = widget.ancestor(Self::static_type()).and_downcast() {
            return Some(layer);
        }
        let dialog = crate::adw_runtime::dialog_of(widget)?;
        let root = dialog.root()?;
        // (`ancestor` counts the widget itself: the outermost has none above its parent.)
        Self::in_window(root.upcast_ref()).into_iter().find(|l| l.parent().is_none_or(|p| p.ancestor(Self::static_type()).is_none()) && crate::adw_runtime::dialog_of(l.upcast_ref()).is_none())
    }

    /// The mapped layers in `window`.
    pub(crate) fn in_window(window: &gtk::Widget) -> Vec<TransitionLayer> {
        LAYERS.with_borrow(|layers| layers.iter().filter_map(|l| l.upgrade()).filter(|l| l.root().is_some_and(|r| r.upcast_ref::<gtk::Widget>() == window)).collect())
    }

    /// Whether `window` calls the window hook ([`snapshot_window`](Self::snapshot_window)):
    /// flights into and out of its dialogs can be drawn above them.
    pub(crate) fn has_window_hook(window: &gtk::Widget) -> bool {
        // SAFETY: only `snapshot_window` sets the key, always to a `bool`.
        unsafe { window.data::<bool>(HOOK_KEY).is_some() }
    }

    /// The window hook: draws the shared elements that fly into or out of the window's
    /// dialogs (`AdwDialog`, `AdwAlertDialog`, as a floating dialog or a bottom sheet),
    /// above the dialogs and their dimming. A window draws its dialogs above its
    /// content, so a layer around the content can't draw there, nor can one in the
    /// dialog (its sheet cuts off what is drawn in it): only the window's own snapshot,
    /// after its parent's.
    ///
    /// [`SmthWindow`](crate::SmthWindow) and
    /// [`SmthApplicationWindow`](crate::SmthApplicationWindow) call it; an app with a
    /// window subclass of its own calls it from its snapshot, after its parent's:
    ///
    /// ```no_run
    /// # use gtk::{glib, subclass::prelude::*};
    /// # #[derive(Default)] pub struct MyWindow;
    /// # #[glib::object_subclass] impl ObjectSubclass for MyWindow { const NAME: &'static str = "MyWindow"; type Type = W; type ParentType = gtk::ApplicationWindow; }
    /// # glib::wrapper! { pub struct W(ObjectSubclass<MyWindow>) @extends gtk::ApplicationWindow, gtk::Window, gtk::Widget, @implements gtk::gio::ActionGroup, gtk::gio::ActionMap, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager; }
    /// # impl ObjectImpl for MyWindow {} impl WindowImpl for MyWindow {} impl ApplicationWindowImpl for MyWindow {}
    /// impl WidgetImpl for MyWindow {
    ///     fn snapshot(&self, snapshot: &gtk::Snapshot) {
    ///         self.parent_snapshot(snapshot);
    ///         gtk_smth::TransitionLayer::snapshot_window(&*self.obj(), snapshot);
    ///     }
    /// }
    /// ```
    ///
    /// Without the hook, nothing flies into or out of a dialog: the dialog opens and
    /// closes as it does by itself, and its elements and theirs on the page stay where
    /// they are.
    pub fn snapshot_window(window: &impl IsA<gtk::Window>, snapshot: &gtk::Snapshot) {
        let window: &gtk::Widget = window.as_ref().upcast_ref();
        if !Self::has_window_hook(window) {
            // SAFETY: see `has_window_hook`.
            unsafe { window.set_data(HOOK_KEY, true) };
        }
        for layer in Self::in_window(window) {
            shared::draw_in_window(&layer, window, snapshot);
        }
    }

    /// What is drawn in flight (each flight's render node, in its widget's coordinates),
    /// for tests.
    #[doc(hidden)]
    pub fn flight_nodes(&self) -> Vec<gsk::RenderNode> {
        self.imp().flights.borrow().iter().map(|(_, node)| node.clone()).collect()
    }

    /// The bounds (layer coordinates) of what is drawn in flight, for tests.
    #[doc(hidden)]
    pub fn flight_bounds(&self) -> Vec<graphene::Rect> {
        let flights = self.imp().flights.borrow();
        flights
            .iter()
            .filter_map(|(w, node)| {
                let w = w.upgrade()?;
                let m = w.compute_transform(self)?;
                Some(m.transform_bounds(&node.bounds()))
            })
            .collect()
    }
}

/// What `introspect` reads of a layer (feature `introspect`).
#[cfg(feature = "introspect")]
impl TransitionLayer {
    pub(crate) fn introspect_busy(&self) -> bool {
        self.imp().shared.borrow().introspect_busy()
    }

    /// Its flights, in `root`'s coordinates.
    pub(crate) fn introspect_motions(&self, root: &gtk::Widget, out: &mut Vec<crate::introspect::Motion>) {
        use crate::introspect::{FlightStage, Motion, MotionKind, key_parts, to_root};
        let me = self.upcast_ref::<gtk::Widget>();
        for (info, from, to) in self.imp().shared.borrow().introspect_flights() {
            let stage = match info.stage {
                "waiting" => FlightStage::Waiting,
                "fading" => FlightStage::Fading,
                _ => FlightStage::Flying,
            };
            let mut m = Motion::new(MotionKind::Flight { stage, container_transform: info.bounds, openness: info.openness }, self);
            m.drawn = to_root(me, root, info.rect);
            m.target = info.target.and_then(|t| to_root(me, root, t));
            m.progress = Some(info.progress);
            (m.key, m.key_item) = key_parts(&info.key);
            m.widget = from.as_ref().and_then(|o| o.downcast_ref::<gtk::Widget>()).cloned();
            m.from = from;
            m.to = to;
            out.push(m);
        }
    }
}
