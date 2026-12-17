//! Accessible objects for the boxes of a widget that draws itself
//! ([`TransitionLayer::register_bounds`](crate::TransitionLayer::register_bounds)).
//!
//! A box on a canvas isn't a widget, so without help a screen reader hears only the
//! canvas. Each [`SharedBounds`](crate::SharedBounds) has an object of its own that
//! implements `GtkAccessible` (GTK 4.10's interface for accessible objects that aren't
//! widgets): a role (a button by default), whatever the app says of it through GTK's
//! accessible API (a label, a description, states), its box as its bounds, and the
//! keyboard focus while the widget has it and the box is the widget's current one
//! (`set_current`): the way GTK's own rows are focused, so that coming back from the
//! page a box opened, the screen reader is on that box, as on the row a page opened
//! from.
//!
//! **Where they hang in the tree.** A widget's accessible children are its child widgets
//! (`GtkWidget`'s implementation of `get_first_accessible_child`), and the canvas is the
//! app's: the library can't give it other children. So the canvas gets one child widget
//! of ours, a group that is never shown or laid out (its child-visible flag is off:
//! layout managers and snapshots pass it by, nothing maps it) but is presented to
//! assistive technology, and whose accessible children are the boxes, in the order they
//! were registered. The canvas reads as canvas → group → box, box, …, each box with its
//! bounds in the canvas. The group is added with the first box of a widget and taken away
//! with its last.

use std::cell::{Cell, RefCell};

use gtk::{glib, prelude::*, subclass::prelude::*};

use crate::layout_manager::Rect;

/// The qdata key under which a widget keeps its group.
const GROUP_KEY: &str = "smth-shared-bounds-group";

mod imp {
    use super::*;

    /// One box's accessible object.
    #[derive(Default)]
    pub struct BoundsAccessible {
        pub(super) widget: glib::WeakRef<gtk::Widget>,
        pub(super) group: glib::WeakRef<super::BoundsGroup>,
        pub(super) rect: Cell<Rect>,
        pub(super) role: Cell<Option<gtk::AccessibleRole>>,
        pub(super) context: RefCell<Option<gtk::ATContext>>,
        pub(super) current: Cell<bool>,
        /// Its parent and next sibling are named on its context.
        pub(super) attached: Cell<bool>,
        /// The element that stands in for the box (its key), for `introspect`.
        #[cfg(feature = "introspect")]
        pub(crate) element: glib::WeakRef<crate::SharedElement>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BoundsAccessible {
        const NAME: &'static str = "SmthSharedBoundsAccessible";
        type Type = super::BoundsAccessible;
        type Interfaces = (gtk::Accessible,);
    }

    impl ObjectImpl for BoundsAccessible {
        fn properties() -> &'static [glib::ParamSpec] {
            use std::sync::OnceLock;
            static PROPERTIES: OnceLock<Vec<glib::ParamSpec>> = OnceLock::new();
            PROPERTIES.get_or_init(|| vec![glib::ParamSpecOverride::for_interface::<gtk::Accessible>("accessible-role")])
        }

        fn set_property(&self, _id: usize, value: &glib::Value, pspec: &glib::ParamSpec) {
            match pspec.name() {
                "accessible-role" => self.obj().set_role(value.get().expect("a role")),
                _ => unimplemented!(),
            }
        }

        fn property(&self, _id: usize, pspec: &glib::ParamSpec) -> glib::Value {
            match pspec.name() {
                "accessible-role" => self.obj().role().to_value(),
                _ => unimplemented!(),
            }
        }

        fn dispose(&self) {
            if let Some(context) = self.context.take() {
                // (Off the bus.)
                // SAFETY: the context is this object's alone.
                unsafe { context.run_dispose() };
            }
        }
    }

    impl AccessibleImpl for BoundsAccessible {
        fn at_context(&self) -> Option<gtk::ATContext> {
            if let Some(context) = self.context.borrow().as_ref() {
                return Some(context.clone());
            }
            let widget = self.widget.upgrade()?;
            let context = gtk::ATContext::create(self.obj().role(), &*self.obj(), &widget.display())?;
            self.context.replace(Some(context.clone()));
            Some(context)
        }

        fn platform_state(&self, state: gtk::AccessiblePlatformState) -> bool {
            match state {
                gtk::AccessiblePlatformState::Focusable => true,
                gtk::AccessiblePlatformState::Focused => self.current.get() && self.widget.upgrade().is_some_and(|w| w.has_focus()),
                _ => false,
            }
        }

        fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
            // In its parent, the group, which is where the widget is.
            let r = self.rect.get();
            let (x, y) = (r.x.floor(), r.y.floor());
            Some((x as i32, y as i32, ((r.x + r.w).ceil() - x) as i32, ((r.y + r.h).ceil() - y) as i32))
        }

        fn accessible_parent(&self) -> Option<gtk::Accessible> {
            self.group.upgrade().map(|g| g.upcast())
        }

        fn first_accessible_child(&self) -> Option<gtk::Accessible> {
            None
        }

        fn next_accessible_sibling(&self) -> Option<gtk::Accessible> {
            let group = self.group.upgrade()?;
            let boxes = group.imp().boxes.borrow();
            let at = boxes.iter().position(|b| b.upgrade().as_ref() == Some(&*self.obj()))?;
            boxes[at + 1..].iter().find_map(|b| b.upgrade()).map(|b| b.upcast())
        }
    }

    /// The group under the widget whose accessible children the boxes are.
    #[derive(Default)]
    pub struct BoundsGroup {
        pub(super) boxes: RefCell<Vec<glib::WeakRef<super::BoundsAccessible>>>,
        /// Its handlers on the widget: its focus, its going away.
        pub(super) handlers: RefCell<Vec<glib::SignalHandlerId>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for BoundsGroup {
        const NAME: &'static str = "SmthSharedBoundsGroup";
        type Type = super::BoundsGroup;
        type ParentType = gtk::Widget;
        // (Implemented again: its children and bounds are its own.)
        type Interfaces = (gtk::Accessible,);

        fn class_init(klass: &mut Self::Class) {
            klass.set_accessible_role(gtk::AccessibleRole::Group);
        }
    }

    impl ObjectImpl for BoundsGroup {}

    impl WidgetImpl for BoundsGroup {}

    impl AccessibleImpl for BoundsGroup {
        fn first_accessible_child(&self) -> Option<gtk::Accessible> {
            self.boxes.borrow().iter().find_map(|b| b.upgrade()).map(|b| b.upcast())
        }

        fn bounds(&self) -> Option<(i32, i32, i32, i32)> {
            // All of the widget (it is never laid out itself).
            let widget = self.obj().parent()?;
            Some((0, 0, widget.width(), widget.height()))
        }
    }
}

glib::wrapper! {
    /// A box's accessible object (see the module docs).
    pub struct BoundsAccessible(ObjectSubclass<imp::BoundsAccessible>) @implements gtk::Accessible;
}

glib::wrapper! {
    /// The widget whose accessible children are the boxes of the widget it is put in.
    pub struct BoundsGroup(ObjectSubclass<imp::BoundsGroup>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// The role a box has unless the app gives it another: something that opens when it is
/// activated, as a box that opens into a page does.
pub(crate) const DEFAULT_ROLE: gtk::AccessibleRole = gtk::AccessibleRole::Button;

impl BoundsAccessible {
    /// A box of `widget` at `rect` (in its coordinates), in the widget's group.
    pub(crate) fn new(widget: &gtk::Widget, rect: Rect) -> Self {
        let this: Self = glib::Object::new();
        let imp = this.imp();
        imp.widget.set(Some(widget));
        imp.rect.set(rect);
        let group = BoundsGroup::of(widget);
        imp.group.set(Some(&group));
        group.add(&this);
        this
    }

    pub(crate) fn role(&self) -> gtk::AccessibleRole {
        self.imp().role.get().unwrap_or(DEFAULT_ROLE)
    }

    /// Another role: GTK fixes an object's role with its context, so it gets a new one
    /// (the old one leaves the bus).
    pub(crate) fn set_role(&self, role: gtk::AccessibleRole) {
        if self.role() == role {
            return;
        }
        self.imp().role.set(Some(role));
        if let Some(context) = self.imp().context.take() {
            // SAFETY: the context is this object's alone.
            unsafe { context.run_dispose() };
            if self.imp().attached.replace(false) {
                self.attach();
            }
        }
        self.notify("accessible-role");
    }

    /// Its box moved (in the widget's coordinates).
    pub(crate) fn set_rect(&self, rect: Rect) {
        self.imp().rect.set(rect);
    }

    pub(crate) fn is_current(&self) -> bool {
        self.imp().current.get()
    }

    /// The widget's current box (or not any more): while the widget has the keyboard
    /// focus, this box has it for assistive technology. One box of a widget at a time.
    pub(crate) fn set_current(&self, current: bool) {
        let imp = self.imp();
        if imp.current.get() == current {
            return;
        }
        if current && let Some(group) = imp.group.upgrade() {
            for other in group.boxes() {
                if &other != self {
                    other.set_current(false);
                }
            }
        }
        imp.current.set(current);
        self.focus_changed();
    }

    /// Tell assistive technology that whether it has the focus may have changed.
    fn focus_changed(&self) {
        if self.imp().widget.upgrade().is_some_and(|w| w.has_focus()) {
            self.attach();
        }
        update_platform_state(self.upcast_ref(), gtk::AccessiblePlatformState::Focused);
    }

    /// Name its parent and next sibling on its context, which puts it on the bus (GTK
    /// realizes the context of an accessible object that isn't a widget when it is
    /// given a parent) and makes it a child of the group there.
    ///
    /// Only once the group is in a window: GTK sets a widget's role on its context when
    /// the widget is rooted, which it refuses on a realized one. Until then (and
    /// for a box nobody asked about) the group and the boxes answer for their children
    /// and siblings themselves; once named, the next sibling is named again whenever it
    /// changes. Unnamed is enough for a screen reader: GTK puts a box on the bus when
    /// the group is asked for its children, and the tree reads right as soon as the
    /// canvas is shown, with no focus anywhere (`demos/scripts/check-springs-a11y.py`).
    fn attach(&self) {
        let Some(group) = self.imp().group.upgrade() else { return };
        if !self.imp().attached.get() && group.root().is_none() {
            return;
        }
        self.imp().attached.set(true);
        let boxes = group.boxes();
        let next = boxes.iter().position(|b| b == self).and_then(|at| boxes.get(at + 1)).cloned();
        self.set_accessible_parent(Some(&group), next.as_ref());
    }

    /// Out of the tree: the box is gone.
    pub(crate) fn remove(&self) {
        if let Some(group) = self.imp().group.upgrade() {
            group.remove(self);
        }
        self.imp().current.set(false);
        self.imp().attached.set(false);
        if let Some(context) = self.imp().context.take() {
            // SAFETY: the context is this object's alone.
            unsafe { context.run_dispose() };
        }
    }
}

impl BoundsGroup {
    /// The group of `widget`, made (and put in it) if it has none yet.
    fn of(widget: &gtk::Widget) -> BoundsGroup {
        // SAFETY: only this module sets the key, always to a `BoundsGroup`.
        if let Some(group) = unsafe { widget.data::<BoundsGroup>(GROUP_KEY).map(|p| p.as_ref().clone()) }
            && group.parent().as_ref() == Some(widget)
        {
            return group;
        }
        let group: BoundsGroup = glib::Object::new();
        // Never shown, laid out or drawn, but in the accessibility tree: GTK hides a
        // widget from assistive technology while it isn't mapped (the hidden state),
        // and this one never is; it is hidden while the widget is, instead.
        group.set_child_visible(false);
        group.set_can_target(false);
        group.set_can_focus(false);
        group.set_parent(widget);
        group.follow_mapped(widget);
        let g = group.downgrade();
        let mapped = widget.connect_map(move |widget| {
            if let Some(g) = g.upgrade() {
                g.follow_mapped(widget);
            }
        });
        let g = group.downgrade();
        let unmapped = widget.connect_unmap(move |widget| {
            if let Some(g) = g.upgrade() {
                g.follow_mapped(widget);
            }
        });
        // The box that has the focus follows the widget's.
        let g = group.downgrade();
        let handler = widget.connect_has_focus_notify(move |_| {
            if let Some(g) = g.upgrade() {
                for b in g.boxes().into_iter().filter(|b| b.is_current()) {
                    b.focus_changed();
                }
            }
        });
        // A widget unparents its children when it is disposed only if it knows them
        // (GTK complains of children left at finalization): this one goes then.
        let g = group.downgrade();
        let gone = widget.connect_destroy(move |widget| {
            if let Some(g) = g.upgrade()
                && g.parent().as_ref() == Some(widget)
            {
                g.imp().handlers.take();
                // SAFETY: as above.
                unsafe { widget.steal_data::<BoundsGroup>(GROUP_KEY) };
                g.unparent();
            }
        });
        group.imp().handlers.replace(vec![handler, gone, mapped, unmapped]);
        // SAFETY: as above.
        unsafe { widget.set_data(GROUP_KEY, group.clone()) };
        group
    }

    /// Hidden from assistive technology while `widget` (its parent) isn't mapped.
    fn follow_mapped(&self, widget: &gtk::Widget) {
        self.update_state(&[gtk::accessible::State::Hidden(!widget.is_mapped())]);
    }

    /// Its boxes, in order.
    fn boxes(&self) -> Vec<BoundsAccessible> {
        self.imp().boxes.borrow().iter().filter_map(|b| b.upgrade()).collect()
    }

    fn add(&self, b: &BoundsAccessible) {
        let before = self.boxes().last().cloned();
        self.imp().boxes.borrow_mut().push(b.downgrade());
        b.attach();
        // (The one before it names it as its next sibling now.)
        if let Some(before) = before {
            before.attach();
        }
    }

    fn remove(&self, b: &BoundsAccessible) {
        let boxes = self.boxes();
        let before = boxes.iter().position(|x| x == b).and_then(|at| at.checked_sub(1)).map(|at| boxes[at].clone());
        self.imp().boxes.borrow_mut().retain(|x| x.upgrade().is_some_and(|x| &x != b));
        if let Some(before) = before {
            before.attach();
        }
        if self.boxes().is_empty() {
            if let Some(widget) = self.parent() {
                for handler in self.imp().handlers.take() {
                    widget.disconnect(handler);
                }
                // SAFETY: as in `of`.
                unsafe { widget.steal_data::<BoundsGroup>(GROUP_KEY) };
            }
            self.unparent();
        }
    }
}

/// `gtk_accessible_update_platform_state`: how an accessible object that isn't a widget
/// tells assistive technology that it got or lost the focus. Public since GTK 4.18; the
/// crate builds against 4.14, so it is looked up when it is first needed. On an older
/// GTK (or where it can't be looked up) the boxes are in the tree with their names and
/// bounds, and only the focus isn't announced.
fn update_platform_state(accessible: &gtk::Accessible, state: gtk::AccessiblePlatformState) {
    use glib::translate::{IntoGlib, ToGlibPtr};
    use std::sync::OnceLock;
    type Update = unsafe extern "C" fn(*mut gtk::ffi::GtkAccessible, gtk::ffi::GtkAccessiblePlatformState);
    static UPDATE: OnceLock<Option<Update>> = OnceLock::new();
    let update = UPDATE.get_or_init(|| {
        if gtk::check_version(4, 18, 0).is_some() {
            return None;
        }
        crate::adw_runtime::lookup("gtk_accessible_update_platform_state\0")
            // SAFETY: the symbol is GTK's function of this signature (4.18's header).
            .map(|f| unsafe { std::mem::transmute::<*mut std::ffi::c_void, Update>(f) })
    });
    if let Some(update) = update {
        // SAFETY: a live accessible object and a state GTK knows.
        unsafe { update(accessible.to_glib_none().0, state.into_glib()) };
    }
}

/// The boxes registered on `widget` (`TransitionLayer::register_bounds`), for
/// `introspect`, in `root`'s coordinates.
#[cfg(feature = "introspect")]
pub(crate) fn introspect_boxes(widget: &gtk::Widget, root: &gtk::Widget) -> Vec<crate::introspect::CanvasBox> {
    // SAFETY: only this module sets the key, always to a `BoundsGroup`.
    let Some(group) = (unsafe { widget.data::<BoundsGroup>(GROUP_KEY).map(|p| p.as_ref().clone()) }).filter(|g| g.parent().as_ref() == Some(widget)) else {
        return Vec::new();
    };
    group
        .boxes()
        .into_iter()
        .filter_map(|b| {
            let rect = crate::introspect::to_root(widget, root, b.imp().rect.get())?;
            let element = b.imp().element.upgrade();
            let (key, key_item) = element.as_ref().and_then(|e| e.shared_key()).map(|k| crate::introspect::key_parts(&k)).unwrap_or_default();
            let hidden = element.is_some_and(|e| e.is_hidden_in_place() || e.is_gap());
            Some(crate::introspect::CanvasBox { role: b.role(), accessible: b.upcast(), key, key_item, rect, hidden })
        })
        .collect()
}
