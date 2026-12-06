//! What the library knows of libadwaita without linking it: types by name (or by their
//! `get_type` function, found in the process), and a few public functions looked up the
//! same way. An app that doesn't use libadwaita finds none of them, and what needs them
//! does nothing.

use gtk::{glib, prelude::*};

/// A function of the libraries loaded in the process, by its name (ending in a nul).
#[cfg(target_os = "linux")]
pub(crate) fn lookup(name: &str) -> Option<*mut std::ffi::c_void> {
    debug_assert!(name.ends_with('\0'));
    unsafe extern "C" {
        fn dlsym(handle: *mut std::ffi::c_void, symbol: *const std::ffi::c_char) -> *mut std::ffi::c_void;
    }
    // SAFETY: `RTLD_DEFAULT` (a null handle on Linux) and a nul-terminated name.
    let f = unsafe { dlsym(std::ptr::null_mut(), name.as_ptr().cast()) };
    (!f.is_null()).then_some(f)
}

#[cfg(not(target_os = "linux"))]
pub(crate) fn lookup(_name: &str) -> Option<*mut std::ffi::c_void> {
    None
}

/// A type by its name, if it is registered.
pub(crate) fn type_named(name: &str) -> Option<glib::Type> {
    glib::Type::from_name(name)
}

/// A libadwaita type by its name, registered first through its `get_type` function if
/// the library is loaded but hasn't made the type yet (`getter` ends in a nul).
pub(crate) fn adw_type(name: &str, getter: &str) -> Option<glib::Type> {
    if let Some(t) = type_named(name) {
        return Some(t);
    }
    type GetType = unsafe extern "C" fn() -> glib::ffi::GType;
    let f = lookup(getter)?;
    // SAFETY: a libadwaita `*_get_type` function: no arguments, returns a GType.
    let t = unsafe { std::mem::transmute::<*mut std::ffi::c_void, GetType>(f)() };
    // SAFETY: a GType the type system gave.
    let t: glib::Type = unsafe { glib::translate::from_glib(t) };
    (t.is_valid() && t.name() == name).then_some(t)
}

/// The `AdwDialog` (or a subclass: `AdwAlertDialog`, …) `widget` is in, if any.
pub(crate) fn dialog_of(widget: &gtk::Widget) -> Option<gtk::Widget> {
    widget.ancestor(type_named("AdwDialog")?)
}

/// How a dialog is shown: floating in the middle of the window, or as a sheet at its
/// bottom.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SheetKind {
    Floating,
    Bottom,
}

/// The sheet `widget` is shown in, in its dialog, and of which kind.
pub(crate) fn sheet_of(widget: &gtk::Widget, dialog: &gtk::Widget) -> Option<(gtk::Widget, SheetKind)> {
    let mut at = widget.parent();
    while let Some(w) = at {
        if &w == dialog {
            return None;
        }
        let name = w.type_().name();
        if name == "AdwFloatingSheet" {
            return Some((w, SheetKind::Floating));
        }
        if type_named("AdwBottomSheet").is_some_and(|t| w.type_().is_a(t)) {
            return Some((w, SheetKind::Bottom));
        }
        at = w.parent();
    }
    None
}

/// The sheet's own child that holds the dialog (CSS name `sheet`).
fn sheet_bin(sheet: &gtk::Widget) -> Option<gtk::Widget> {
    let mut child = sheet.first_child();
    while let Some(c) = child {
        if c.css_name() == "sheet" {
            return Some(c);
        }
        child = c.next_sibling();
    }
    None
}

/// libadwaita's floating sheet scales the dialog from this size to its own as it opens
/// (`MIN_SCALE` in `adw-floating-sheet.c`).
const FLOATING_MIN_SCALE: f64 = 0.8;

/// How far open the sheet is: 0 closed, 1 open, beyond 1 while its spring overshoots.
///
/// libadwaita keeps this to itself; what shows it:
/// - a floating sheet makes the dialog as opaque as it is open (up to 1) and scales it
///   from 0.8 to 1 with it (an allocation transform; not with reduced motion, which only
///   fades it);
/// - a bottom sheet is an `AdwSwipeable`, whose progress is public
///   (`adw_swipeable_get_progress`); without that function, its dimming is as opaque as
///   it is open.
pub(crate) fn openness(sheet: &gtk::Widget, kind: SheetKind) -> f64 {
    let Some(bin) = sheet_bin(sheet) else { return 0.0 };
    if !bin.is_child_visible() || !sheet.is_mapped() {
        return 0.0;
    }
    match kind {
        SheetKind::Floating => {
            // (The scale where there is one: GTK keeps a widget's opacity in 8 bits.)
            let faded = bin.opacity();
            match bin.compute_bounds(sheet) {
                Some(b) if bin.width() > 0 && ((b.width() as f64 / bin.width() as f64) - 1.0).abs() > 1e-6 => {
                    ((b.width() as f64 / bin.width() as f64) - FLOATING_MIN_SCALE) / (1.0 - FLOATING_MIN_SCALE)
                }
                _ => faded,
            }
        }
        SheetKind::Bottom => {
            type Progress = unsafe extern "C" fn(*mut glib::gobject_ffi::GObject) -> f64;
            static PROGRESS: std::sync::OnceLock<Option<Progress>> = std::sync::OnceLock::new();
            let progress = PROGRESS.get_or_init(|| {
                lookup("adw_swipeable_get_progress\0")
                    // SAFETY: libadwaita's function of this signature (`adw-swipeable.h`).
                    .map(|f| unsafe { std::mem::transmute::<*mut std::ffi::c_void, Progress>(f) })
            });
            match progress {
                // SAFETY: a live `AdwBottomSheet`, which implements `AdwSwipeable`.
                Some(progress) => unsafe { progress(glib::translate::ToGlibPtr::to_glib_none(sheet.upcast_ref::<glib::Object>()).0) },
                None => {
                    let mut child = sheet.first_child();
                    while let Some(c) = child {
                        if c.css_name() == "dimming" {
                            return c.opacity();
                        }
                        child = c.next_sibling();
                    }
                    1.0
                }
            }
        }
    }
}

/// Whether the sheet is open, or opening (its `open` property).
pub(crate) fn is_open(sheet: &gtk::Widget) -> bool {
    sheet.find_property("open").is_some() && sheet.property::<bool>("open")
}
