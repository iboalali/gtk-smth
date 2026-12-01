//! `AnimatedLayoutItem`: one child slot of an `AnimatedLayout`, like `GtkFlowBoxChild` is
//! for `GtkFlowBox`.
//!
//! `AnimatedLayout` wraps every child it is given in an item (unless the child already is
//! one). The item:
//!
//! - holds the child's layout data as properties (`column-span`, `row-span`,
//!   `featured`), so they can be set from `.ui` files, bound and notified;
//! - has the `list-item` accessible role and gets its position in the set from the
//!   container, so screen readers announce "item 3 of 14";
//! - is focusable, so keyboard focus can rest on the item as a whole (to move it with the
//!   container's reorder shortcuts, or to activate it with Enter or Space, which emits
//!   `AnimatedLayout::child-activated`); Tab then continues into the child's widgets;
//! - takes the child's visibility: a hidden child takes no space in the layout.

use std::cell::{Cell, RefCell};

use gtk::{gdk, glib, prelude::*, subclass::prelude::*};

/// Focus ring for items, at the lowest priority so themes and apps can override it. The
/// colour matches GTK's and libadwaita's focus rings; the radius matches a `.card`.
const CSS: &str = "
animatedlayoutitem {
  border-radius: 12px;
  outline: 0 solid transparent;
  outline-offset: 6px;
  transition: outline-color 200ms ease-out, outline-width 200ms ease-out, outline-offset 200ms ease-out;
}
animatedlayoutitem:focus-visible {
  outline-color: alpha(@accent_color, 0.5);
  outline-width: 2px;
  outline-offset: 2px;
}
";

thread_local! {
    static CSS_DISPLAYS: RefCell<Vec<gdk::Display>> = const { RefCell::new(Vec::new()) };
}

fn ensure_css(display: &gdk::Display) {
    CSS_DISPLAYS.with_borrow_mut(|displays| {
        if displays.contains(display) {
            return;
        }
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(display, &provider, gtk::STYLE_PROVIDER_PRIORITY_FALLBACK);
        displays.push(display.clone());
    });
}

mod imp {
    use std::sync::OnceLock;

    use glib::subclass::Signal;

    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::AnimatedLayoutItem)]
    pub struct AnimatedLayoutItem {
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
        pub(super) visible_handler: RefCell<Option<glib::SignalHandlerId>>,
    }

    impl Default for AnimatedLayoutItem {
        fn default() -> Self {
            Self {
                child: RefCell::default(),
                column_span: Cell::new(1),
                row_span: Cell::new(1),
                featured: Cell::new(false),
                visible_handler: RefCell::default(),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for AnimatedLayoutItem {
        const NAME: &'static str = "ProtoAnimatedLayoutItem";
        type Type = super::AnimatedLayoutItem;
        type ParentType = gtk::Widget;
        type Interfaces = (gtk::Buildable,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
            klass.set_css_name("animatedlayoutitem");
            klass.set_accessible_role(gtk::AccessibleRole::ListItem);
            klass.set_activate_signal_from_name("activate");
            for key in [gdk::Key::Return, gdk::Key::ISO_Enter, gdk::Key::KP_Enter, gdk::Key::space, gdk::Key::KP_Space] {
                klass.add_binding_signal(key, gdk::ModifierType::empty(), "activate");
            }
        }
    }

    #[glib::derived_properties]
    impl ObjectImpl for AnimatedLayoutItem {
        fn signals() -> &'static [Signal] {
            static SIGNALS: OnceLock<Vec<Signal>> = OnceLock::new();
            SIGNALS.get_or_init(|| {
                // Keybinding signal: Enter or Space on the focused item. The container
                // turns it into `child-activated`.
                vec![Signal::builder("activate")
                    .run_last()
                    .action()
                    .class_handler(|args| {
                        let item = args[0].get::<super::AnimatedLayoutItem>().expect("item");
                        if let Some(layout) = item.parent().and_downcast::<crate::animated_layout::AnimatedLayout>() {
                            layout.emit_by_name::<()>("child-activated", &[&item]);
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
            if let Some(display) = gdk::Display::default() {
                ensure_css(&display);
            }
        }

        fn dispose(&self) {
            self.set_child(None);
        }
    }

    impl WidgetImpl for AnimatedLayoutItem {}

    impl BuildableImpl for AnimatedLayoutItem {
        fn add_child(&self, builder: &gtk::Builder, child: &glib::Object, type_: Option<&str>) {
            match child.downcast_ref::<gtk::Widget>() {
                Some(widget) => self.set_child(Some(widget)),
                None => self.parent_add_child(builder, child, type_),
            }
        }
    }

    impl AnimatedLayoutItem {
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
                obj.set_child_visible(child.is_visible());
                let id = child.connect_visible_notify(glib::clone!(#[weak] obj, move |child| {
                    obj.set_child_visible(child.is_visible());
                    obj.queue_resize();
                }));
                self.visible_handler.replace(Some(id));
                self.child.replace(Some(child.clone()));
            } else {
                obj.set_child_visible(true);
            }
            obj.notify_child();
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
            if let Some(parent) = self.obj().parent() {
                parent.queue_resize();
            }
        }
    }
}

glib::wrapper! {
    pub struct AnimatedLayoutItem(ObjectSubclass<imp::AnimatedLayoutItem>)
        @extends gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Default for AnimatedLayoutItem {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl AnimatedLayoutItem {
    pub fn new(child: Option<&impl IsA<gtk::Widget>>) -> Self {
        glib::Object::builder().property("child", child.map(|c| c.as_ref().clone())).build()
    }

    /// The item's span and featured flag.
    pub fn child_layout(&self) -> crate::animated_layout::ChildLayout {
        let imp = self.imp();
        crate::animated_layout::ChildLayout {
            columns: imp.column_span.get(),
            rows: imp.row_span.get(),
            featured: imp.featured.get(),
        }
    }

    /// Set span and featured flag at once (one relayout, one notify each).
    pub fn set_child_layout(&self, layout: crate::animated_layout::ChildLayout) {
        let _guard = self.freeze_notify();
        self.set_column_span(layout.columns.clamp(1, 64));
        self.set_row_span(layout.rows.clamp(1, 64));
        self.set_featured(layout.featured);
    }

    /// Takes space in the layout: visible, and so is its child.
    pub(crate) fn is_laid_out(&self) -> bool {
        self.should_layout() && self.is_child_visible()
    }
}
