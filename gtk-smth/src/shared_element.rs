//! `SharedElement`: one end of a shared element transition, and the key that pairs it
//! with the other end (see `TransitionLayer` and `shared.rs`).

use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};

use crate::container_transform::{ContainerTransform, FadeMode, FitMode, SharedMode};
use crate::fit::ScaleFit;
use crate::layout_manager::Rect;
use crate::transition_layer::TransitionLayer;

/// The opacity of a popup anchored inside an element while the layer draws the element
/// elsewhere: the least GTK draws (its opacity is kept in 255ths, and at 0 a surface
/// isn't drawn again at all), nothing to see.
const POPUP_OPACITY: f64 = 1.0 / 255.0;

/// What pairs the two ends of a shared element transition: two
/// [`SharedElement`]s with equal keys under one [`TransitionLayer`] are the same thing
/// on two screens.
///
/// A name (for `.ui` files and fixed elements: `"hero"`, `"photo-42"`), an object (a
/// model item, for rows and tiles made from a list model; compared by identity), or
/// both (`("thumbnail", item)`, when one item has several shared parts).
///
/// GObject type: `SmthSharedKey` (boxed).
#[derive(Clone, Debug, PartialEq, Eq, Hash, glib::Boxed)]
#[boxed_type(name = "SmthSharedKey")]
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

/// Whether a [`SharedElement`]'s content flies live or as a picture (a texture of it).
///
/// Scaling live text costs: GTK's renderers draw every glyph again at each size, a few
/// tenths of a millisecond per label and frame. A picture costs one rendering (a
/// millisecond or two) and then next to nothing, and stays good for as long as the
/// content isn't drawn again: the layer keeps it for the way back and for the next time.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, glib::Enum)]
#[enum_type(name = "SmthSharedPicture")]
#[non_exhaustive]
pub enum SharedPicture {
    /// Live, except that content with text in it is drawn from a picture whenever the
    /// layer has one of the content exactly as it is drawn now: never a picture that is
    /// out of date (content that changes in flight shows live, at once), and never a
    /// frame that waits for one (pictures are taken when nothing moves, after a flight
    /// has landed, or a little at a time on the way). In a container transform
    /// ([`SharedMode::Bounds`]), where two whole screens of content are scaled, text is
    /// drawn from a picture from the first frame on: each end's is taken when the
    /// flight first draws it. The default.
    #[default]
    Auto,
    /// Always a picture, taken when the flight starts (or kept from the last one, while
    /// the content hasn't changed since): what changes inside the element on the way
    /// shows when it lands. For content that is expensive to draw at another size, or
    /// that redraws all the time (a spinner) and should stand still on the way.
    Always,
    /// Always live.
    Never,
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
        /// How it flies: `element` (the default: one content moves and is scaled) or
        /// `bounds` (the container transform: both ends' contents fade into each other
        /// in one moving rounded box).
        #[property(get, set = Self::set_mode, explicit_notify, builder(SharedMode::Element))]
        pub(super) mode: Cell<SharedMode>,
        /// The look of the container transform (`mode` `bounds`), as one value; every
        /// part of it is a property of its own too, for `.ui` files: `fade-mode`,
        /// `fit-mode`, `scrim`, `elevation`, `container-color` and the progress ranges
        /// (`fade-range-start`, `fade-range-end`, `scale-range-…`, `scale-mask-range-…`,
        /// `shape-mask-range-…`).
        #[property(get, set = Self::set_container, explicit_notify)]
        /// How the two contents of the container transform fade into each other.
        #[property(name = "fade-mode", get = |imp: &Self| imp.container.get().fade, set = Self::set_fade_mode, type = FadeMode, explicit_notify, builder(FadeMode::In))]
        /// How the two contents of the container transform are scaled into the box.
        #[property(name = "fit-mode", get = |imp: &Self| imp.container.get().fit, set = Self::set_fit_mode, type = FitMode, explicit_notify, builder(FitMode::Auto))]
        /// What darkens everything behind the box of the container transform (32 %
        /// black by default); unset (in a `.ui` file, where a colour can't be unset:
        /// `rgba(0,0,0,0)`) for no scrim.
        #[property(name = "scrim", get = |imp: &Self| imp.container.get().scrim, set = Self::set_scrim, type = Option<gdk::RGBA>, nullable, explicit_notify)]
        /// Whether the box of the container transform has a shadow on the way (it has by
        /// default).
        #[property(name = "elevation", get = |imp: &Self| imp.container.get().elevation, set = Self::set_elevation, type = bool, default = true, explicit_notify)]
        /// The background of the box of the container transform, under both contents
        /// (none by default; a colour with no alpha, `rgba(0,0,0,0)`, is none).
        #[property(name = "container-color", get = |imp: &Self| imp.container.get().color, set = Self::set_container_color, type = Option<gdk::RGBA>, nullable, explicit_notify)]
        /// Where in the container transform's way (its openness: 0 closed, 1 open) the two
        /// contents start fading into each other (0 by default, Material's).
        #[property(name = "fade-range-start", get = |imp: &Self| imp.container.get().ranges.fade.start, set = Self::set_fade_range_start, type = f64, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        /// Where the two contents of the container transform have faded into each other
        /// (0.25 by default, Material's).
        #[property(name = "fade-range-end", get = |imp: &Self| imp.container.get().ranges.fade.end, set = Self::set_fade_range_end, type = f64, minimum = 0.0, maximum = 1.0, default = 0.25, explicit_notify)]
        /// Where the box of the container transform starts going from the closed end's
        /// width to the open end's (its height with `fit-mode` `height`; 0 by default).
        #[property(name = "scale-range-start", get = |imp: &Self| imp.container.get().ranges.scale.start, set = Self::set_scale_range_start, type = f64, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        /// Where the box of the container transform has the open end's width (its height
        /// with `fit-mode` `height`; 1 by default).
        #[property(name = "scale-range-end", get = |imp: &Self| imp.container.get().ranges.scale.end, set = Self::set_scale_range_end, type = f64, minimum = 0.0, maximum = 1.0, default = 1.0, explicit_notify)]
        /// Where the box of the container transform starts letting go of the closed end's
        /// proportions (0 by default).
        #[property(name = "scale-mask-range-start", get = |imp: &Self| imp.container.get().ranges.scale_mask.start, set = Self::set_scale_mask_range_start, type = f64, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        /// Where the box of the container transform has the open end's proportions (1 by
        /// default).
        #[property(name = "scale-mask-range-end", get = |imp: &Self| imp.container.get().ranges.scale_mask.end, set = Self::set_scale_mask_range_end, type = f64, minimum = 0.0, maximum = 1.0, default = 1.0, explicit_notify)]
        /// Where the corner radius of the container transform's box starts going from the
        /// closed end's to the open end's (0 by default).
        #[property(name = "shape-mask-range-start", get = |imp: &Self| imp.container.get().ranges.shape_mask.start, set = Self::set_shape_mask_range_start, type = f64, minimum = 0.0, maximum = 1.0, default = 0.0, explicit_notify)]
        /// Where the corner radius of the container transform's box is the open end's (0.75
        /// by default, Material's).
        #[property(name = "shape-mask-range-end", get = |imp: &Self| imp.container.get().ranges.shape_mask.end, set = Self::set_shape_mask_range_end, type = f64, minimum = 0.0, maximum = 1.0, default = 0.75, explicit_notify)]
        pub(super) container: Cell<ContainerTransform>,
        /// The corner radius of the element's box, in pixels: what the container
        /// transform's box starts from, or ends with, at this end (0 by default).
        #[property(get, set = Self::set_radius, minimum = 0.0, default = 0.0, explicit_notify)]
        pub(super) radius: Cell<f64>,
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
        /// Whether the content flies live or as a picture: `auto` (the default: live, and
        /// text from a picture while the layer has one that is up to date), `always` or
        /// `never`.
        #[property(get, set = Self::set_picture, explicit_notify, builder(SharedPicture::Auto))]
        pub(super) picture: Cell<SharedPicture>,
        /// Not ready to be flown to yet (a picture still loading): a transition holds the
        /// element at its source until this is false again, or the layer's
        /// `postpone-timeout` has passed.
        #[property(get, set = Self::set_postponed, explicit_notify)]
        pub(super) postponed: Cell<bool>,
        /// As the source of a transition, stay drawn in place while the element flies
        /// (by default the source leaves a hole).
        #[property(get, set = Self::set_keep_source_visible, explicit_notify)]
        pub(super) keep_source_visible: Cell<bool>,
        /// While another element in the layer has its key, draw nothing in place: an
        /// empty gap of its size. For a row of a list whose item is open in a detail pane
        /// beside it (the pane takes the row's key): the row flew into the pane, so it
        /// isn't drawn twice. It stays in the widget tree (focus, input, accessibility).
        /// Elements that have it too don't count as the other one.
        #[property(get, set = Self::set_leave_gap, explicit_notify)]
        pub(super) leave_gap: Cell<bool>,
        /// On a navigation page that slides in or out (the layer's `navigation-view`):
        /// fly to and from where the element is on the sliding page, instead of its
        /// resting place on the page (the default: the direct path, while the pages
        /// slide under it).
        #[property(get, set = Self::set_ride_page, explicit_notify)]
        pub(super) ride_page: Cell<bool>,
        /// The layer it is registered with (while mapped), and under which key.
        pub(super) layer: glib::WeakRef<TransitionLayer>,
        pub(super) registered: RefCell<Option<SharedKey>>,
        /// The layer above it while it is mapped without a key: what it shows then is
        /// kept at the start of a transition, for the key it may take in it (see
        /// [`crate::shared`]'s `Beneath`).
        pub(super) unkeyed_in: glib::WeakRef<TransitionLayer>,
        /// In a flight that draws it elsewhere: nothing is drawn in place.
        pub(super) hidden: Cell<bool>,
        /// With `leave-gap`, another element has its key: nothing is drawn in place.
        pub(super) gap: Cell<bool>,
        pub(super) in_flight: Cell<bool>,
        /// The popups anchored inside it that were turned see-through while it draws
        /// nothing in place, with the opacity each had (see
        /// [`hide_popups`](super::SharedElement::hide_popups)).
        pub(super) popups: RefCell<Vec<(glib::WeakRef<gtk::Widget>, f64)>>,
        /// A picture of the content, good while the content is drawn the same.
        pub(super) taken: RefCell<Option<Taken>>,
        /// The content's drawing as of the last frame it flew in.
        pub(super) seen: RefCell<Option<gsk::RenderNode>>,
        /// Whether a drawing of the content has text in it (the drawing asked about last).
        pub(super) text: RefCell<Option<(gsk::RenderNode, bool)>>,
        /// What it stands in for when it isn't in the widget tree: a box of another
        /// widget (see [`SharedBounds`](super::SharedBounds)).
        pub(super) stand_in: RefCell<Option<super::StandIn>>,
    }

    impl Default for SharedElement {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                key: RefCell::default(),
                key_item: RefCell::default(),
                mode: Cell::new(SharedMode::Element),
                container: Cell::new(ContainerTransform::default()),
                radius: Cell::new(0.0),
                resize: Cell::new(SharedResize::Scale),
                scale_fit: Cell::new(ScaleFit::FillWidth),
                scale_xalign: Cell::new(0.0),
                scale_yalign: Cell::new(0.0),
                picture: Cell::new(SharedPicture::Auto),
                postponed: Cell::new(false),
                keep_source_visible: Cell::new(false),
                leave_gap: Cell::new(false),
                ride_page: Cell::new(false),
                layer: glib::WeakRef::new(),
                registered: RefCell::default(),
                unkeyed_in: glib::WeakRef::new(),
                hidden: Cell::new(false),
                gap: Cell::new(false),
                in_flight: Cell::new(false),
                popups: RefCell::default(),
                taken: RefCell::default(),
                seen: RefCell::default(),
                text: RefCell::default(),
                stand_in: RefCell::default(),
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
        fn constructed(&self) {
            self.parent_constructed();
            // A picture is rendered for one scale.
            self.obj().connect_scale_factor_notify(|obj| obj.drop_picture());
        }

        fn dispose(&self) {
            self.obj().show_popups();
            self.obj().drop_picture();
            self.unregister();
            if let Some(child) = self.child.take() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for SharedElement {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            // In flight, the layer above draws the content where the flight is; the
            // child stays where it is in the tree (input, focus, accessibility). So does
            // one that leaves a gap while another element has its key.
            if self.hidden.get() || self.gap.get() {
                return;
            }
            if let Some(child) = self.child.borrow().as_ref() {
                self.obj().snapshot_child(child, snapshot);
            }
        }

        fn map(&self) {
            self.parent_map();
            self.register();
            if self.hidden.get() {
                self.obj().hide_popups();
            }
        }

        fn unmap(&self) {
            self.unregister();
            // (Its popups are unmapped with it: whatever shows it again shows them as
            // they were.)
            self.obj().show_popups();
            self.parent_unmap();
        }

        fn unrealize(&self) {
            // (The picture stays: a page that is popped is unrealized, and the same
            // page shown again draws the same. It is for the renderer that made it.)
            self.obj().imp().seen.take();
            self.parent_unrealize();
        }

        fn system_setting_changed(&self, settings: &gtk::SystemSetting) {
            // Another theme, font or scale: whatever was drawn before is out of date
            // (the content is drawn again too; this doesn't wait for that).
            self.obj().drop_picture();
            self.parent_system_setting_changed(settings);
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
            let item = self.key_item.borrow().clone();
            self.set_key_parts(key, item);
        }

        fn set_key_item(&self, item: Option<glib::Object>) {
            let key = self.key.borrow().clone();
            self.set_key_parts(key, item);
        }

        /// Both parts of the key at once: the layer sees the old key, then the new one,
        /// never a mix of the two (which could be another element's key).
        pub(super) fn set_key_parts(&self, key: Option<glib::GString>, item: Option<glib::Object>) {
            let key_changed = *self.key.borrow() != key;
            let item_changed = *self.key_item.borrow() != item;
            if !key_changed && !item_changed {
                return;
            }
            self.key.replace(key);
            self.key_item.replace(item);
            self.key_changed();
            let obj = self.obj();
            let _freeze = obj.freeze_notify();
            if key_changed {
                obj.notify_key();
            }
            if item_changed {
                obj.notify_key_item();
            }
        }

        fn set_mode(&self, mode: SharedMode) {
            if self.mode.replace(mode) != mode {
                // (A container gets the renderer ready for its pictures.)
                if let Some(layer) = self.layer.upgrade() {
                    crate::shared::picture_policy_changed(&layer, &self.obj());
                }
                self.obj().notify_mode();
            }
        }

        fn set_container(&self, mut container: ContainerTransform) {
            // A colour that draws nothing is none: how a `.ui` file, where a colour
            // can't be unset, says "no scrim" or "no colour" (`rgba(0,0,0,0)`).
            container.scrim = container.scrim.filter(|c| c.alpha() > 0.0);
            container.color = container.color.filter(|c| c.alpha() > 0.0);
            let old = self.container.replace(container);
            if old == container {
                return;
            }
            let obj = self.obj();
            let _freeze = obj.freeze_notify();
            obj.notify_container();
            if old.fade != container.fade {
                obj.notify_fade_mode();
            }
            if old.fit != container.fit {
                obj.notify_fit_mode();
            }
            if old.scrim != container.scrim {
                obj.notify_scrim();
            }
            if old.elevation != container.elevation {
                obj.notify_elevation();
            }
            if old.color != container.color {
                obj.notify_container_color();
            }
            if old.ranges.fade.start != container.ranges.fade.start {
                obj.notify_fade_range_start();
            }
            if old.ranges.fade.end != container.ranges.fade.end {
                obj.notify_fade_range_end();
            }
            if old.ranges.scale.start != container.ranges.scale.start {
                obj.notify_scale_range_start();
            }
            if old.ranges.scale.end != container.ranges.scale.end {
                obj.notify_scale_range_end();
            }
            if old.ranges.scale_mask.start != container.ranges.scale_mask.start {
                obj.notify_scale_mask_range_start();
            }
            if old.ranges.scale_mask.end != container.ranges.scale_mask.end {
                obj.notify_scale_mask_range_end();
            }
            if old.ranges.shape_mask.start != container.ranges.shape_mask.start {
                obj.notify_shape_mask_range_start();
            }
            if old.ranges.shape_mask.end != container.ranges.shape_mask.end {
                obj.notify_shape_mask_range_end();
            }
        }

        fn set_fade_mode(&self, fade: FadeMode) {
            self.set_container(self.container.get().with_fade(fade));
        }

        fn set_fit_mode(&self, fit: FitMode) {
            self.set_container(self.container.get().with_fit(fit));
        }

        fn set_scrim(&self, scrim: Option<gdk::RGBA>) {
            self.set_container(self.container.get().with_scrim(scrim));
        }

        fn set_elevation(&self, elevation: bool) {
            self.set_container(self.container.get().with_elevation(elevation));
        }

        fn set_container_color(&self, color: Option<gdk::RGBA>) {
            self.set_container(self.container.get().with_color(color));
        }

        fn set_fade_range_start(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.fade.start = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_fade_range_end(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.fade.end = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_scale_range_start(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.scale.start = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_scale_range_end(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.scale.end = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_scale_mask_range_start(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.scale_mask.start = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_scale_mask_range_end(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.scale_mask.end = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_shape_mask_range_start(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.shape_mask.start = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_shape_mask_range_end(&self, value: f64) {
            let mut ranges = self.container.get().ranges;
            ranges.shape_mask.end = value.clamp(0.0, 1.0);
            self.set_container(self.container.get().with_ranges(ranges));
        }

        fn set_radius(&self, radius: f64) {
            let radius = radius.max(0.0);
            if self.radius.replace(radius) != radius {
                self.obj().notify_radius();
            }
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

        fn set_picture(&self, value: SharedPicture) {
            if self.picture.replace(value) != value {
                if value == SharedPicture::Never {
                    self.obj().drop_picture();
                }
                // (An element that is always a picture gets the renderer ready for it.)
                if let Some(layer) = self.layer.upgrade() {
                    crate::shared::picture_policy_changed(&layer, &self.obj());
                }
                self.obj().notify_picture();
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

        fn set_leave_gap(&self, value: bool) {
            if self.leave_gap.replace(value) != value {
                // (Whether it is a gap now, and whether it makes another one with its key
                // a gap: asked again for every element with its key.)
                if let (Some(layer), Some(key)) = (self.layer.upgrade(), self.registered.borrow().clone()) {
                    crate::shared::refresh_gaps(&layer, &key);
                }
                self.obj().notify_leave_gap();
            }
        }

        pub(super) fn shared_key(&self) -> Option<SharedKey> {
            SharedKey::from_parts(self.key.borrow().clone(), self.key_item.borrow().clone())
        }

        /// Known to the layer above while mapped and keyed.
        pub(super) fn register(&self) {
            let obj = self.obj();
            // (A row built off the screen to be measured is no one's end.)
            if crate::resolve::in_probe(obj.upcast_ref()) {
                return;
            }
            let layer = match self.stand_in.borrow().as_ref() {
                Some(stand_in) => stand_in.layer.upgrade(),
                None => TransitionLayer::above(obj.upcast_ref()),
            };
            let Some(layer) = layer else { return };
            if layer.imp().shared.try_borrow_mut().is_err() {
                // From inside the layer's frame (a drawing it records): right after.
                self.sync_later(&layer);
                return;
            }
            let Some(key) = self.shared_key() else {
                // (Without a key, in the widget tree: listed for what it shows before it
                // takes one.)
                if self.stand_in.borrow().is_none() {
                    layer.imp().shared.borrow_mut().list_unkeyed(&obj, true);
                    self.unkeyed_in.set(Some(&layer));
                }
                return;
            };
            layer.imp().shared.borrow_mut().register(&key, &obj);
            self.layer.set(Some(&layer));
            self.registered.replace(Some(key.clone()));
            // (It may leave a gap now, or make one with its key leave one.)
            crate::shared::refresh_gaps(&layer, &key);
            crate::shared::picture_policy_changed(&layer, &obj);
            // (In a dialog: the layer follows it as it opens and closes.)
            crate::shared::watch_dialog(&layer, &obj);
        }

        pub(super) fn unregister(&self) {
            // From inside the layer's frame (a drawing it records): right after.
            if let Some(layer) = [self.unkeyed_in.upgrade(), self.layer.upgrade()].into_iter().flatten().find(|l| l.imp().shared.try_borrow_mut().is_err()) {
                self.sync_later(&layer);
                return;
            }
            if let Some(layer) = self.unkeyed_in.upgrade() {
                layer.imp().shared.borrow_mut().list_unkeyed(&self.obj(), false);
            }
            self.unkeyed_in.set(None);
            // (Without its key it is no gap; one it made a gap may not be one any more.)
            self.obj().set_gap(false);
            let key = self.registered.take();
            let layer = self.layer.upgrade();
            self.layer.set(None);
            if let (Some(key), Some(layer)) = (key, layer) {
                layer.imp().shared.borrow_mut().unregister(&key, &self.obj());
                crate::shared::refresh_gaps(&layer, &key);
            }
        }

        /// Register or unregister right after `layer`'s frame, as the element is then
        /// (mapped, or a box's stand-in: registered; else not), in order with the
        /// layer's other changes asked for meanwhile.
        fn sync_later(&self, layer: &TransitionLayer) {
            let obj = self.obj().clone();
            layer.imp().later(move |_| {
                let imp = obj.imp();
                imp.unregister();
                if obj.is_mapped() || imp.stand_in.borrow().is_some() {
                    imp.register();
                }
            });
        }

        /// A recycled row shows another item: it is another element now. A flight to or
        /// from what it was under its old key goes on without it (the layer looks for
        /// the key again), and it draws in place again, as what it is now.
        fn key_changed(&self) {
            let obj = self.obj();
            let layer = self.layer.upgrade();
            if self.in_flight.get() {
                obj.set_flight(false, false);
            }
            if obj.is_mapped() || self.stand_in.borrow().is_some() {
                self.unregister();
                self.register();
            }
            if let Some(layer) = layer.or_else(|| self.layer.upgrade()) {
                layer.queue_draw();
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
    /// without touching the child's opacity or visibility). Popups anchored inside it
    /// are surfaces of their own that can't be drawn moved and scaled with it (a text
    /// field's touch carets, an open popover, the emoji chooser): they turn see-through
    /// while it draws nothing in place (also those made or shown on the way) and show
    /// again when it lands, still open, with the text's focus, cursor and selection as
    /// they were. Give the wrapper no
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
    /// **The container transform.** Two ends that look different (a list row and the
    /// page it opens, a button and the editor it becomes) set
    /// [`mode`](Self::set_mode) to [`SharedMode::Bounds`]: one rounded box grows from
    /// the smaller end's box to the larger end's with both contents in it, each scaled
    /// to the box and cut off by it, the one fading into the other, above a scrim that
    /// darkens the rest and with a shadow around it. One end in `Bounds` mode is
    /// enough. The look is a [`ContainerTransform`] ([`container`](Self::set_container),
    /// or its parts: [`fade-mode`](Self::set_fade_mode),
    /// [`fit-mode`](Self::set_fit_mode), [`scrim`](Self::set_scrim) (none:
    /// [`clear_scrim`](Self::clear_scrim)), [`elevation`](Self::set_elevation),
    /// [`container-color`](Self::set_container_color)), taken from the larger end if
    /// that is in `Bounds` mode and from the smaller one otherwise; the box's corners
    /// go from the one element's [`radius`](Self::set_radius) to the other's. The
    /// element's `resize` and `scale-fit` aren't used then. The way back is the way
    /// there in reverse. Give the larger end a background of its own (or the transform
    /// a colour): it covers the smaller one's content as it fades in.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # fn f(row_content: gtk::Box, page_content: gtk::Box) {
    /// use gtk_smth::{FadeMode, SharedElement, SharedMode};
    ///
    /// // A row in the list…
    /// let row = SharedElement::new("message-7");
    /// row.set_child(Some(row_content));
    /// row.set_mode(SharedMode::Bounds);
    /// row.set_radius(12.0);
    /// // …and the page it opens into.
    /// let page = SharedElement::new("message-7");
    /// page.set_child(Some(page_content));
    /// page.set_mode(SharedMode::Bounds);
    /// page.set_fade_mode(FadeMode::Through);
    /// # }
    /// ```
    ///
    /// The content flies live: what changes in it on the way shows at once. Text is the
    /// exception that costs (every glyph is drawn again at each size), so content with
    /// text is drawn from a picture of it whenever the layer has one that is exactly up
    /// to date; [`picture`](Self::set_picture) makes that always or never
    /// ([`SharedPicture`]).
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
        self.imp().set_key_parts(name, item);
    }

    /// Take the key away (both `key` and `key-item`): the element takes part in nothing
    /// until it has one again. The same as [`set_shared_key`](Self::set_shared_key) with
    /// `None`, which needs its type written out (`None::<SharedKey>`).
    pub fn clear_shared_key(&self) {
        self.set_shared_key(None::<SharedKey>);
    }

    /// No scrim behind the box of the container transform: the same as
    /// [`set_scrim`](Self::set_scrim) with `None`, which needs its type written out
    /// (`None::<gdk::RGBA>`). `set_scrim(Some(ContainerTransform::SCRIM))` puts the
    /// default back.
    pub fn clear_scrim(&self) {
        self.set_scrim(None::<gdk::RGBA>);
    }

    /// No background of its own for the box of the container transform (the default):
    /// the same as [`set_container_color`](Self::set_container_color) with `None`, which
    /// needs its type written out.
    pub fn clear_container_color(&self) {
        self.set_container_color(None::<gdk::RGBA>);
    }

    /// Keys the element to the item `list_item` shows, from now on: its `key-item` follows
    /// the list item's `item`, so it is the new item's when the list view binds the row to
    /// another one and none while the row shows nothing. For a list item factory that
    /// builds its rows in code (`GtkSignalListItemFactory`'s `setup`, relm4's
    /// `RelmListItem::setup`, a column view's cells); in a `.ui` list item template the
    /// same is `<binding name="key-item"><lookup name="item">GtkListItem</lookup></binding>`.
    ///
    /// The other end (the page the row opens) is keyed with the same item
    /// (`set_key_item`, or [`SharedKey::item`]). Returns the binding: dropping it does
    /// nothing, [`glib::Binding::unbind`] ends it.
    ///
    /// ```no_run
    /// # use gtk::prelude::*;
    /// # use gtk_smth::SharedElement;
    /// let factory = gtk::SignalListItemFactory::new();
    /// factory.connect_setup(|_, list_item| {
    ///     let list_item = list_item.downcast_ref::<gtk::ListItem>().unwrap();
    ///     let element = SharedElement::unkeyed();
    ///     element.set_child(Some(gtk::Picture::new()));
    ///     element.bind_list_item(list_item);
    ///     list_item.set_child(Some(&element));
    /// });
    /// ```
    pub fn bind_list_item(&self, list_item: &impl IsA<gtk::ListItem>) -> glib::Binding {
        list_item.as_ref().bind_property("item", self, "key-item").sync_create().build()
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
        let direction = self.tree_widget().map_or_else(|| self.direction(), |w| w.direction());
        let x = if direction == gtk::TextDirection::Rtl { 1.0 - x } else { x };
        ResizeSpec { resize: imp.resize.get(), fit: imp.scale_fit.get(), align: (x, imp.scale_yalign.get()) }
    }

    /// The look of its container transform, if it is in `bounds` mode.
    pub(crate) fn container_look(&self) -> Option<ContainerTransform> {
        (self.imp().mode.get() == SharedMode::Bounds).then(|| self.imp().container.get())
    }

    /// Start or stop being part of a flight: `hidden` draws nothing in place. (One that
    /// stands in for a box of another widget isn't drawn by itself: the layer says
    /// `element-hidden` for it.)
    pub(crate) fn set_flight(&self, in_flight: bool, hidden: bool) {
        let imp = self.imp();
        imp.in_flight.set(in_flight);
        if imp.hidden.replace(hidden) != hidden {
            if imp.stand_in.borrow().is_some() {
                // (A box that a flight starts from or goes to is the one the user is on,
                // as a row that opens a page keeps the focus there for the way back.)
                if hidden && let Some(accessible) = imp.stand_in.borrow().as_ref().map(|s| s.accessible.clone()) {
                    accessible.set_current(true);
                }
                // (A gap is drawn nothing either way.)
                if !imp.gap.get() {
                    self.emit_hidden(hidden);
                }
            } else {
                if hidden {
                    self.hide_popups();
                } else {
                    self.show_popups();
                }
                self.queue_draw();
            }
        }
    }

    /// With `leave-gap`: whether another element has its key now (see
    /// `shared::refresh_gaps`). The popups anchored in it stay as they
    /// are: it is still a place (a popover opened on the row points at its gap).
    pub(crate) fn set_gap(&self, gap: bool) {
        let imp = self.imp();
        if imp.gap.replace(gap) == gap || imp.hidden.get() {
            return;
        }
        if imp.stand_in.borrow().is_some() {
            self.emit_hidden(gap);
        } else {
            self.queue_draw();
        }
    }

    /// `element-hidden` for one that stands in for a box.
    fn emit_hidden(&self, hidden: bool) {
        let imp = self.imp();
        if let (Some(layer), Some(key)) = (imp.layer.upgrade(), imp.registered.borrow().clone()) {
            layer.emit_by_name::<()>("element-hidden", &[&key, &hidden]);
        }
    }

    /// Whether it draws nothing in place now because another element has its key (with
    /// [`leave-gap`](Self::set_leave_gap); a flight that draws it elsewhere doesn't
    /// count).
    pub fn is_gap(&self) -> bool {
        self.imp().gap.get()
    }

    /// Turn the popups anchored inside it see-through while the layer draws it
    /// elsewhere: the text handles of a text field or view (the touch carets), an open
    /// popover, the emoji chooser, the magnifier. Each is a surface of its own that the
    /// compositor places from the widget's allocation: it can't be drawn moved and
    /// scaled with the content, and would stay where the content rests, over whatever
    /// the flight leaves there. Nothing else about them changes (they stay shown and
    /// open, the text keeps its focus, cursor and selection), so they show again where
    /// they were when it lands. See-through, not opacity 0: GTK skips drawing a surface
    /// whose widget has opacity 0, and it would keep showing its last frame.
    ///
    /// A popup made or shown while it flies (a touch caret from a tap on the way, a
    /// popover popped up) is caught as it is mapped, before its first frame: see
    /// [`watch_popups`].
    fn hide_popups(&self) {
        let imp = self.imp();
        // (Unmapped, its popups are too: `map` turns them see-through if it is still
        // hidden then.)
        if imp.stand_in.borrow().is_some() || !imp.popups.borrow().is_empty() || !self.is_mapped() {
            return;
        }
        watch_popups();
        fn walk(widget: &gtk::Widget, found: &mut Vec<(glib::WeakRef<gtk::Widget>, f64)>) {
            let mut child = widget.first_child();
            while let Some(c) = child {
                if c.is::<gtk::Native>() {
                    // (What is inside it is on its surface: hidden with it.)
                    let opacity = c.opacity();
                    if opacity > POPUP_OPACITY + 0.5 / 255.0 {
                        c.set_opacity(POPUP_OPACITY);
                        found.push((c.downgrade(), opacity));
                    }
                } else {
                    walk(&c, found);
                }
                child = c.next_sibling();
            }
        }
        let mut found = Vec::new();
        walk(self.upcast_ref(), &mut found);
        imp.popups.replace(found);
    }

    /// A popup inside it was mapped while it draws nothing in place: see-through too.
    fn hide_popup(&self, popup: &gtk::Widget) {
        let imp = self.imp();
        let opacity = popup.opacity();
        if opacity > POPUP_OPACITY + 0.5 / 255.0 && !imp.popups.borrow().iter().any(|(p, _)| p.upgrade().as_ref() == Some(popup)) {
            popup.set_opacity(POPUP_OPACITY);
            imp.popups.borrow_mut().push((popup.downgrade(), opacity));
        }
    }

    /// Its popups as they were (those whose opacity nothing else changed meanwhile). One
    /// that is also inside another element that still draws nothing in place (one it is
    /// nested in, or nested in it) stays see-through until that one lands.
    fn show_popups(&self) {
        for (popup, opacity) in self.imp().popups.take() {
            let Some(popup) = popup.upgrade() else { continue };
            if (popup.opacity() - POPUP_OPACITY).abs() >= 0.5 / 255.0 {
                continue;
            }
            match hidden_element_around(&popup, Some(self)) {
                Some(other) => other.imp().popups.borrow_mut().push((popup.downgrade(), opacity)),
                None => popup.set_opacity(opacity),
            }
        }
    }

    /// The popups turned see-through while it draws nothing in place (for the tests).
    #[doc(hidden)]
    pub fn hidden_popups(&self) -> Vec<gtk::Widget> {
        self.imp().popups.borrow().iter().filter_map(|(p, _)| p.upgrade()).collect()
    }

    /// The widget in the tree it is: itself, or the widget it stands in for a box of
    /// (`None` once that is gone).
    pub(crate) fn tree_widget(&self) -> Option<gtk::Widget> {
        match self.imp().stand_in.borrow().as_ref() {
            Some(stand_in) => stand_in.widget.upgrade(),
            None => Some(self.clone().upcast()),
        }
    }

    /// Whether it is on the screen: mapped (or the widget it stands in for a box of is).
    pub(crate) fn is_there(&self) -> bool {
        self.tree_widget().is_some_and(|w| w.is_mapped())
    }

    /// Whether it is in `widget` (or is it).
    pub(crate) fn is_under(&self, widget: &impl IsA<gtk::Widget>) -> bool {
        self.tree_widget().is_some_and(|w| &w == widget.as_ref() || w.is_ancestor(widget))
    }

    /// The nearest widget of type `of` it is in (itself included).
    pub(crate) fn ancestor_of(&self, of: glib::Type) -> Option<gtk::Widget> {
        self.tree_widget()?.ancestor(of)
    }

    /// Whether it can be measured: mapped and laid out with a size. (Bounds of a widget
    /// that isn't allocated yet are silently 0×0 or where it was before.)
    pub(crate) fn is_placed(&self) -> bool {
        if let Some(stand_in) = self.imp().stand_in.borrow().as_ref() {
            return stand_in.rect.w > 0.0 && stand_in.rect.h > 0.0 && stand_in.widget.upgrade().is_some_and(|w| w.is_mapped() && w.width() > 0 && w.height() > 0);
        }
        self.is_mapped() && self.width() > 0 && self.height() > 0
    }

    /// Its box in `layer`'s coordinates, as it is laid out now, transforms included.
    pub(crate) fn bounds_in(&self, layer: &TransitionLayer) -> Option<Rect> {
        if !self.is_placed() {
            return None;
        }
        if let Some(stand_in) = self.imp().stand_in.borrow().as_ref() {
            let r = stand_in.rect;
            let m = stand_in.widget.upgrade()?.compute_transform(layer)?;
            let b = m.transform_bounds(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
            return Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64));
        }
        if let Some(r) = self.drawn_elsewhere(layer) {
            return Some(r);
        }
        let b = self.compute_bounds(layer)?;
        Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }

    /// How fast its box in `layer`'s coordinates moves now (px/s: x, y, width, height) as
    /// the `AnimatedContainer`s and `ListAnimator`s it is in move it (as their child or
    /// row, or deeper inside one, through any number of them), and the frame clock's
    /// time that is as of (µs). `None` when none of them moves it.
    pub(crate) fn motion_in(&self, layer: &TransitionLayer) -> Option<([f64; 4], i64)> {
        let moving = self.moving_levels(layer)?;
        let (a, b) = (moving.chain(layer, false)?, moving.chain(layer, true)?);
        let v = [(b.x - a.x) / AHEAD, (b.y - a.y) / AHEAD, (b.w - a.w) / AHEAD, (b.h - a.h) / AHEAD];
        Some((v, moving.since))
    }

    /// Its box in `layer`'s coordinates where it is drawn now, when that isn't where it
    /// is laid out: in the row of a `ListAnimator` that is flying in (laid out out of
    /// sight, drawn in flight). `None` otherwise.
    fn drawn_elsewhere(&self, layer: &TransitionLayer) -> Option<Rect> {
        let moving = self.moving_levels(layer)?;
        if !moving.levels.iter().any(|l| l.drawn_apart) {
            return None;
        }
        moving.chain(layer, false)
    }

    /// The moving items and rows it is in, the innermost first: each with its container
    /// or list view and where that draws it now and a moment later. `None` when nothing
    /// moves it.
    fn moving_levels(&self, layer: &TransitionLayer) -> Option<Moving> {
        if !self.is_placed() {
            return None;
        }
        let (widget, r) = match self.imp().stand_in.borrow().as_ref() {
            Some(stand_in) => (stand_in.widget.upgrade()?, stand_in.rect),
            None => (self.clone().upcast::<gtk::Widget>(), Rect::new(0.0, 0.0, self.width() as f64, self.height() as f64)),
        };
        let mut levels = Vec::new();
        let mut since = 0;
        let mut w = widget.clone();
        while let Some(parent) = w.parent() {
            if let Some(container) = parent.downcast_ref::<crate::AnimatedContainer>()
                && let Some((now, later, grows, at)) = container.imp().motion_of(&w, AHEAD)
            {
                levels.push(Level { item: w.clone(), container: parent.clone(), now: now.to_matrix(), later: later.to_matrix(), grows, row: false, drawn_apart: false });
                since = since.max(at);
            } else if (parent.is::<gtk::ListView>() || parent.is::<gtk::GridView>())
                && let Some(animator) = parent.ancestor(crate::ListAnimator::static_type()).and_downcast::<crate::ListAnimator>()
                && let Some((now, later, grows, at)) = animator.imp().motion_of(&w, AHEAD)
            {
                let now = now.to_matrix();
                // (Laid out elsewhere than drawn: flying in.)
                let drawn_apart = w.compute_transform(&parent).is_some_and(|step| {
                    let (a, b) = (step.to_float(), now.to_float());
                    a.iter().zip(b.iter()).any(|(a, b)| (a - b).abs() > 0.5)
                });
                levels.push(Level { item: w.clone(), container: parent.clone(), now, later: later.to_matrix(), grows, row: true, drawn_apart });
                since = since.max(at);
            }
            if parent == *layer.upcast_ref::<gtk::Widget>() {
                break;
            }
            w = parent;
        }
        (!levels.is_empty()).then_some(Moving { widget, rect: r, levels, since })
    }

    /// Lay its content out now, at its size, if a change since the last frame queued a
    /// layout in it (a popover popped up, a label's text set) and the next frame hasn't
    /// laid it out yet: what its layout manager does in its `size_allocate`, with the
    /// sizes measured again. GTK draws nothing of a widget that waits for its
    /// allocation (and warns), so a source recorded right after such a change, in the
    /// same turn of the main loop, would fly empty. Recorded after this, it is what the
    /// next frame would draw of it at this size. Nothing is done for content that is laid
    /// out: GTK's measure and allocate keep what they have for the same size.
    pub(crate) fn lay_out_now(&self) {
        if self.imp().stand_in.borrow().is_some() || !self.is_placed() {
            return;
        }
        let Some(manager) = self.layout_manager() else { return };
        let mut child = self.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if c.should_layout() {
                // (What GTK's layout does before it allocates: a widget is measured
                // before it is given a size.)
                c.measure(gtk::Orientation::Horizontal, -1);
                c.measure(gtk::Orientation::Vertical, self.width());
            }
        }
        manager.allocate(self, self.width(), self.height(), self.baseline());
    }

    /// Its content's drawing as of now (its coordinates) and the size it is laid out at.
    /// GTK keeps a widget's render node until the widget draws again, so this costs
    /// next to nothing while the content doesn't change. (One that stands in for a box:
    /// the drawing it was given, if any.)
    pub(crate) fn record(&self) -> Option<Content> {
        if !self.is_placed() {
            return None;
        }
        if let Some(stand_in) = self.imp().stand_in.borrow().as_ref() {
            return stand_in.drawing.clone().map(|node| Content::of_node(node, (stand_in.rect.w, stand_in.rect.h)));
        }
        let child = self.imp().child.borrow().clone()?;
        let snapshot = gtk::Snapshot::new();
        self.snapshot_child(&child, &snapshot);
        Some(Content::of_node(snapshot.to_node()?, (self.width() as f64, self.height() as f64)))
    }

    /// Its content's drawing as [`record`](Self::record) has it, but with nothing drawn
    /// where `parts` (elements in it) are: what it looks like with its parts in flight.
    /// The parts draw as before afterwards. (`None` for one that stands in for a box.)
    pub(crate) fn record_without(&self, parts: &[SharedElement]) -> Option<Content> {
        if self.imp().stand_in.borrow().is_some() {
            return None;
        }
        // (Only the ones that draw themselves now; they are drawn again in the next frame.)
        let parts: Vec<&SharedElement> = parts.iter().filter(|p| p.imp().stand_in.borrow().is_none() && !p.imp().hidden.get()).collect();
        for part in &parts {
            part.imp().hidden.set(true);
            part.queue_draw();
        }
        let content = self.record();
        for part in &parts {
            part.imp().hidden.set(false);
            part.queue_draw();
        }
        content
    }

    /// Whether `node` (its content's drawing now) is what it was when this was last
    /// asked, a frame ago: content that is drawn again every frame isn't worth a picture.
    pub(crate) fn steady(&self, node: &gsk::RenderNode) -> bool {
        let before = self.imp().seen.replace(Some(node.clone()));
        before.is_some_and(|b| same_drawing(&b, node))
    }

    /// Whether `node` (its content's drawing) has text in it.
    pub(crate) fn has_text(&self, node: &gsk::RenderNode) -> bool {
        let known = self.imp().text.borrow().clone();
        if let Some((known, text)) = known
            && same_drawing(&known, node)
        {
            // (Compared with this one from now on, as with a picture's.)
            self.imp().text.replace(Some((node.clone(), text)));
            return text;
        }
        let text = draws_text(node, 0);
        self.imp().text.replace(Some((node.clone(), text)));
        text
    }

    /// The picture it has of its content, if that is still what `now` (its recording as
    /// of this frame) draws: the same drawing, at the same size and scale.
    pub(crate) fn warm_picture(&self, now: &Content) -> Option<Content> {
        let native = self.native()?;
        let (scale, renderer) = (native.surface()?.scale(), native.renderer());
        let imp = self.imp();
        // (One rendered by another renderer, or one that is gone: this window was
        // realized again, or the element is in another one now.)
        if imp.taken.borrow().as_ref().is_some_and(|t| t.renderer.upgrade() != renderer) {
            self.drop_picture();
            return None;
        }
        let mut taken = imp.taken.borrow_mut();
        let taken = taken.as_mut()?;
        if taken.scale != scale || taken.content.size != now.size || !same_drawing(&taken.of, &now.node) {
            return None;
        }
        // (The same drawing in other nodes, such as after the widget was styled again:
        // from now on it is compared with these, which GTK keeps until it draws anew,
        // not value by value in every frame.)
        taken.of = now.node.clone();
        Some(taken.content.clone())
    }

    /// Take a picture of its content as it is laid out and drawn now (`now` is its
    /// recording as of this frame) and keep it; `None` when it can't be rendered or is
    /// too large to be worth one.
    pub(crate) fn take_picture(&self, now: &Content) -> Option<Content> {
        if !self.is_placed() {
            return None;
        }
        let child = self.imp().child.borrow().clone()?;
        let scale = self.native()?.surface()?.scale();
        let size = (self.width() as f64, self.height() as f64);
        if size.0 * scale > PICTURE_MAX || size.1 * scale > PICTURE_MAX {
            return None;
        }
        let picture = crate::picture::take(self.upcast_ref(), &child, None, 1.0, Some(picture_seen(size)))?;
        let bytes = picture.bytes;
        let content = Content::of_picture(picture, size).with_text_of(now);
        let renderer = self.native()?.renderer().map_or_else(glib::WeakRef::new, |r| r.downgrade());
        self.imp().taken.replace(Some(Taken { of: now.node.clone(), content: content.clone(), scale, renderer, bytes }));
        Some(content)
    }

    /// Forget the picture of its content.
    pub(crate) fn drop_picture(&self) {
        self.imp().taken.take();
        self.imp().seen.take();
    }

    /// How much memory its picture takes (0 without one).
    pub(crate) fn picture_bytes(&self) -> usize {
        self.imp().taken.borrow().as_ref().map_or(0, |t| t.content.raster.as_ref().map_or(t.bytes, |r| r.bytes()))
    }

    /// Whether the layer keeps a picture of its content (for tests and the demos'
    /// checks).
    #[doc(hidden)]
    pub fn has_picture(&self) -> bool {
        self.imp().taken.borrow().is_some()
    }
}

/// A drawing of an element's content: a render node (its recording, or a picture of it)
/// and the size its widget was laid out at.
#[derive(Clone)]
pub(crate) struct Content {
    pub(crate) node: gsk::RenderNode,
    pub(crate) size: (f64, f64),
    /// A picture's pixels with the Cairo renderer (see [`Raster`](crate::picture::Raster)).
    pub(crate) raster: Option<std::rc::Rc<crate::picture::Raster>>,
    /// Where it is opaque (its coordinates), as far as GSK can tell (see
    /// [`crate::occlusion`]).
    pub(crate) opaque: Option<graphene::Rect>,
    /// Its glyphs, if it draws text and nothing else (see [`Glyphs::of`]): worked out
    /// when first asked; a picture's are its recording's.
    text: std::rc::Rc<std::cell::OnceCell<Option<Glyphs>>>,
}

impl Content {
    /// A drawing of content laid out at `size`.
    pub(crate) fn of_node(node: gsk::RenderNode, size: (f64, f64)) -> Content {
        let opaque = crate::occlusion::opaque_rect(&node);
        Content { node, size, raster: None, opaque, text: Default::default() }
    }

    /// A picture of content laid out at `size`.
    pub(crate) fn of_picture(picture: crate::picture::Picture, size: (f64, f64)) -> Content {
        let snapshot = gtk::Snapshot::new();
        picture.snapshot(&snapshot);
        let node = snapshot.to_node().unwrap_or_else(|| gsk::ContainerNode::new(&[]).upcast());
        Content { node, size, raster: picture.raster, opaque: picture.opaque, text: Default::default() }
    }

    /// The same picture, with the glyphs of `recording` (what it is a picture of).
    pub(crate) fn with_text_of(self, recording: &Content) -> Content {
        let _ = self.text.set(recording.text());
        self
    }

    /// Its glyphs, if it draws text and nothing else.
    pub(crate) fn text(&self) -> Option<Glyphs> {
        *self.text.get_or_init(|| Glyphs::of(&self.node))
    }
}

/// The glyphs a drawing draws, when text is all it draws (a label: no background, no
/// border, no icon): where their ink is (the drawing's coordinates, exact, from the
/// glyphs and their font), and how many there are in how many runs. A shared element
/// that is such text at both ends flies by its glyphs rather than by its box: a label's
/// box is rarely its text (a minimum width, the row's height, its alignment in a wider
/// box), and the ratio of two boxes is not the ratio of two font sizes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Glyphs {
    pub(crate) ink: Rect,
    pub(crate) glyphs: u32,
    pub(crate) runs: u32,
}

impl Glyphs {
    /// The glyphs `node` draws, if it draws text and nothing else (through the nodes
    /// that only group, place, scale, clip or fade; not rotated, not too many runs).
    pub(crate) fn of(node: &gsk::RenderNode) -> Option<Glyphs> {
        let mut found: Option<Glyphs> = None;
        glyphs_in(node, (1.0, 1.0, 0.0, 0.0), 0, &mut found)?;
        found
    }

    /// Whether `other` is the same text laid out alike (the same glyphs in as many
    /// lines, in about the same proportions), only at another size or weight.
    pub(crate) fn alike(&self, other: &Glyphs) -> bool {
        let aspect = |g: &Glyphs| g.ink.w / g.ink.h;
        let ratio = aspect(self) / aspect(other);
        self.glyphs == other.glyphs && self.runs == other.runs && self.ink.w > 0.0 && self.ink.h > 0.0 && other.ink.w > 0.0 && other.ink.h > 0.0 && (0.67..1.5).contains(&ratio)
    }
}

/// Add the glyphs under `node`, drawn scaled by `at.0, at.1` and moved by `at.2, at.3`,
/// to `found`. `None` when it draws anything but text.
fn glyphs_in(node: &gsk::RenderNode, at: (f64, f64, f64, f64), depth: u32, found: &mut Option<Glyphs>) -> Option<()> {
    use gsk::RenderNodeType as T;
    if depth > 64 {
        return None;
    }
    let down = |child: gsk::RenderNode, at, found: &mut Option<Glyphs>| glyphs_in(&child, at, depth + 1, found);
    match node.node_type() {
        T::TextNode => {
            let text = node.downcast_ref::<gsk::TextNode>().expect("a text node");
            let infos = text.glyphs();
            let mut glyphs = gtk::pango::GlyphString::new();
            glyphs.set_size(infos.len() as i32);
            glyphs.glyph_info_mut().clone_from_slice(&infos);
            let (ink, _) = glyphs.extents(&text.font());
            let unit = gtk::pango::SCALE as f64;
            let o = text.offset();
            let (sx, sy, dx, dy) = at;
            let r = Rect::new(dx + (o.x() as f64 + ink.x() as f64 / unit) * sx, dy + (o.y() as f64 + ink.y() as f64 / unit) * sy, ink.width() as f64 / unit * sx, ink.height() as f64 / unit * sy);
            let r = Rect::new(r.x.min(r.x + r.w), r.y.min(r.y + r.h), r.w.abs(), r.h.abs());
            if r.w <= 0.0 || r.h <= 0.0 {
                return Some(());
            }
            *found = Some(match found.take() {
                None => Glyphs { ink: r, glyphs: infos.len() as u32, runs: 1 },
                Some(g) => {
                    if g.runs >= 32 {
                        return None;
                    }
                    let (x0, y0) = (g.ink.x.min(r.x), g.ink.y.min(r.y));
                    let (x1, y1) = ((g.ink.x + g.ink.w).max(r.x + r.w), (g.ink.y + g.ink.h).max(r.y + r.h));
                    Glyphs { ink: Rect::new(x0, y0, x1 - x0, y1 - y0), glyphs: g.glyphs + infos.len() as u32, runs: g.runs + 1 }
                }
            });
            Some(())
        }
        T::ContainerNode => {
            let container = node.downcast_ref::<gsk::ContainerNode>().expect("a container node");
            (0..container.n_children()).try_for_each(|n| down(container.child(n), at, found))
        }
        T::TransformNode => {
            let t = node.downcast_ref::<gsk::TransformNode>().expect("a transform node");
            use gsk::TransformCategory as C;
            if !matches!(t.transform().category(), C::_2dAffine | C::_2dTranslate | C::Identity) {
                return None;
            }
            let (xx, yx, xy, yy, x0, y0) = t.transform().to_2d();
            if yx != 0.0 || xy != 0.0 {
                return None;
            }
            let (sx, sy, dx, dy) = at;
            down(t.child(), (sx * xx as f64, sy * yy as f64, dx + sx * x0 as f64, dy + sy * y0 as f64), found)
        }
        T::OpacityNode => down(node.downcast_ref::<gsk::OpacityNode>().expect("an opacity node").child(), at, found),
        T::ClipNode => down(node.downcast_ref::<gsk::ClipNode>().expect("a clip node").child(), at, found),
        T::RoundedClipNode => down(node.downcast_ref::<gsk::RoundedClipNode>().expect("a rounded clip node").child(), at, found),
        T::ColorMatrixNode => down(node.downcast_ref::<gsk::ColorMatrixNode>().expect("a colour matrix node").child(), at, found),
        T::DebugNode => down(node.downcast_ref::<gsk::DebugNode>().expect("a debug node").child(), at, found),
        _ => None,
    }
}

/// The largest side a picture may have (device pixels): larger content flies live.
pub(crate) const PICTURE_MAX: f64 = 4096.0;

/// What a picture of content of `size` shows: a little more than the widget's box (a
/// shadow), never a drawing that sticks out far.
pub(crate) fn picture_seen(size: (f64, f64)) -> graphene::Rect {
    graphene::Rect::new(-32.0, -32.0, size.0 as f32 + 64.0, size.1 as f32 + 64.0)
}

/// A picture of an element's content.
pub(crate) struct Taken {
    /// The drawing it is a picture of.
    of: gsk::RenderNode,
    /// The picture, as a drawing in the element's coordinates.
    content: Content,
    /// The surface scale it was rendered for.
    scale: f64,
    /// The renderer that rendered it.
    renderer: glib::WeakRef<gsk::Renderer>,
    bytes: usize,
}

/// What a [`SharedElement`] stands in for when it isn't a widget in the tree: a box of
/// another widget, and that box's drawing.
pub(crate) struct StandIn {
    pub(crate) layer: glib::WeakRef<TransitionLayer>,
    pub(crate) widget: glib::WeakRef<gtk::Widget>,
    /// In `widget`'s coordinates.
    pub(crate) rect: Rect,
    /// In the box's coordinates (its top left corner at 0, 0).
    pub(crate) drawing: Option<gsk::RenderNode>,
    /// What assistive technology sees of it.
    pub(crate) accessible: crate::bounds_a11y::BoundsAccessible,
}

/// A box of a widget that draws itself (an item on a canvas, a bar of a chart) as one end
/// of a key: what [`TransitionLayer::register_bounds`] gives. It is an end like a
/// [`SharedElement`]: it flies to an element with the same key (or one flies to it) in a
/// transition the app begins and on a navigation view the layer follows, it is measured
/// in every frame (where the widget is now, its page's slide and its scrolled window
/// included), and it is the target of a `Resolve` like any other.
///
/// While it is part of a flight that draws it elsewhere, the layer emits
/// [`element-hidden`](TransitionLayer::connect_element_hidden) with `true`: the widget
/// leaves the item out of its drawing until the signal comes again with `false` (when it
/// has landed). The layer draws the box's `drawing` (a render node in the box's
/// coordinates, its top left corner at 0, 0) in flight; without one the box is a place,
/// and the other end's content flies into it.
///
/// Its look (`mode`, `radius`, the container transform, `resize` and the rest) is set on
/// [`element`](Self::element), as on any element. Dropping the handle takes the box away.
///
/// **Accessibility.** A box isn't a widget, so it has an accessible object of its own
/// ([`accessible`](Self::accessible)): a child of the widget for assistive technology,
/// with its box as its bounds and a [role](Self::set_accessible_role) (a button unless
/// the app says otherwise). Give it a label with GTK's accessible API, as for a widget:
///
/// ```no_run
/// # fn f(shape: &gtk_smth::SharedBounds) {
/// use gtk::prelude::*;
/// shape.accessible().update_property(&[gtk::accessible::Property::Label("Shape 7")]);
/// # }
/// ```
///
/// While the widget has the keyboard focus, its [current](Self::set_current) box has it
/// for assistive technology: what a screen reader announces when the focus comes back to
/// the canvas from the page a box opened, as it announces the row a page opened from.
/// A box that a flight starts from or goes to becomes the current one by itself; an app
/// that moves the keyboard over its items (or opens one without a flight: reduced
/// motion, animations off) says which one with `set_current`. For this the widget gets
/// a child of the library's, which is never shown, laid out or drawn (it is the boxes'
/// parent in the accessibility tree, in the order they were registered); it is there
/// from the widget's first box to its last. Give the canvas a role that can have a
/// name, if it has one: a `GtkDrawingArea`'s is generic, which assistive technology
/// isn't told the name of (`accessible-role` `Group` when it is built, as in the
/// `springs` demo). The focus is announced with GTK 4.18 or later; with an older GTK
/// the boxes are there with their roles, names and bounds.
#[must_use = "dropping it takes the box away"]
pub struct SharedBounds {
    element: SharedElement,
    /// The key it was registered with.
    key: SharedKey,
}

impl std::fmt::Debug for SharedBounds {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let imp = self.element.imp();
        let stand_in = imp.stand_in.borrow();
        f.debug_struct("SharedBounds").field("key", &self.element.shared_key()).field("rect", &stand_in.as_ref().map(|s| s.rect)).finish()
    }
}

impl SharedBounds {
    pub(crate) fn new(layer: &TransitionLayer, key: SharedKey, widget: &gtk::Widget, rect: Rect, drawing: Option<&gsk::RenderNode>) -> Self {
        let element = SharedElement::unkeyed();
        // (Its drawing is the app's own picture of it: nothing to take one of.)
        element.set_picture(SharedPicture::Never);
        let accessible = crate::bounds_a11y::BoundsAccessible::new(widget, rect);
        #[cfg(feature = "introspect")]
        accessible.imp().element.set(Some(&element));
        element.imp().stand_in.replace(Some(StandIn { layer: layer.downgrade(), widget: widget.downgrade(), rect, drawing: drawing.cloned(), accessible }));
        element.set_shared_key(Some(key.clone()));
        SharedBounds { element, key }
    }

    /// Its key: its element's, or the one it was registered with if the element's was
    /// taken away (`element().set_shared_key(None)`).
    pub fn key(&self) -> SharedKey {
        self.element.shared_key().unwrap_or_else(|| self.key.clone())
    }

    /// Where it is now (in the widget's coordinates) and what it looks like: call it
    /// whenever the item moves or changes on the canvas. A flight to or from it follows.
    pub fn update(&self, rect: Rect, drawing: Option<&gsk::RenderNode>) {
        if let Some(stand_in) = self.element.imp().stand_in.borrow_mut().as_mut() {
            stand_in.rect = rect;
            stand_in.drawing = drawing.cloned();
            stand_in.accessible.set_rect(rect);
        }
        // (A flight to or from it is drawn by the layer: it draws again. Otherwise the
        // canvas draws the box itself.)
        if self.element.is_in_flight()
            && let Some(layer) = self.element.imp().layer.upgrade()
        {
            layer.queue_draw();
        }
    }

    /// Its box (in the widget's coordinates).
    pub fn rect(&self) -> Rect {
        self.element.imp().stand_in.borrow().as_ref().map_or_else(Rect::default, |s| s.rect)
    }

    /// Whether the layer draws it elsewhere now: the widget leaves it out of its drawing
    /// (what [`element-hidden`](TransitionLayer::connect_element_hidden) said last).
    pub fn is_hidden(&self) -> bool {
        self.element.is_hidden_in_place() || self.element.is_gap()
    }

    /// The element that stands in for the box, to set its look: `mode` (a box that opens
    /// into a page as a container transform: [`SharedMode::Bounds`]), `radius`, the
    /// container transform, `resize`, `postponed`, `keep-source-visible`, `leave-gap`. It isn't in the
    /// widget tree: don't give it a child or put it in a container.
    pub fn element(&self) -> &SharedElement {
        &self.element
    }

    fn with_accessible<T>(&self, f: impl FnOnce(&crate::bounds_a11y::BoundsAccessible) -> T) -> T {
        f(&self.element.imp().stand_in.borrow().as_ref().expect("a box stands in for its box").accessible)
    }

    /// Its accessible object: give it a label (and anything else assistive technology
    /// should know) with GTK's accessible API (`update_property`, `update_state`,
    /// `update_relation`), as for a widget. A child of the widget in the accessibility
    /// tree, with the box as its bounds.
    pub fn accessible(&self) -> gtk::Accessible {
        self.with_accessible(|a| a.clone().upcast())
    }

    /// Its accessible role: [`gtk::AccessibleRole::Button`] unless set (a box that opens
    /// into a page when it is activated). Set it before giving the box a label: GTK
    /// fixes the role of an accessible object once it is on the bus, so a new role makes
    /// a new one, and what was set on the old one is to be set again.
    pub fn set_accessible_role(&self, role: gtk::AccessibleRole) {
        self.with_accessible(|a| a.set_role(role));
    }

    /// See [`set_accessible_role`](Self::set_accessible_role).
    pub fn accessible_role(&self) -> gtk::AccessibleRole {
        self.with_accessible(|a| a.role())
    }

    /// Whether it is the widget's current box: the one that has the keyboard focus for
    /// assistive technology while the widget has it (one box of a widget at a time; the
    /// others stop being current). A box a flight starts from or goes to becomes current
    /// by itself.
    pub fn set_current(&self, current: bool) {
        self.with_accessible(|a| a.set_current(current));
    }

    /// See [`set_current`](Self::set_current).
    pub fn is_current(&self) -> bool {
        self.with_accessible(|a| a.is_current())
    }
}

impl Drop for SharedBounds {
    fn drop(&mut self) {
        self.element.imp().unregister();
        if let Some(stand_in) = self.element.imp().stand_in.take() {
            stand_in.accessible.remove();
        }
    }
}

/// Whether two recordings of a widget draw the same thing. GTK keeps a widget's render
/// node until the widget (or anything in it) is drawn again, so the same node is the same
/// drawing. A recording isn't always that node itself: a widget at an offset in its
/// parent is recorded as a transform node around it, made anew every time, and a widget
/// whose node is a container is recorded as a new container of the same children (a
/// snapshot takes a container node apart when it is appended). And a widget that was
/// unmapped, or styled again (a state that doesn't change its look), draws anew: new
/// nodes with the same values (see [`same_drawing_in`]).
fn same_drawing(a: &gsk::RenderNode, b: &gsk::RenderNode) -> bool {
    same_drawing_in(a, b, 0)
}

/// Whether two rectangles are the same.
fn same_rect(a: &graphene::Rect, b: &graphene::Rect) -> bool {
    (a.x(), a.y(), a.width(), a.height()) == (b.x(), b.y(), b.width(), b.height())
}

/// Whether two rounded rectangles are the same.
fn same_rounded(a: &gsk::RoundedRect, b: &gsk::RoundedRect) -> bool {
    same_rect(a.bounds(), b.bounds()) && a.corner().iter().zip(b.corner()).all(|(a, b)| (a.width(), a.height()) == (b.width(), b.height()))
}

/// [`same_drawing`], `depth` nodes down. Two nodes draw the same if they are one node,
/// or of the same kind with the same values and children that draw the same. Only the
/// kinds widgets are made of are compared by value; any other kind is the same only as
/// the same node (another picture is taken then, never a wrong one kept).
fn same_drawing_in(a: &gsk::RenderNode, b: &gsk::RenderNode, depth: u32) -> bool {
    use gsk::RenderNodeType as T;
    if a.as_ptr() == b.as_ptr() {
        return true;
    }
    if depth > 64 || a.node_type() != b.node_type() || !same_rect(&a.bounds(), &b.bounds()) {
        return false;
    }
    let same = |x: gsk::RenderNode, y: gsk::RenderNode| same_drawing_in(&x, &y, depth + 1);
    macro_rules! both {
        ($t:ty) => {
            (a.downcast_ref::<$t>().expect("its kind"), b.downcast_ref::<$t>().expect("its kind"))
        };
    }
    match a.node_type() {
        T::ContainerNode => {
            let (a, b) = both!(gsk::ContainerNode);
            a.n_children() == b.n_children() && (0..a.n_children()).all(|n| same(a.child(n), b.child(n)))
        }
        T::TransformNode => {
            let (a, b) = both!(gsk::TransformNode);
            a.transform() == b.transform() && same(a.child(), b.child())
        }
        T::ClipNode => {
            let (a, b) = both!(gsk::ClipNode);
            same_rect(&a.clip(), &b.clip()) && same(a.child(), b.child())
        }
        T::RoundedClipNode => {
            let (a, b) = both!(gsk::RoundedClipNode);
            same_rounded(&a.clip(), &b.clip()) && same(a.child(), b.child())
        }
        T::OpacityNode => {
            let (a, b) = both!(gsk::OpacityNode);
            a.opacity() == b.opacity() && same(a.child(), b.child())
        }
        T::DebugNode => {
            let (a, b) = both!(gsk::DebugNode);
            same(a.child(), b.child())
        }
        T::ShadowNode => {
            let (a, b) = both!(gsk::ShadowNode);
            a.n_shadows() == b.n_shadows()
                && (0..a.n_shadows()).all(|n| {
                    let (x, y) = (a.shadow(n), b.shadow(n));
                    x.color() == y.color() && (x.dx(), x.dy(), x.radius()) == (y.dx(), y.dy(), y.radius())
                })
                && same(a.child(), b.child())
        }
        T::MaskNode => {
            let (a, b) = both!(gsk::MaskNode);
            a.mask_mode() == b.mask_mode() && same(a.source(), b.source()) && same(a.mask(), b.mask())
        }
        T::ColorNode => {
            let (a, b) = both!(gsk::ColorNode);
            a.color() == b.color()
        }
        T::BorderNode => {
            let (a, b) = both!(gsk::BorderNode);
            same_rounded(&a.outline(), &b.outline()) && a.widths() == b.widths() && a.colors() == b.colors()
        }
        T::OutsetShadowNode => {
            let (a, b) = both!(gsk::OutsetShadowNode);
            same_rounded(&a.outline(), &b.outline()) && a.color() == b.color() && (a.dx(), a.dy(), a.spread(), a.blur_radius()) == (b.dx(), b.dy(), b.spread(), b.blur_radius())
        }
        T::InsetShadowNode => {
            let (a, b) = both!(gsk::InsetShadowNode);
            same_rounded(&a.outline(), &b.outline()) && a.color() == b.color() && (a.dx(), a.dy(), a.spread(), a.blur_radius()) == (b.dx(), b.dy(), b.spread(), b.blur_radius())
        }
        T::TextureNode => {
            let (a, b) = both!(gsk::TextureNode);
            a.texture() == b.texture()
        }
        T::TextureScaleNode => {
            let (a, b) = both!(gsk::TextureScaleNode);
            a.texture() == b.texture() && a.filter() == b.filter()
        }
        T::ColorMatrixNode => {
            let (a, b) = both!(gsk::ColorMatrixNode);
            a.color_matrix().to_float() == b.color_matrix().to_float() && a.color_offset().to_float() == b.color_offset().to_float() && same(a.child(), b.child())
        }
        T::TextNode => {
            let (a, b) = both!(gsk::TextNode);
            let (p, q) = (a.offset(), b.offset());
            // (A font is one object for one font, size and options.)
            a.font() == b.font()
                && a.color() == b.color()
                && (p.x(), p.y()) == (q.x(), q.y())
                && a.has_color_glyphs() == b.has_color_glyphs()
                && {
                    let (x, y) = (a.glyphs(), b.glyphs());
                    x.len() == y.len()
                        && x.iter().zip(&y).all(|(g, h)| {
                            let (u, v) = (g.geometry(), h.geometry());
                            g.glyph() == h.glyph() && (u.width(), u.x_offset(), u.y_offset()) == (v.width(), v.x_offset(), v.y_offset())
                        })
                }
        }
        _ => false,
    }
}

/// Whether `node` draws text anywhere in it (through the nodes widgets are made of).
pub(crate) fn draws_text(node: &gsk::RenderNode, depth: u32) -> bool {
    use gsk::RenderNodeType as T;
    if depth > 64 {
        return false;
    }
    let down = |child: gsk::RenderNode| draws_text(&child, depth + 1);
    match node.node_type() {
        T::TextNode => true,
        T::ContainerNode => {
            let container = node.downcast_ref::<gsk::ContainerNode>().expect("a container node");
            (0..container.n_children()).any(|n| down(container.child(n)))
        }
        T::TransformNode => down(node.downcast_ref::<gsk::TransformNode>().expect("a transform node").child()),
        T::OpacityNode => down(node.downcast_ref::<gsk::OpacityNode>().expect("an opacity node").child()),
        T::ClipNode => down(node.downcast_ref::<gsk::ClipNode>().expect("a clip node").child()),
        T::RoundedClipNode => down(node.downcast_ref::<gsk::RoundedClipNode>().expect("a rounded clip node").child()),
        T::ShadowNode => down(node.downcast_ref::<gsk::ShadowNode>().expect("a shadow node").child()),
        T::ColorMatrixNode => down(node.downcast_ref::<gsk::ColorMatrixNode>().expect("a colour matrix node").child()),
        T::DebugNode => down(node.downcast_ref::<gsk::DebugNode>().expect("a debug node").child()),
        T::BlurNode => down(node.downcast_ref::<gsk::BlurNode>().expect("a blur node").child()),
        T::RepeatNode => down(node.downcast_ref::<gsk::RepeatNode>().expect("a repeat node").child()),
        T::MaskNode => {
            let mask = node.downcast_ref::<gsk::MaskNode>().expect("a mask node");
            down(mask.source()) || down(mask.mask())
        }
        T::CrossFadeNode => {
            let fade = node.downcast_ref::<gsk::CrossFadeNode>().expect("a cross-fade node");
            down(fade.start_child()) || down(fade.end_child())
        }
        T::BlendNode => {
            let blend = node.downcast_ref::<gsk::BlendNode>().expect("a blend node");
            down(blend.bottom_child()) || down(blend.top_child())
        }
        _ => false,
    }
}

/// How far ahead its speed is measured, on the containers' and lists' clocks: a
/// millisecond on their springs and curves.
const AHEAD: f64 = 1e-3;

/// One moving level an element is in: an `AnimatedContainer`'s item or a `ListAnimator`'s
/// row, where its container (or list view) draws it now and `AHEAD` later (transforms from
/// the item to the container), and how much the size it is laid out at grows meanwhile.
struct Level {
    item: gtk::Widget,
    container: gtk::Widget,
    now: graphene::Matrix,
    later: graphene::Matrix,
    grows: (f64, f64),
    /// A list row: its transforms are where it is drawn, whole (a container's item may
    /// have offsets of its own inside its allocation, kept).
    row: bool,
    /// A row laid out elsewhere than it is drawn (flying in).
    drawn_apart: bool,
}

/// The moving levels an element (or the widget it stands in for, at `rect` in it) is in,
/// the innermost first, and the latest frame time of their clocks (µs).
struct Moving {
    widget: gtk::Widget,
    rect: Rect,
    levels: Vec<Level>,
    since: i64,
}

impl Moving {
    /// Its box in `layer`'s coordinates through every level, now or `AHEAD` later: each
    /// level's step from its item to its container swapped for where the container draws
    /// it then (for a container's item, the container's part of the step; the rest is
    /// the item's own offsets inside its allocation). An item laid out at the size of its
    /// box (the reflowing size modes) is larger or smaller a moment later: what is in it
    /// is taken to grow with it, as the child that fills it does.
    fn chain(&self, layer: &TransitionLayer, later: bool) -> Option<Rect> {
        let mut m = graphene::Matrix::new_identity();
        let mut from = self.widget.clone();
        for level in &self.levels {
            m = m.multiply(&from.compute_transform(&level.item)?);
            if later {
                m = m.multiply(&graphene::Matrix::new_scale(level.grows.0 as f32, level.grows.1 as f32, 1.0));
            }
            let then = if later { &level.later } else { &level.now };
            if level.row {
                m = m.multiply(then);
            } else {
                let step = level.item.compute_transform(&level.container)?;
                m = m.multiply(&step.multiply(&level.now.inverse()?).multiply(then));
            }
            from = level.container.clone();
        }
        m = m.multiply(&from.compute_transform(layer)?);
        let r = self.rect;
        let b = m.transform_bounds(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
        Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }
}

/// The innermost element around `widget` (not `except`) that draws nothing in place and
/// turns its popups see-through.
fn hidden_element_around(widget: &gtk::Widget, except: Option<&SharedElement>) -> Option<SharedElement> {
    let mut parent = widget.parent();
    while let Some(p) = parent {
        if let Some(element) = p.downcast_ref::<SharedElement>()
            && Some(element) != except
            && element.imp().hidden.get()
            && element.imp().stand_in.borrow().is_none()
            && element.is_mapped()
        {
            return Some(element.clone());
        }
        parent = p.parent();
    }
    None
}

/// Watch every widget being mapped, from the first flight on: a popup (a `GtkNative`
/// with a parent) mapped inside an element that draws nothing in place turns
/// see-through before its first frame. Popups are made and shown at any time (a touch
/// caret when the text is tapped, a popover when it pops up), and nothing tells the
/// element; walking its widgets in every frame of a flight costs about 1 ms for a page
/// of 2400 widgets. The hook costs a type check per widget mapped.
fn watch_popups() {
    thread_local! {
        static WATCHING: Cell<bool> = const { Cell::new(false) };
    }
    if WATCHING.replace(true) {
        return;
    }
    unsafe extern "C" fn mapped(
        _hint: *mut glib::gobject_ffi::GSignalInvocationHint,
        n_values: std::ffi::c_uint,
        values: *const glib::gobject_ffi::GValue,
        _data: glib::ffi::gpointer,
    ) -> glib::ffi::gboolean {
        if n_values >= 1 {
            // SAFETY: the first value of a signal's emission is its instance; `map` is a
            // `GtkWidget` signal, so it holds a widget.
            let value = unsafe { &*(values as *const glib::Value) };
            if let Ok(widget) = value.get::<gtk::Widget>()
                && widget.is::<gtk::Native>()
                && let Some(element) = hidden_element_around(&widget, None)
            {
                element.hide_popup(&widget);
            }
        }
        glib::ffi::GTRUE
    }
    let signal = glib::subclass::signal::SignalId::lookup("map", gtk::Widget::static_type()).expect("GtkWidget::map");
    // SAFETY: a hook on a signal that exists, without data; it stays for the process.
    unsafe {
        glib::gobject_ffi::g_signal_add_emission_hook(glib::translate::IntoGlib::into_glib(signal), 0, Some(mapped), std::ptr::null_mut(), None);
    }
}

#[cfg(feature = "introspect")]
impl SharedElement {
    /// The canvas box's accessible object, for an element that stands in for a box of
    /// `register_bounds` (feature `introspect`).
    pub(crate) fn stand_in_accessible(&self) -> Option<crate::bounds_a11y::BoundsAccessible> {
        self.imp().stand_in.borrow().as_ref().map(|s| s.accessible.clone())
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

    #[test]
    fn drawings_compare_by_value() {
        let rect = graphene::Rect::new(0.0, 0.0, 20.0, 10.0);
        let colour = |r: f32| -> gsk::RenderNode { gsk::ColorNode::new(&gdk::RGBA::new(r, 0.5, 0.5, 1.0), &rect).upcast() };
        let shadow = |blur: f32| -> gsk::RenderNode {
            let outline = gsk::RoundedRect::from_rect(rect, 4.0);
            gsk::OutsetShadowNode::new(&outline, &gdk::RGBA::BLACK, 0.0, 2.0, 0.0, blur).upcast()
        };
        let drawing = |r: f32, blur: f32, x: f32| -> gsk::RenderNode {
            let inner: gsk::RenderNode = gsk::ContainerNode::new(&[shadow(blur), colour(r)]).upcast();
            let moved = gsk::TransformNode::new(&inner, Some(&gsk::Transform::new().translate(&graphene::Point::new(x, 0.0))));
            let clipped: gsk::RenderNode = gsk::RoundedClipNode::new(&moved, &gsk::RoundedRect::from_rect(rect, 3.0)).upcast();
            gsk::OpacityNode::new(&clipped, 0.5).upcast()
        };
        // Made twice, the same values: the same drawing.
        let a = drawing(0.2, 6.0, 1.0);
        assert!(same_drawing(&a, &a));
        assert!(same_drawing(&a, &drawing(0.2, 6.0, 1.0)));
        // Any value that draws otherwise: not.
        assert!(!same_drawing(&a, &drawing(0.3, 6.0, 1.0)), "another colour");
        assert!(!same_drawing(&a, &drawing(0.2, 5.0, 1.0)), "another blur");
        assert!(!same_drawing(&a, &drawing(0.2, 6.0, 2.0)), "moved");
        let fewer: gsk::RenderNode = gsk::ContainerNode::new(&[colour(0.2)]).upcast();
        assert!(!same_drawing(&gsk::ContainerNode::new(&[shadow(6.0), colour(0.2)]).upcast(), &fewer), "fewer children");
        // A CSS filter (a color matrix) and a scaled texture.
        let texture: gdk::Texture = gdk::MemoryTexture::new(2, 2, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from(&[255u8; 16]), 8).upcast();
        let icon = |g: f32| -> gsk::RenderNode {
            let tex = gsk::TextureNode::new(&texture, &rect);
            let m = graphene::Matrix::from_float([0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]);
            gsk::ColorMatrixNode::new(&tex, &m, &graphene::Vec4::new(0.2, g, 0.2, 0.0)).upcast()
        };
        assert!(same_drawing(&icon(0.5), &icon(0.5)));
        assert!(!same_drawing(&icon(0.5), &icon(0.6)), "another colour");
        let scaled = |f: gsk::ScalingFilter| -> gsk::RenderNode { gsk::TextureScaleNode::new(&texture, &rect, f).upcast() };
        assert!(same_drawing(&scaled(gsk::ScalingFilter::Linear), &scaled(gsk::ScalingFilter::Linear)));
        assert!(!same_drawing(&scaled(gsk::ScalingFilter::Linear), &scaled(gsk::ScalingFilter::Nearest)), "another filter");
        // A kind that isn't compared by value is the same only as itself.
        let stops = [gsk::ColorStop::new(0.0, gdk::RGBA::BLACK), gsk::ColorStop::new(1.0, gdk::RGBA::WHITE)];
        let gradient = || -> gsk::RenderNode { gsk::LinearGradientNode::new(&rect, &graphene::Point::new(0.0, 0.0), &graphene::Point::new(20.0, 0.0), &stops).upcast() };
        let g = gradient();
        assert!(same_drawing(&g, &g) && !same_drawing(&g, &gradient()));
    }

}
