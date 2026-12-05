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

use crate::shared::{self, SharedTransition};
use crate::shared_element::SharedKey;

/// The default of `postpone-timeout` (ms).
const DEFAULT_POSTPONE_TIMEOUT: u32 = 300;

mod imp {
    use super::*;

    pub struct TransitionLayer {
        /// The content (the `child` property).
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// What each container flying children asked to be drawn, in its coordinates.
        pub(super) flights: RefCell<Vec<(glib::WeakRef<gtk::Widget>, gsk::RenderNode)>>,
        /// The shared elements below, and their transitions.
        pub(crate) shared: RefCell<shared::Shared>,
        /// How long a transition waits for a target that isn't ready (ms).
        pub(crate) postpone_timeout: Cell<u32>,
    }

    impl Default for TransitionLayer {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                flights: RefCell::default(),
                shared: RefCell::default(),
                postpone_timeout: Cell::new(DEFAULT_POSTPONE_TIMEOUT),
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
                    glib::ParamSpecUInt::builder("postpone-timeout")
                        .blurb("How long a shared element transition waits for a target that isn't ready, in ms")
                        .default_value(DEFAULT_POSTPONE_TIMEOUT)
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
                ]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => self.set_child(value.get().expect("a widget")),
                "postpone-timeout" => self.obj().set_postpone_timeout(value.get().expect("a number")),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                "postpone-timeout" => self.postpone_timeout.get().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            shared::stop(&self.obj());
            if let Some(child) = self.child.take() {
                child.unparent();
            }
            self.flights.take();
        }
    }

    impl WidgetImpl for TransitionLayer {
        fn unmap(&self) {
            // Nothing is drawn any more: shared elements land where they are.
            shared::stop(&self.obj());
            self.parent_unmap();
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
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
                snapshot.transform(Some(&gsk::Transform::new().matrix(&m)));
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
    /// over; with reduced motion the elements crossfade in place instead of moving.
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
        self.imp().shared.borrow().flight_info()
    }

    /// How many mapped shared elements have `key` (for tests and the demos' checks).
    #[doc(hidden)]
    pub fn n_shared_elements(&self, key: impl Into<SharedKey>) -> usize {
        self.imp().shared.borrow().n_registered(&key.into())
    }

    /// The nearest layer above `widget`.
    pub(crate) fn above(widget: &gtk::Widget) -> Option<TransitionLayer> {
        widget.ancestor(Self::static_type()).and_downcast()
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
