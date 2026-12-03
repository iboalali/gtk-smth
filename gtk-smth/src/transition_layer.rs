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

use std::cell::RefCell;

use gtk::{glib, graphene, gsk, prelude::*, subclass::prelude::*};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct TransitionLayer {
        /// The content (the `child` property).
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// What each container flying children asked to be drawn, in its coordinates.
        pub(super) flights: RefCell<Vec<(glib::WeakRef<gtk::Widget>, gsk::RenderNode)>>,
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
                vec![glib::ParamSpecObject::builder::<gtk::Widget>("child")
                    .blurb("The content: usually all of a window's content")
                    .explicit_notify()
                    .build()]
            })
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "child" => self.set_child(value.get().expect("a widget")),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "child" => self.child.borrow().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some(child) = self.child.take() {
                child.unparent();
            }
            self.flights.take();
        }
    }

    impl WidgetImpl for TransitionLayer {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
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
