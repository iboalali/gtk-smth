//! `AnimatedContainerItem`: one child slot of an `AnimatedContainer`, like `GtkFlowBoxChild` is
//! for `GtkFlowBox`.
//!
//! `AnimatedContainer` wraps every child it is given in an item (unless the child already is
//! one). The item:
//!
//! - holds the child's layout data as properties (`column-span`, `row-span`,
//!   `featured`), so they can be set from `.ui` files, bound and notified; layouts that
//!   use spans read them, others ignore them;
//! - has the accessible role its container's layout gives children (`list-item` by
//!   default) and, with list semantics, its position in the set, so screen readers
//!   announce "item 3 of 14";
//! - is focusable, so keyboard focus can rest on the item as a whole (to move it with the
//!   container's reorder shortcuts, or to activate it with Enter or Space, which emits
//!   `AnimatedContainer::child-activated`); Tab then continues into the child's widgets;
//! - takes the child's visibility: a hidden child takes no space in the layout (where
//!   `GtkFlowBox` keeps an empty cell for a hidden child, the item hides with it; its
//!   picture fades out, see `AnimatedContainer:animate-hiding`), and neither does an item
//!   the container's filter function filters out (like `GtkFlowBoxChild`, whose
//!   `child-visible` the filter sets; here a separate flag, so the app's own `visible`
//!   and the filter don't overwrite each other);
//! - carries the selection: `is_selected()`, the `:selected` CSS state and the accessible
//!   `selected` state, set by the container (see `AnimatedContainer`'s selection), like
//!   `GtkFlowBoxChild`;
//! - `changed()` re-sorts and re-filters it, like `gtk_flow_box_child_changed`.

use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, prelude::*, subclass::prelude::*};

/// The container's padding, and the items' focus ring, selection and drag shadow, at the
/// lowest priority so themes and apps can override them (`animatedcontainer { padding: 0; }`
/// takes the padding away, like on any stock widget). The colours match GTK's and
/// libadwaita's focus rings and selection; the radius matches a `.card`. An item usually
/// holds a card that covers it, so the selection is a ring around the item rather than
/// `GtkFlowBoxChild`'s background tint. While a rubber band is dragged, the ring shows what
/// letting go would select (`:active`); an item being dragged to a new place has the
/// `dragging` style class and a lifted shadow.
const CSS: &str = "
animatedcontainer {
  padding: 12px;
}
animatedcontaineritem {
  border-radius: 12px;
  outline: 0 solid transparent;
  outline-offset: 6px;
  transition: outline-color 200ms ease-out, outline-width 200ms ease-out, outline-offset 200ms ease-out;
}
animatedcontaineritem:focus-visible {
  outline-color: alpha(@accent_color, 0.5);
  outline-width: 2px;
  outline-offset: 2px;
}
animatedcontaineritem:selected {
  box-shadow: 0 0 0 3px @accent_bg_color;
}
animatedcontaineritem:selected:focus-visible {
  outline-offset: 5px;
}
animatedcontainer.rubberband-active > animatedcontaineritem:selected {
  box-shadow: none;
}
animatedcontainer.rubberband-active > animatedcontaineritem:active {
  box-shadow: 0 0 0 3px alpha(@accent_bg_color, 0.6);
}
animatedcontaineritem.dragging {
  box-shadow: 0 10px 28px rgba(0, 0, 0, 0.28);
}
animatedcontaineritem.dragging:selected {
  box-shadow: 0 0 0 3px @accent_bg_color, 0 10px 28px rgba(0, 0, 0, 0.28);
}
animatedcontainer > revealer.attention > indicator {
  min-width: 2px;
  border-radius: 2px;
  margin: 3px 6px;
  background: alpha(@accent_color, 0.5);
  color: alpha(@accent_color, 0.5);
}
";

/// High contrast (GTK 4.20 knows the media query): full accent colour, like libadwaita.
const CSS_CONTRAST: &str = "
@media (prefers-contrast: more) {
  animatedcontainer > revealer.attention > indicator {
    background: @accent_color;
    color: @accent_color;
  }
}
";

thread_local! {
    static CSS_DISPLAYS: RefCell<Vec<gdk::Display>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn ensure_css(display: &gdk::Display) {
    CSS_DISPLAYS.with_borrow_mut(|displays| {
        if displays.contains(display) {
            return;
        }
        let provider = gtk::CssProvider::new();
        if gtk::minor_version() >= 20 {
            provider.load_from_string(&format!("{CSS}{CSS_CONTRAST}"));
        } else {
            provider.load_from_string(CSS);
        }
        gtk::style_context_add_provider_for_display(display, &provider, gtk::STYLE_PROVIDER_PRIORITY_FALLBACK);
        displays.push(display.clone());
    });
}

mod imp {
    use std::sync::OnceLock;

    use glib::subclass::Signal;

    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::AnimatedContainerItem)]
    pub struct AnimatedContainerItem {
        /// The widget shown in this slot.
        #[property(get, set = Self::set_child, nullable, explicit_notify)]
        pub(super) child: RefCell<Option<gtk::Widget>>,
        /// Width in grid columns (Grid, Masonry, Featured).
        #[property(get, set = Self::set_column_span, minimum = 1, maximum = 64, default = 1, explicit_notify)]
        pub(super) column_span: Cell<u32>,
        /// Height in grid rows (Grid, Featured; taller in List and Masonry).
        #[property(get, set = Self::set_row_span, minimum = 1, maximum = 64, default = 1, explicit_notify)]
        pub(super) row_span: Cell<u32>,
        /// Shown large across the top in the Featured layout.
        #[property(get, set = Self::set_featured, explicit_notify)]
        pub(super) featured: Cell<bool>,
        /// Can be selected, like `GtkListBoxRow:selectable`: false keeps it out of the
        /// selection (clicks and the keyboard still focus and activate it).
        #[property(get, set = Self::set_selectable, default = true, explicit_notify)]
        pub(super) selectable: Cell<bool>,
        /// Wants the user's attention, like `AdwTabPage:needs-attention`: the style class
        /// `needs-attention`, and layouts may mark it (`TabStripLayout` does, also at the
        /// view's edge while it is scrolled out of sight).
        #[property(get, set = Self::set_needs_attention, explicit_notify)]
        pub(super) needs_attention: Cell<bool>,
        /// How this child's size is drawn while it moves, instead of the container's
        /// `size-mode` (setting it sets `size-mode-set`). The `scale` mode is for a child
        /// with expensive layout among cheap ones.
        #[property(get, set = Self::set_size_mode, explicit_notify, builder(crate::animated_container::SizeMode::ReflowAll))]
        pub(super) size_mode: Cell<crate::animated_container::SizeMode>,
        /// Whether `size-mode` applies (otherwise the container's does).
        #[property(get, set = Self::set_size_mode_set, explicit_notify)]
        pub(super) size_mode_set: Cell<bool>,
        /// How this child is fitted into its box in the `scale` size mode, instead of the
        /// container's `scale-fit` (setting it sets `scale-fit-set`): `cover` for a photo,
        /// `fill-width` for text.
        #[property(get, set = Self::set_scale_fit, explicit_notify, builder(crate::fit::ScaleFit::FillWidth))]
        pub(super) scale_fit: Cell<crate::fit::ScaleFit>,
        /// Whether `scale-fit` applies (otherwise the container's does).
        #[property(get, set = Self::set_scale_fit_set, explicit_notify)]
        pub(super) scale_fit_set: Cell<bool>,
        /// Drawn as a texture while it moves, instead of the container's
        /// `move-as-picture` (setting it sets `move-as-picture-set`).
        #[property(get, set = Self::set_move_as_picture, explicit_notify)]
        pub(super) move_as_picture: Cell<bool>,
        /// Whether `move-as-picture` applies (otherwise the container's does).
        #[property(get, set = Self::set_move_as_picture_set, explicit_notify)]
        pub(super) move_as_picture_set: Cell<bool>,
        /// How its old look and its new look fade into each other when its content
        /// changes while it moves, instead of the container's `content-fade` (setting it
        /// sets `content-fade-set`). See [`ContentFade`](crate::ContentFade).
        #[property(get, set = Self::set_content_fade, explicit_notify, builder(crate::content_fade::ContentFade::None))]
        pub(super) content_fade: Cell<crate::content_fade::ContentFade>,
        /// Whether `content-fade` applies (otherwise the container's does).
        #[property(get, set = Self::set_content_fade_set, explicit_notify)]
        pub(super) content_fade_set: Cell<bool>,
        /// `AnimatedContainer::crossfade_content` asked for a crossfade, not yet begun.
        pub(super) fade_requested: Cell<bool>,
        /// Selected in its container (see `AnimatedContainer`'s selection).
        pub(super) selected: Cell<bool>,
        /// Filtered out by the container's filter function.
        pub(super) filtered: Cell<bool>,
        /// Hidden by the container's layout (`AnimatedLayoutManagerImpl::hides_child`).
        pub(super) layout_hidden: Cell<bool>,
        /// The stand-in that holds the gap for a drop (`AnimatedContainer::begin_drop`):
        /// drawn nowhere and kept out of the accessibility tree.
        pub(super) drop_stand_in: Cell<bool>,
        /// What the container's layout wants (selection, reordering).
        pub(super) features: Cell<crate::layout_manager::LayoutFeatures>,
        /// The role the container's layout gives it.
        pub(super) role: Cell<gtk::AccessibleRole>,
        pub(super) visible_handler: RefCell<Option<glib::SignalHandlerId>>,
        /// How often GTK drew it anew (its render node is kept until something in it
        /// changes): the container keeps its last drawing for a picture when it hides.
        pub(super) redraws: Cell<u64>,
    }

    impl Default for AnimatedContainerItem {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                column_span: Cell::new(1),
                row_span: Cell::new(1),
                featured: Cell::new(false),
                selectable: Cell::new(true),
                needs_attention: Cell::new(false),
                size_mode: Cell::new(crate::animated_container::SizeMode::ReflowAll),
                size_mode_set: Cell::new(false),
                scale_fit: Cell::new(crate::fit::ScaleFit::FillWidth),
                scale_fit_set: Cell::new(false),
                move_as_picture: Cell::new(false),
                move_as_picture_set: Cell::new(false),
                content_fade: Cell::new(crate::content_fade::ContentFade::None),
                content_fade_set: Cell::new(false),
                fade_requested: Cell::new(false),
                selected: Cell::new(false),
                filtered: Cell::new(false),
                layout_hidden: Cell::new(false),
                drop_stand_in: Cell::new(false),
                features: Cell::new(crate::layout_manager::LayoutFeatures::all()),
                role: Cell::new(gtk::AccessibleRole::ListItem),
                visible_handler: RefCell::default(),
                redraws: Cell::new(0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimatedContainerItem {
        const NAME: &'static str = "SmthAnimatedContainerItem";
        type Type = super::AnimatedContainerItem;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable, gtk::Accessible);

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("animatedcontaineritem");
            klass.set_accessible_role(gtk::AccessibleRole::ListItem);
            klass.set_activate_signal_from_name("activate");
            for key in [gdk::Key::Return, gdk::Key::ISO_Enter, gdk::Key::KP_Enter, gdk::Key::space, gdk::Key::KP_Space] {
                klass.add_binding_signal(key, gdk::ModifierType::empty(), "activate");
            }
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for AnimatedContainerItem {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                // Keybinding signal: Enter or Space on the focused item (also the widget's
                // activate signal). Like `GtkFlowBoxChild::activate`, the container selects
                // the item and emits `child-activated`.
                vec![Signal::builder("activate")
                    .run_first()
                    .action()
                    .class_handler(|args| {
                        let item = args[0].get::<super::AnimatedContainerItem>().expect("item");
                        if let Some(layout) = item.parent().and_downcast::<crate::animated_container::AnimatedContainer>() {
                            layout.activate_item(&item);
                        }
                        None
                    })
                    .build()]
            })
        }

        fn constructed(&self) {
            self.parent_constructed();
            let obj = self.obj();
            obj.set_focusable(true);
            // Leaving the window: GTK unrealizes the widget's own accessible context after
            // the `unroot` virtual method, before notifying `root`; only then can the role
            // go back on it.
            obj.connect_notify_local(Some("root"), |obj, _| {
                if obj.root().is_none() {
                    crate::a11y::unrooted(obj.upcast_ref(), obj.imp().role.get());
                }
            });
            // Selectable, like `GtkFlowBoxChild`: the state is always there, false or true.
            obj.update_state(&[gtk::accessible::State::Selected(Some(false))]);
            // Reorderable by default (the layout may say otherwise).
            obj.update_property(&[gtk::accessible::Property::KeyShortcuts(crate::animated_container::REORDER_SHORTCUTS)]);
            if let Some(display) = gdk::Display::default() {
                ensure_css(&display);
            }
        }

        fn dispose(&self) {
            self.set_child(None);
            crate::a11y::forget(self.obj().upcast_ref());
        }
    }

    impl WidgetImpl for AnimatedContainerItem {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.redraws.set(self.redraws.get() + 1);
            self.parent_snapshot(snapshot);
        }
    }

    impl AccessibleImpl for AnimatedContainerItem {
        fn at_context(&self) -> Option<gtk::ATContext> {
            crate::a11y::context_override(self.obj().upcast_ref()).or_else(|| self.parent_at_context())
        }
    }

    impl BuildableImpl for AnimatedContainerItem {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                Some(widget) => self.set_child(Some(widget)),
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl AnimatedContainerItem {
        fn set_child(&self, child: Option<&gtk::Widget>) {
            let obj = self.obj();
            if self.child.borrow().as_ref() == child {
                return;
            }
            if let Some(old) = self.child.take() {
                if let Some(id) = self.visible_handler.take() {
                    old.disconnect(id);
                }
                old.unparent();
            }
            if let Some(child) = child {
                child.set_parent(&*obj);
                // A hidden child takes no space: the item follows its visibility without
                // touching its own `visible` (which stays the app's to set).
                let id = child.connect_visible_notify(glib::clone!(#[weak] obj, move |_| {
                    obj.imp().update_child_visible();
                    obj.queue_resize();
                    // Showing or hiding a child changes the arrangement, not only sizes.
                    if let Some(parent) = obj.parent().and_downcast::<crate::animated_container::AnimatedContainer>() {
                        parent.relayout();
                    }
                }));
                self.visible_handler.replace(Some(id));
                self.child.replace(Some(child.clone()));
            }
            self.update_child_visible();
            obj.notify_child();
        }

        /// Laid out when the child is visible and neither the filter nor the layout hides
        /// it.
        pub(super) fn shown(&self) -> bool {
            let child_visible = self.child.borrow().as_ref().is_none_or(|c| c.is_visible());
            child_visible && !self.filtered.get() && !self.layout_hidden.get()
        }

        /// Laid out when the child is visible and the filter keeps it.
        pub(super) fn update_child_visible(&self) {
            let shown = self.shown();
            let stand_in = self.drop_stand_in.get();
            let obj = self.obj();
            // A drop's stand-in takes its place in the layout but is never mapped: GTK
            // tells screen readers a widget is there whenever it maps (whatever its
            // accessible state said), and nothing is there yet. It isn't drawn either.
            obj.set_child_visible(shown && !stand_in);
            // `child-visible` alone keeps a widget in the accessibility tree
            // (`gtk_accessible_should_present` only looks at `visible`): say it's hidden.
            obj.update_state(&[gtk::accessible::State::Hidden(!shown || stand_in)]);
        }

        /// Its own accessible state, on a new accessible object (role change).
        pub(super) fn reapply_accessible(&self) {
            let obj = self.obj();
            let features = self.features.get();
            let selectable = features.contains(crate::layout_manager::LayoutFeatures::SELECTION) && self.selectable.get();
            obj.update_state(&[
                gtk::accessible::State::Selected(selectable.then_some(self.selected.get())),
                gtk::accessible::State::Disabled(!obj.is_sensitive()),
            ]);
            if features.contains(crate::layout_manager::LayoutFeatures::REORDER) {
                obj.update_property(&[gtk::accessible::Property::KeyShortcuts(crate::animated_container::REORDER_SHORTCUTS)]);
            }
        }

        /// The container draws it differently from the next frame on.
        fn motion_changed(&self) {
            if let Some(parent) = self.obj().parent() {
                parent.queue_allocate();
                parent.queue_draw();
            }
        }

        fn set_size_mode(&self, mode: crate::animated_container::SizeMode) {
            let changed = self.size_mode.replace(mode) != mode;
            self.set_size_mode_set(true);
            if changed {
                self.motion_changed();
                self.obj().notify_size_mode();
            }
        }

        fn set_size_mode_set(&self, value: bool) {
            if self.size_mode_set.replace(value) != value {
                self.motion_changed();
                self.obj().notify_size_mode_set();
            }
        }

        fn set_scale_fit(&self, fit: crate::fit::ScaleFit) {
            let changed = self.scale_fit.replace(fit) != fit;
            self.set_scale_fit_set(true);
            if changed {
                self.motion_changed();
                self.obj().notify_scale_fit();
            }
        }

        fn set_scale_fit_set(&self, value: bool) {
            if self.scale_fit_set.replace(value) != value {
                self.motion_changed();
                self.obj().notify_scale_fit_set();
            }
        }

        fn set_move_as_picture(&self, value: bool) {
            let changed = self.move_as_picture.replace(value) != value;
            self.set_move_as_picture_set(true);
            if changed {
                self.motion_changed();
                self.obj().notify_move_as_picture();
            }
        }

        fn set_move_as_picture_set(&self, value: bool) {
            if self.move_as_picture_set.replace(value) != value {
                self.motion_changed();
                self.obj().notify_move_as_picture_set();
            }
        }

        fn set_content_fade(&self, fade: crate::content_fade::ContentFade) {
            let changed = self.content_fade.replace(fade) != fade;
            self.set_content_fade_set(true);
            if changed {
                self.motion_changed();
                self.obj().notify_content_fade();
            }
        }

        fn set_content_fade_set(&self, value: bool) {
            if self.content_fade_set.replace(value) != value {
                self.motion_changed();
                self.obj().notify_content_fade_set();
            }
        }

        fn set_selectable(&self, selectable: bool) {
            if self.selectable.replace(selectable) == selectable {
                return;
            }
            let obj = self.obj();
            if !selectable && self.selected.get() {
                // Leaves the selection, as when it is removed.
                match obj.parent().and_downcast::<crate::animated_container::AnimatedContainer>() {
                    Some(container) => container.unselect_child(&*obj),
                    None => {
                        obj.set_selected(false);
                    }
                }
            }
            self.reapply_accessible();
            obj.notify_selectable();
        }

        fn set_needs_attention(&self, value: bool) {
            if self.needs_attention.replace(value) == value {
                return;
            }
            let obj = self.obj();
            if value {
                obj.add_css_class("needs-attention");
            } else {
                obj.remove_css_class("needs-attention");
            }
            // The layout may show it (nothing moves, so no new measure).
            if let Some(parent) = obj.parent() {
                parent.queue_allocate();
                parent.queue_draw();
            }
            obj.notify_needs_attention();
        }

        fn set_column_span(&self, span: u32) {
            if self.column_span.replace(span) != span {
                self.layout_changed();
                self.obj().notify_column_span();
            }
        }

        fn set_row_span(&self, span: u32) {
            if self.row_span.replace(span) != span {
                self.layout_changed();
                self.obj().notify_row_span();
            }
        }

        fn set_featured(&self, featured: bool) {
            if self.featured.replace(featured) != featured {
                self.layout_changed();
                self.obj().notify_featured();
            }
        }

        /// The item's own size doesn't change, but its slot does: lay the container out.
        fn layout_changed(&self) {
            if let Some(parent) = self.obj().parent().and_downcast::<crate::animated_container::AnimatedContainer>() {
                parent.relayout();
            }
        }
    }
}

glib::wrapper! {
    /// One child slot of an [`AnimatedContainer`](crate::AnimatedContainer), like
    /// `GtkFlowBoxChild` for `GtkFlowBox`: the container wraps every child it is given in
    /// one (unless the child already is one).
    ///
    /// It holds the per-child layout data as properties (`column-span`, `row-span`,
    /// `featured`; see [`ChildLayout`](crate::ChildLayout)), which the tile layouts read
    /// and others ignore; it is focusable (Enter or Space activates it), can be kept out
    /// of the selection (`selectable`, like `GtkListBoxRow`), carries the selection ([`is_selected`](Self::is_selected), `:selected`, the accessible
    /// `selected` state) and the accessible role and position in the set its container's
    /// layout gives children. Call [`changed`](Self::changed) when something the
    /// container's filter or sort function looks at changed. How it moves can differ from
    /// its siblings: `size-mode`, `scale-fit` and `move-as-picture` override the
    /// container's for this child (a long document among small cards scales instead of
    /// re-wrapping, see [`SizeMode::Scale`](crate::SizeMode::Scale)), and so does
    /// `content-fade` (a card that changes its look as it resizes, see
    /// [`ContentFade`](crate::ContentFade)). CSS node:
    /// `animatedcontaineritem`.
    pub struct AnimatedContainerItem(ObjectSubclass<imp::AnimatedContainerItem>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AnimatedContainerItem {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AnimatedContainerItem {
    /// The size mode it moves in: its own if set, otherwise `container`'s.
    pub(crate) fn size_mode_or(&self, container: crate::animated_container::SizeMode) -> crate::animated_container::SizeMode {
        let imp = self.imp();
        if imp.size_mode_set.get() { imp.size_mode.get() } else { container }
    }

    /// Its scale fit: its own if set, otherwise `container`'s.
    pub(crate) fn scale_fit_or(&self, container: crate::fit::ScaleFit) -> crate::fit::ScaleFit {
        let imp = self.imp();
        if imp.scale_fit_set.get() { imp.scale_fit.get() } else { container }
    }

    /// Whether it moves as a picture: its own choice if set, otherwise `container`'s.
    pub(crate) fn move_as_picture_or(&self, container: bool) -> bool {
        let imp = self.imp();
        if imp.move_as_picture_set.get() { imp.move_as_picture.get() } else { container }
    }

    /// How its content crossfades: its own `content-fade` if set, otherwise `container`'s.
    pub(crate) fn content_fade_or(&self, container: crate::content_fade::ContentFade) -> crate::content_fade::ContentFade {
        let imp = self.imp();
        if imp.content_fade_set.get() { imp.content_fade.get() } else { container }
    }

    /// Only the container calls this: ask for a crossfade of its content (`true`), or
    /// take the request (whether there was one).
    pub(crate) fn request_content_fade(&self, on: bool) -> bool {
        self.imp().fade_requested.replace(on)
    }

    /// An item holding `child` (spans 1 × 1, not featured). Add it to an
    /// [`AnimatedContainer`](crate::AnimatedContainer) to set its span before it arrives.
    pub fn new(child: Option<&impl IsA<gtk::Widget>>) -> Self {
        glib::Object::builder().property("child", child.map(|c| c.as_ref().clone())).build()
    }

    /// The item's span and featured flag.
    pub fn child_layout(&self) -> crate::animated_container::ChildLayout {
        let imp = self.imp();
        crate::animated_container::ChildLayout {
            columns: imp.column_span.get(),
            rows: imp.row_span.get(),
            featured: imp.featured.get(),
        }
    }

    /// Set span and featured flag at once (one relayout, one notify each).
    pub fn set_child_layout(&self, layout: crate::animated_container::ChildLayout) {
        let _guard = self.freeze_notify();
        self.set_column_span(layout.columns.clamp(1, 64));
        self.set_row_span(layout.rows.clamp(1, 64));
        self.set_featured(layout.featured);
    }

    /// Selected in its container, like `GtkFlowBoxChild::is_selected`.
    pub fn is_selected(&self) -> bool {
        self.imp().selected.get()
    }

    /// Position among the container's children, or -1 if it isn't in one (like
    /// `GtkFlowBoxChild::index`).
    pub fn index(&self) -> i32 {
        self.parent()
            .and_downcast::<crate::animated_container::AnimatedContainer>()
            .and_then(|l| l.layout_children_items().iter().position(|i| i == self))
            .map_or(-1, |n| n as i32)
    }

    /// Set the selected flag, `:selected` and the accessible state; true if it changed.
    /// Only the container calls this, so its selection bookkeeping stays right.
    pub(crate) fn set_selected(&self, selected: bool) -> bool {
        // An item that isn't selectable stays out of the selection.
        if selected && !self.imp().selectable.get() {
            return false;
        }
        if self.imp().selected.replace(selected) == selected {
            return false;
        }
        if selected {
            self.set_state_flags(gtk::StateFlags::SELECTED, false);
        } else {
            self.unset_state_flags(gtk::StateFlags::SELECTED);
        }
        let selectable = self.imp().features.get().contains(crate::layout_manager::LayoutFeatures::SELECTION) && self.imp().selectable.get();
        self.update_state(&[gtk::accessible::State::Selected(selectable.then_some(selected))]);
        true
    }

    /// What the container's layout wants: selectable or not (the accessible `selected`
    /// state is there only for selectable items), the reorder shortcuts announced or not.
    pub(crate) fn set_layout_features(&self, features: crate::layout_manager::LayoutFeatures) {
        use crate::layout_manager::LayoutFeatures;
        let old = self.imp().features.replace(features);
        if old == features {
            return;
        }
        if old.contains(LayoutFeatures::SELECTION) != features.contains(LayoutFeatures::SELECTION) {
            let selectable = features.contains(LayoutFeatures::SELECTION) && self.imp().selectable.get();
            self.update_state(&[gtk::accessible::State::Selected(selectable.then_some(self.is_selected()))]);
        }
        if old.contains(LayoutFeatures::REORDER) != features.contains(LayoutFeatures::REORDER) {
            if features.contains(LayoutFeatures::REORDER) {
                self.update_property(&[gtk::accessible::Property::KeyShortcuts(crate::animated_container::REORDER_SHORTCUTS)]);
            } else {
                self.reset_property(gtk::AccessibleProperty::KeyShortcuts);
            }
        }
    }

    /// Take the accessible role the container's layout gives children.
    pub(crate) fn apply_role(&self, role: gtk::AccessibleRole) {
        let imp = self.imp();
        if imp.role.replace(role) == role && (self.root().is_some() || self.accessible_role() == role) {
            return;
        }
        crate::a11y::set_role(self.upcast_ref(), role, self.is_laid_out() && !imp.drop_stand_in.get(), &|| imp.reapply_accessible());
    }

    /// Shown large in the Featured layout (the `featured` property).
    pub fn is_featured(&self) -> bool {
        self.imp().featured.get()
    }

    /// Marks the item as changed, so the container sorts and filters it again (like
    /// `gtk_flow_box_child_changed`). Call it when the data its container's sort or filter
    /// function looks at changes for this item only; `invalidate_sort` and
    /// `invalidate_filter` redo every item.
    pub fn changed(&self) {
        if let Some(layout) = self.parent().and_downcast::<crate::animated_container::AnimatedContainer>() {
            layout.child_changed(self);
        }
    }

    /// Filtered out by the container's filter function (it takes no space).
    pub fn is_filtered_out(&self) -> bool {
        self.imp().filtered.get()
    }

    /// Only the container calls this; true if it changed.
    pub(crate) fn set_filtered(&self, filtered: bool) -> bool {
        if self.imp().filtered.replace(filtered) == filtered {
            return false;
        }
        self.imp().update_child_visible();
        true
    }

    /// Hidden by the container's layout (a collapsed group, say; see
    /// `AnimatedLayoutManagerImpl::hides_child`): it takes no space.
    pub fn is_hidden_by_layout(&self) -> bool {
        self.imp().layout_hidden.get()
    }

    /// Only the container calls this; true if it changed.
    pub(crate) fn set_layout_hidden(&self, hidden: bool) -> bool {
        if self.imp().layout_hidden.replace(hidden) == hidden {
            return false;
        }
        self.imp().update_child_visible();
        true
    }

    /// Only the container calls this: the item holds the gap for a drop (or no longer).
    pub(crate) fn set_drop_stand_in(&self, on: bool) {
        if self.imp().drop_stand_in.replace(on) != on {
            self.imp().update_child_visible();
        }
    }

    /// How often GTK drew it anew (not when it reused its drawing).
    pub(crate) fn redraws(&self) -> u64 {
        self.imp().redraws.get()
    }

    /// Takes space in the layout: visible, and so is its child.
    pub(crate) fn is_laid_out(&self) -> bool {
        let imp = self.imp();
        self.should_layout() && (self.is_child_visible() || (imp.drop_stand_in.get() && imp.shown()))
    }
}
