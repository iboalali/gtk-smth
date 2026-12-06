//! `SmthWindow` and `SmthApplicationWindow`: libadwaita's `AdwWindow` and
//! `AdwApplicationWindow` (GTK's `GtkWindow` and `GtkApplicationWindow` where libadwaita
//! isn't there) with the window hook for shared elements in dialogs
//! ([`TransitionLayer::snapshot_window`](crate::TransitionLayer::snapshot_window)).
//!
//! An `AdwDialog` is drawn by the window, above the window's content and so above any
//! `TransitionLayer` in it, and its sheet cuts off what is drawn inside it: the only
//! place a flight into or out of a dialog can be drawn above the dialog is the window's
//! own snapshot, after everything else. An app that subclasses its window calls the hook
//! there; these two do it for apps that don't (relm4 apps included).
//!
//! The library doesn't link libadwaita, so these are registered when they are first
//! needed, as subclasses of the libadwaita windows found in the process by name. They are
//! those windows in every way (`dynamic_cast` one to `adw::ApplicationWindow` to use its
//! API), with the hook added.

use std::sync::OnceLock;

use gtk::{gio, glib, glib::translate::*, prelude::*};

use crate::adw_runtime::adw_type;

type Snapshot = unsafe extern "C" fn(*mut gtk::ffi::GtkWidget, *mut gtk::ffi::GtkSnapshot);

/// The parent's snapshot, for the plain window and the application window.
static PARENT_SNAPSHOT: [OnceLock<Option<Snapshot>>; 2] = [OnceLock::new(), OnceLock::new()];
static TYPES: [OnceLock<glib::Type>; 2] = [OnceLock::new(), OnceLock::new()];

unsafe fn chain_snapshot(kind: usize, widget: *mut gtk::ffi::GtkWidget, snapshot: *mut gtk::ffi::GtkSnapshot) {
    if let Some(Some(parent)) = PARENT_SNAPSHOT[kind].get() {
        // SAFETY: the parent class's snapshot, on an instance of a subclass of it.
        unsafe { parent(widget, snapshot) };
    }
    // SAFETY: GTK hands a live widget and snapshot to a snapshot function.
    let (widget, snapshot): (gtk::Widget, gtk::Snapshot) = unsafe { (from_glib_none(widget), from_glib_none(snapshot)) };
    // SAFETY: the instance is one of this module's window types, a `GtkWindow`.
    crate::TransitionLayer::snapshot_window(unsafe { widget.unsafe_cast_ref::<gtk::Window>() }, &snapshot);
}

unsafe extern "C" fn snapshot_window(widget: *mut gtk::ffi::GtkWidget, snapshot: *mut gtk::ffi::GtkSnapshot) {
    // SAFETY: as in `chain_snapshot`.
    unsafe { chain_snapshot(0, widget, snapshot) }
}

unsafe extern "C" fn snapshot_application_window(widget: *mut gtk::ffi::GtkWidget, snapshot: *mut gtk::ffi::GtkSnapshot) {
    // SAFETY: as in `chain_snapshot`.
    unsafe { chain_snapshot(1, widget, snapshot) }
}

unsafe extern "C" fn class_init(klass: glib::ffi::gpointer, data: glib::ffi::gpointer) {
    let kind = data as usize;
    let widget_class = klass as *mut gtk::ffi::GtkWidgetClass;
    // SAFETY: the class of a `GtkWidget` subclass, copied from its parent's: its
    // snapshot is the parent's until it is set here.
    unsafe {
        let _ = PARENT_SNAPSHOT[kind].set((*widget_class).snapshot);
        (*widget_class).snapshot = Some(if kind == 0 { snapshot_window } else { snapshot_application_window });
    }
}

/// The type of the plain window (0) or the application window (1), registered the first
/// time it is asked for.
fn window_type(kind: usize) -> glib::Type {
    *TYPES[kind].get_or_init(|| {
        let parent = if kind == 0 {
            adw_type("AdwWindow", "adw_window_get_type\0").unwrap_or_else(gtk::Window::static_type)
        } else {
            adw_type("AdwApplicationWindow", "adw_application_window_get_type\0").unwrap_or_else(gtk::ApplicationWindow::static_type)
        };
        let name: &[u8] = if kind == 0 { b"SmthWindow\0" } else { b"SmthApplicationWindow\0" };
        // SAFETY: a type query of a registered class type, and a type info that copies
        // its class and instance sizes (nothing is added to either).
        unsafe {
            let mut query = std::mem::MaybeUninit::<glib::gobject_ffi::GTypeQuery>::zeroed();
            glib::gobject_ffi::g_type_query(parent.into_glib(), query.as_mut_ptr());
            let query = query.assume_init();
            let info = glib::gobject_ffi::GTypeInfo {
                class_size: query.class_size as u16,
                base_init: None,
                base_finalize: None,
                class_init: Some(class_init),
                class_finalize: None,
                class_data: kind as glib::ffi::gconstpointer,
                instance_size: query.instance_size as u16,
                n_preallocs: 0,
                instance_init: None,
                value_table: std::ptr::null(),
            };
            from_glib(glib::gobject_ffi::g_type_register_static(parent.into_glib(), name.as_ptr().cast(), &info, 0))
        }
    })
}

/// The C side of the wrappers: opaque (the instance is the parent window's).
mod ffi {
    #[repr(C)]
    pub struct SmthWindow {
        _private: [u8; 0],
    }
    #[repr(C)]
    pub struct SmthApplicationWindow {
        _private: [u8; 0],
    }
}

glib::wrapper! {
    /// A window that draws shared elements flying into and out of its dialogs: an
    /// `AdwWindow` with the window hook
    /// ([`TransitionLayer::snapshot_window`](crate::TransitionLayer::snapshot_window)),
    /// or a `GtkWindow` with it if libadwaita isn't in the process (whose dialogs then
    /// open as windows of their own, where nothing flies).
    ///
    /// It *is* an `AdwWindow`: downcast it (`window.dynamic_cast::<adw::Window>()`) to use
    /// libadwaita's API, or set its content with [`set_content`](Self::set_content).
    /// In a `.ui` file it is `SmthWindow` (after [`crate::init`]).
    pub struct SmthWindow(Object<ffi::SmthWindow>) @extends gtk::Window, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;

    match fn {
        type_ => || window_type(0).into_glib(),
    }
}

glib::wrapper! {
    /// An application window that draws shared elements flying into and out of its
    /// dialogs: an `AdwApplicationWindow` with the window hook
    /// ([`TransitionLayer::snapshot_window`](crate::TransitionLayer::snapshot_window)),
    /// or a `GtkApplicationWindow` with it if libadwaita isn't in the process.
    ///
    /// It *is* an `AdwApplicationWindow`: downcast it
    /// (`window.dynamic_cast::<adw::ApplicationWindow>()`) to use libadwaita's API, or set
    /// its content with [`set_content`](Self::set_content). In a `.ui` file it is
    /// `SmthApplicationWindow` (after [`crate::init`]).
    ///
    /// ```no_run
    /// # fn f(app: &gtk::Application, layer: &gtk_smth::TransitionLayer) {
    /// use gtk::prelude::*;
    /// let window = gtk_smth::SmthApplicationWindow::new(app);
    /// window.set_content(Some(layer));
    /// window.present();
    /// # }
    /// ```
    pub struct SmthApplicationWindow(Object<ffi::SmthApplicationWindow>) @extends gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gio::ActionGroup, gio::ActionMap, gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager;

    match fn {
        type_ => || window_type(1).into_glib(),
    }
}

/// The window's content: libadwaita's `content`, or GTK's `child` without libadwaita.
fn set_content(window: &gtk::Window, content: Option<&gtk::Widget>) {
    if window.find_property("content").is_some() {
        window.set_property("content", content);
    } else {
        window.set_child(content);
    }
}

fn content(window: &gtk::Window) -> Option<gtk::Widget> {
    if window.find_property("content").is_some() { window.property("content") } else { window.child() }
}

impl Default for SmthWindow {
    fn default() -> Self {
        Self::new()
    }
}

impl SmthWindow {
    /// A new window.
    pub fn new() -> Self {
        glib::Object::new()
    }

    /// Sets what the window shows (its `content`, below its dialogs).
    pub fn set_content(&self, content: Option<&impl IsA<gtk::Widget>>) {
        set_content(self.upcast_ref(), content.map(|c| c.as_ref()));
    }

    /// See [`set_content`](Self::set_content).
    pub fn content(&self) -> Option<gtk::Widget> {
        content(self.upcast_ref())
    }

    /// Whether this is libadwaita's window (otherwise GTK's: libadwaita isn't in the
    /// process).
    pub fn is_adwaita(&self) -> bool {
        self.type_().parent().is_some_and(|p| p.name() == "AdwWindow")
    }
}

impl SmthApplicationWindow {
    /// A new window of `application`.
    pub fn new(application: &impl IsA<gtk::Application>) -> Self {
        glib::Object::builder().property("application", application.as_ref()).build()
    }

    /// Sets what the window shows (its `content`, below its dialogs).
    pub fn set_content(&self, content: Option<&impl IsA<gtk::Widget>>) {
        set_content(self.upcast_ref(), content.map(|c| c.as_ref()));
    }

    /// See [`set_content`](Self::set_content).
    pub fn content(&self) -> Option<gtk::Widget> {
        content(self.upcast_ref())
    }

    /// Whether this is libadwaita's application window (otherwise GTK's: libadwaita
    /// isn't in the process).
    pub fn is_adwaita(&self) -> bool {
        self.type_().parent().is_some_and(|p| p.name() == "AdwApplicationWindow")
    }
}
