//! `SharedElement`: one end of a shared element transition, and the key that pairs it
//! with the other end (see `TransitionLayer` and `shared.rs`).

use std::cell::{Cell, RefCell};

use gtk::{glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::fit::ScaleFit;
use crate::layout_manager::Rect;
use crate::transition_layer::TransitionLayer;

/// What pairs the two ends of a shared element transition: two
/// [`SharedElement`]s with equal keys under one [`TransitionLayer`] are the same thing
/// on two screens.
///
/// A name (for `.ui` files and fixed elements: `"hero"`, `"photo-42"`), an object (a
/// model item, for rows and tiles made from a list model; compared by identity), or
/// both (`("thumbnail", item)`, when one item has several shared parts).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum SharedKey {
    /// A name.
    Name(glib::GString),
    /// An object, compared by identity: usually the model item a row or tile shows.
    Item(glib::Object),
    /// A name and an object: one part of an item.
    Both(glib::GString, glib::Object),
}

impl SharedKey {
    /// A key that is a name.
    pub fn name(name: impl Into<glib::GString>) -> Self {
        SharedKey::Name(name.into())
    }

    /// A key that is an object (compared by identity).
    pub fn item(item: &impl IsA<glib::Object>) -> Self {
        SharedKey::Item(item.as_ref().clone())
    }

    /// A key that is a name and an object.
    pub fn both(name: impl Into<glib::GString>, item: &impl IsA<glib::Object>) -> Self {
        SharedKey::Both(name.into(), item.as_ref().clone())
    }

    /// The name in it, if any.
    pub fn as_name(&self) -> Option<&str> {
        match self {
            SharedKey::Name(n) | SharedKey::Both(n, _) => Some(n.as_str()),
            SharedKey::Item(_) => None,
        }
    }

    /// The object in it, if any.
    pub fn as_item(&self) -> Option<&glib::Object> {
        match self {
            SharedKey::Item(o) | SharedKey::Both(_, o) => Some(o),
            SharedKey::Name(_) => None,
        }
    }

    fn from_parts(name: Option<glib::GString>, item: Option<glib::Object>) -> Option<Self> {
        match (name, item) {
            (Some(n), Some(o)) => Some(SharedKey::Both(n, o)),
            (Some(n), None) => Some(SharedKey::Name(n)),
            (None, Some(o)) => Some(SharedKey::Item(o)),
            (None, None) => None,
        }
    }
}

impl From<&str> for SharedKey {
    fn from(name: &str) -> Self {
        SharedKey::Name(name.into())
    }
}

impl From<String> for SharedKey {
    fn from(name: String) -> Self {
        SharedKey::Name(name.into())
    }
}

impl From<&String> for SharedKey {
    fn from(name: &String) -> Self {
        SharedKey::Name(name.as_str().into())
    }
}

impl From<glib::GString> for SharedKey {
    fn from(name: glib::GString) -> Self {
        SharedKey::Name(name)
    }
}

impl From<glib::Object> for SharedKey {
    fn from(item: glib::Object) -> Self {
        SharedKey::Item(item)
    }
}

impl From<&SharedKey> for SharedKey {
    fn from(key: &SharedKey) -> Self {
        key.clone()
    }
}

/// How a [`SharedElement`]'s content is drawn in a box of another size while it flies.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, glib::Enum)]
#[enum_type(name = "SmthSharedResize")]
#[non_exhaustive]
pub enum SharedResize {
    /// Laid out once, at the size it has on its own screen, and scaled into the moving
    /// box with the element's `scale-fit` and alignment (like
    /// [`SizeMode::Scale`](crate::SizeMode::Scale)): text is never wrapped again on the
    /// way. The default.
    #[default]
    Scale,
    /// Drawn at its own size, from the top and the start edge, and clipped by the moving
    /// box (pictures that should not be scaled, maps).
    Clip,
}

/// How an element's content goes into a box: its `resize`, `scale-fit` and alignment.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct ResizeSpec {
    pub(crate) resize: SharedResize,
    pub(crate) fit: ScaleFit,
    /// 0 = left / top, 1 = right / bottom (already mirrored for right to left).
    pub(crate) align: (f64, f64),
}

mod imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::SharedElement)]
    pub struct SharedElement {
        /// The content.
        #[property(get, set = Self::set_child, nullable, explicit_notify)]
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// The key as a name: elements with equal keys are the two ends of a transition.
        /// With `key-item` set as well, the key is both.
        #[property(get, set = Self::set_key, nullable, explicit_notify)]
        pub(super) key: RefCell<Option<glib::GString>>,
        /// The key as an object, compared by identity (the model item a row or tile
        /// shows; in a list item template, bound to the list item's `item`).
        #[property(get, set = Self::set_key_item, nullable, explicit_notify)]
        pub(super) key_item: RefCell<Option<glib::Object>>,
        /// How the content is drawn in a box of another size while it flies.
        #[property(get, set = Self::set_resize, explicit_notify, builder(SharedResize::Scale))]
        pub(super) resize: Cell<SharedResize>,
        /// How the content is fitted into the moving box with `resize` `scale`: `cover`
        /// for a photo, `fill-width` (the default) for text.
        #[property(get, set = Self::set_scale_fit, explicit_notify, builder(ScaleFit::FillWidth))]
        pub(super) scale_fit: Cell<ScaleFit>,
        /// Where the scaled content sits in the moving box across: 0 the start edge (the
        /// default), 1 the end edge (mirrored in right to left).
        #[property(get, set = Self::set_scale_xalign, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        pub(super) scale_xalign: Cell<f64>,
        /// Where the scaled content sits in the moving box down: 0 the top (the default,
        /// text reads from its first line), 1 the bottom.
        #[property(get, set = Self::set_scale_yalign, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        pub(super) scale_yalign: Cell<f64>,
        /// Drawn from a texture taken when the flight starts, instead of live: for content
        /// with much text (scaling text live draws every glyph again at each scale). What
        /// changes inside shows when it lands.
        #[property(get, set = Self::set_as_picture, explicit_notify)]
        pub(super) as_picture: Cell<bool>,
        /// Not ready to be flown to yet (a picture still loading): a transition holds the
        /// element at its source until this is false again, or the layer's
        /// `postpone-timeout` has passed.
        #[property(get, set = Self::set_postponed, explicit_notify)]
        pub(super) postponed: Cell<bool>,
        /// As the source of a transition, stay drawn in place while the element flies
        /// (by default the source leaves a hole).
        #[property(get, set = Self::set_keep_source_visible, explicit_notify)]
        pub(super) keep_source_visible: Cell<bool>,
        /// On a navigation page that slides in or out (the layer's `navigation-view`):
        /// fly to and from where the element is on the sliding page, instead of its
        /// resting place on the page (the default: the direct path, while the pages
        /// slide under it).
        #[property(get, set = Self::set_ride_page, explicit_notify)]
        pub(super) ride_page: Cell<bool>,
        /// The layer it is registered with (while mapped), and under which key.
        pub(super) layer: glib::WeakRef<TransitionLayer>,
        pub(super) registered: RefCell<Option<SharedKey>>,
        /// In a flight that draws it elsewhere: nothing is drawn in place.
        pub(super) hidden: Cell<bool>,
        pub(super) in_flight: Cell<bool>,
    }

    impl Default for SharedElement {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                key: RefCell::default(),
                key_item: RefCell::default(),
                resize: Cell::new(SharedResize::Scale),
                scale_fit: Cell::new(ScaleFit::FillWidth),
                scale_xalign: Cell::new(0.0),
                scale_yalign: Cell::new(0.0),
                as_picture: Cell::new(false),
                postponed: Cell::new(false),
                keep_source_visible: Cell::new(false),
                ride_page: Cell::new(false),
                layer: glib::WeakRef::new(),
                registered: RefCell::default(),
                hidden: Cell::new(false),
                in_flight: Cell::new(false),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for SharedElement {
        const NAME: &'static str = "SmthSharedElement";
        type Type = super::SharedElement;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("sharedelement");
            klass.set_accessible_role(gtk::AccessibleRole::Generic);
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for SharedElement {
        fn dispose(&self) {
            self.unregister();
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SharedElement {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            // In flight, the layer above draws the content where the flight is; the
            // child stays where it is in the tree (input, focus, accessibility).
            if self.hidden.get() {
                return;
            }
            if let Some(child) = self.child.borrow().as_ref() {
                self.obj().snapshot_child(child, snapshot);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.register();
        }

        fn unmap(&self) {
            self.unregister();
            self.parent_unmap();
        }

        fn compute_expand(&self, hexpand: &mut bool, vexpand: &mut bool) {
            if let Some(child) = self.child.borrow().as_ref() {
                *hexpand = child.compute_expand(gtk::Orientation::Horizontal);
                *vexpand = child.compute_expand(gtk::Orientation::Vertical);
            }
        }

        fn focus(&self, direction: gtk::DirectionType) -> bool {
            self.child.borrow().as_ref().is_some_and(|c| c.child_focus(direction))
        }
    }

    impl BuildableImpl for SharedElement {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                Some(widget) => self.set_child(Some(widget.clone())),
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl SharedElement {
        fn set_child(&self, child: Option<gtk::Widget>) {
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
            self.obj().notify_child();
        }

        fn set_key(&self, key: Option<glib::GString>) {
            if *self.key.borrow() == key {
                return;
            }
            self.key.replace(key);
            self.key_changed();
            self.obj().notify_key();
        }

        fn set_key_item(&self, item: Option<glib::Object>) {
            if *self.key_item.borrow() == item {
                return;
            }
            self.key_item.replace(item);
            self.key_changed();
            self.obj().notify_key_item();
        }

        fn set_resize(&self, resize: SharedResize) {
            if self.resize.replace(resize) != resize {
                self.obj().notify_resize();
            }
        }

        fn set_scale_fit(&self, fit: ScaleFit) {
            if self.scale_fit.replace(fit) != fit {
                self.obj().notify_scale_fit();
            }
        }

        fn set_scale_xalign(&self, value: f64) {
            let value = value.clamp(0.0, 1.0);
            if self.scale_xalign.replace(value) != value {
                self.obj().notify_scale_xalign();
            }
        }

        fn set_scale_yalign(&self, value: f64) {
            let value = value.clamp(0.0, 1.0);
            if self.scale_yalign.replace(value) != value {
                self.obj().notify_scale_yalign();
            }
        }

        fn set_ride_page(&self, value: bool) {
            if self.ride_page.replace(value) != value {
                self.obj().notify_ride_page();
            }
        }

        fn set_as_picture(&self, value: bool) {
            if self.as_picture.replace(value) != value {
                self.obj().notify_as_picture();
            }
        }

        fn set_postponed(&self, value: bool) {
            if self.postponed.replace(value) != value {
                // A transition holding for it looks again in its next frame.
                if let Some(layer) = self.layer.upgrade() {
                    layer.queue_draw();
                }
                self.obj().notify_postponed();
            }
        }

        fn set_keep_source_visible(&self, value: bool) {
            if self.keep_source_visible.replace(value) != value {
                self.obj().notify_keep_source_visible();
            }
        }

        pub(super) fn shared_key(&self) -> Option<SharedKey> {
            SharedKey::from_parts(self.key.borrow().clone(), self.key_item.borrow().clone())
        }

        /// Known to the layer above while mapped and keyed.
        fn register(&self) {
            let obj = self.obj();
            let (Some(key), Some(layer)) = (self.shared_key(), TransitionLayer::above(obj.upcast_ref())) else { return };
            layer.imp().shared.borrow_mut().register(&key, &obj);
            self.layer.set(Some(&layer));
            self.registered.replace(Some(key));
        }

        fn unregister(&self) {
            let key = self.registered.take();
            let layer = self.layer.upgrade();
            self.layer.set(None);
            if let (Some(key), Some(layer)) = (key, layer) {
                layer.imp().shared.borrow_mut().unregister(&key, &self.obj());
            }
        }

        /// A recycled row shows another item: whatever flew to the old one is lost.
        fn key_changed(&self) {
            if self.obj().is_mapped() {
                self.unregister();
                self.register();
            }
        }
    }
}

glib::wrapper! {
    /// One end of a shared element transition: a wrapper around the content (a picture, a
    /// card, a title) with a [key](SharedKey). Two elements with equal keys under one
    /// [`TransitionLayer`] are the same thing on two screens; when one screen replaces
    /// the other, the content flies from where it was to where it is now, drawn above
    /// both by the layer, instead of the old view cutting to the new one. See
    /// [`TransitionLayer::begin_transition`] and
    /// [`TransitionLayer::set_navigation_view`] for what starts a transition.
    ///
    /// It takes the size of its child, like `AdwBin`, has no accessible role of its own
    /// and isn't focusable. In a flight nothing about the element or its child changes
    /// in the widget tree: input, focus and accessibility stay where they are, only the
    /// drawing is lifted into the layer (the element draws nothing in place meanwhile,
    /// without touching the child's opacity or visibility). Give the wrapper no
    /// background or border of its own: those would stay behind.
    ///
    /// **What is drawn in flight.** One content, laid out once and never again on the
    /// way (no text is wrapped again): the larger of the two ends, scaled (the
    /// [`resize`](Self::set_resize) and [`scale-fit`](Self::set_scale_fit) of the element
    /// whose content it is) into a box that goes from the source's box to the target's.
    /// A thumbnail opening into a full picture draws the full picture growing out of
    /// the tile, and the same picture shrinking into the tile on the way back. With
    /// reduced motion nothing moves: the source fades out where it is while the target
    /// fades in where it is.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # fn f(thumbnail: gtk::Picture, picture: gtk::Picture) {
    /// use gtk_smth::{ScaleFit, SharedElement};
    ///
    /// // On the gallery page…
    /// let tile = SharedElement::new("photo-42");
    /// tile.set_child(Some(thumbnail));
    /// // …and on the detail page. The same key: they are one thing.
    /// let hero = SharedElement::new("photo-42");
    /// hero.set_child(Some(picture));
    /// hero.set_scale_fit(ScaleFit::Cover);
    /// hero.set_scale_xalign(0.5);
    /// # }
    /// ```
    ///
    /// CSS node: `sharedelement`. GObject type: `SmthSharedElement`.
    pub struct SharedElement(ObjectSubclass<imp::SharedElement>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for SharedElement {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl SharedElement {
    /// An element with `key`: a name (`"photo-42"`), or a [`SharedKey`] made from a
    /// model item.
    pub fn new(key: impl Into<SharedKey>) -> Self {
        let this = Self::default();
        this.set_shared_key(Some(key));
        this
    }

    /// An element without a key: it takes part in nothing until it gets one (the
    /// opt-out for one element).
    pub fn unkeyed() -> Self {
        Self::default()
    }

    /// Its key: the `key` and `key-item` properties as one value.
    pub fn shared_key(&self) -> Option<SharedKey> {
        self.imp().shared_key()
    }

    /// Set the key (the `key` and `key-item` properties together); `None` takes the
    /// element out of every transition.
    pub fn set_shared_key(&self, key: Option<impl Into<SharedKey>>) {
        let (name, item) = match key.map(Into::into) {
            None => (None, None),
            Some(SharedKey::Name(n)) => (Some(n), None),
            Some(SharedKey::Item(o)) => (None, Some(o)),
            Some(SharedKey::Both(n, o)) => (Some(n), Some(o)),
        };
        let _freeze = self.freeze_notify();
        self.set_key(name);
        self.set_key_item(item);
    }

    /// Whether a transition is drawing this element somewhere else right now (as its
    /// source or its target).
    pub fn is_in_flight(&self) -> bool {
        self.imp().in_flight.get()
    }

    /// Whether it draws nothing in place right now (in flight, and not a source that
    /// stays visible).
    #[doc(hidden)]
    pub fn is_hidden_in_place(&self) -> bool {
        self.imp().hidden.get()
    }

    /// Its `resize`, `scale-fit` and alignment, mirrored for right to left.
    pub(crate) fn resize_spec(&self) -> ResizeSpec {
        let imp = self.imp();
        let x = imp.scale_xalign.get();
        let x = if self.direction() == gtk::TextDirection::Rtl { 1.0 - x } else { x };
        ResizeSpec { resize: imp.resize.get(), fit: imp.scale_fit.get(), align: (x, imp.scale_yalign.get()) }
    }

    /// Start or stop being part of a flight: `hidden` draws nothing in place.
    pub(crate) fn set_flight(&self, in_flight: bool, hidden: bool) {
        let imp = self.imp();
        imp.in_flight.set(in_flight);
        if imp.hidden.replace(hidden) != hidden {
            self.queue_draw();
        }
    }

    /// Whether it can be measured: mapped and laid out with a size. (Bounds of a widget
    /// that isn't allocated yet are silently 0×0 or where it was before.)
    pub(crate) fn is_placed(&self) -> bool {
        self.is_mapped() && self.width() > 0 && self.height() > 0
    }

    /// Its box in `layer`'s coordinates, as it is laid out now, transforms included.
    pub(crate) fn bounds_in(&self, layer: &TransitionLayer) -> Option<Rect> {
        if !self.is_placed() {
            return None;
        }
        let b = self.compute_bounds(layer)?;
        Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }

    /// Its content's drawing as of now (its coordinates) and the size it is laid out at.
    /// GTK keeps a widget's render node until the widget draws again, so this costs
    /// next to nothing while the content doesn't change.
    pub(crate) fn record(&self) -> Option<(gsk::RenderNode, (f64, f64))> {
        if !self.is_placed() {
            return None;
        }
        let child = self.imp().child.borrow().clone()?;
        let snapshot = gtk::Snapshot::new();
        self.snapshot_child(&child, &snapshot);
        Some((snapshot.to_node()?, (self.width() as f64, self.height() as f64)))
    }

    /// A texture of its content as it is laid out now, as a render node (its
    /// coordinates); `None` when it can't be rendered or is too large to be worth one.
    pub(crate) fn record_picture(&self) -> Option<(gsk::RenderNode, (f64, f64))> {
        const MAX: f64 = 4096.0;
        if !self.is_placed() {
            return None;
        }
        let child = self.imp().child.borrow().clone()?;
        let scale = self.native()?.surface()?.scale();
        let size = (self.width() as f64, self.height() as f64);
        if size.0 * scale > MAX || size.1 * scale > MAX {
            return None;
        }
        let seen = graphene::Rect::new(-32.0, -32.0, size.0 as f32 + 64.0, size.1 as f32 + 64.0);
        let picture = crate::picture::take(self.upcast_ref(), &child, None, 1.0, Some(seen))?;
        let snapshot = gtk::Snapshot::new();
        picture.snapshot(&snapshot);
        Some((snapshot.to_node()?, size))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_compare_by_name_and_identity() {
        let a: glib::Object = glib::Object::new::<glib::Object>();
        let b: glib::Object = glib::Object::new::<glib::Object>();
        assert_eq!(SharedKey::from("photo"), SharedKey::name("photo"));
        assert_ne!(SharedKey::from("photo"), SharedKey::from("other"));
        assert_eq!(SharedKey::item(&a), SharedKey::from(a.clone()));
        assert_ne!(SharedKey::item(&a), SharedKey::item(&b));
        assert_ne!(SharedKey::both("thumb", &a), SharedKey::item(&a));
        assert_ne!(SharedKey::both("thumb", &a), SharedKey::name("thumb"));
        assert_eq!(SharedKey::both("thumb", &a), SharedKey::both("thumb", &a));
        assert_eq!(SharedKey::both("thumb", &a).as_name(), Some("thumb"));
        assert_eq!(SharedKey::both("thumb", &a).as_item(), Some(&a));
        assert_eq!(SharedKey::name("x").as_item(), None);
        let mut set = std::collections::HashSet::new();
        set.insert(SharedKey::item(&a));
        assert!(set.contains(&SharedKey::item(&a)) && !set.contains(&SharedKey::item(&b)));
    }
}
