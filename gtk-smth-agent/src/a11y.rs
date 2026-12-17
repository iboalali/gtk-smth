//! GTK's accessible attributes of an object, read in-process.
//!
//! `GtkAccessible` has no getter for its properties, states or relations, but GTK's
//! public test functions read them: `gtk_test_accessible_has_property` says whether one
//! is set, and `gtk_test_accessible_check_property` compares it with a value and returns
//! the real value as text when they differ. Given a value it can't have, it always
//! returns the real one. A reference list (labelled-by) comes out as
//! `GtkLabel<0x…> GtkLabel<0x…>`: each object's type and address, which are matched
//! against the objects of the window.

use std::ffi::{CStr, c_char};

use gtk::glib::translate::{IntoGlib, ToGlibPtr};
use gtk::{glib, prelude::*};

/// Something no label is.
const NEVER: &CStr = c"\u{1}gtk-smth-agent: never a value";

fn take_string(p: *mut c_char) -> Option<String> {
    if p.is_null() {
        return None;
    }
    // SAFETY: GTK returns a newly allocated, NUL-terminated string (transfer full).
    unsafe {
        let s = CStr::from_ptr(p).to_string_lossy().into_owned();
        glib::ffi::g_free(p.cast());
        Some(s)
    }
}

/// A string property (label, description, placeholder, value text), if set.
pub fn string_property(
    a: &impl IsA<gtk::Accessible>,
    property: gtk::AccessibleProperty,
) -> Option<String> {
    let a = a.as_ref();
    // SAFETY: valid accessible and property; a string property takes one `const char *`.
    unsafe {
        if gtk::ffi::gtk_test_accessible_has_property(a.to_glib_none().0, property.into_glib()) == 0
        {
            return None;
        }
        take_string(gtk::ffi::gtk_test_accessible_check_property(
            a.to_glib_none().0,
            property.into_glib(),
            NEVER.as_ptr(),
        ))
    }
}

/// A number property (value now, min, max), if set, as GTK prints it (`%g`). Probed
/// with NaN, which equals nothing.
pub fn number_property(
    a: &impl IsA<gtk::Accessible>,
    property: gtk::AccessibleProperty,
) -> Option<String> {
    let a = a.as_ref();
    // SAFETY: valid accessible and property; a number property takes one `double`.
    unsafe {
        if gtk::ffi::gtk_test_accessible_has_property(a.to_glib_none().0, property.into_glib()) == 0
        {
            return None;
        }
        take_string(gtk::ffi::gtk_test_accessible_check_property(
            a.to_glib_none().0,
            property.into_glib(),
            f64::NAN,
        ))
    }
}

/// A state, if set: `"true"`, `"false"`, `"mixed"` (tristates) or GTK's text for other
/// values. Probed with `false` (0), which every boolean and tristate state takes.
pub fn state(a: &impl IsA<gtk::Accessible>, state: gtk::AccessibleState) -> Option<String> {
    let a = a.as_ref();
    // SAFETY: valid accessible and state; boolean and tristate states take one `int`.
    unsafe {
        if gtk::ffi::gtk_test_accessible_has_state(a.to_glib_none().0, state.into_glib()) == 0 {
            return None;
        }
        let r = gtk::ffi::gtk_test_accessible_check_state(
            a.to_glib_none().0,
            state.into_glib(),
            0 as std::ffi::c_int,
        );
        Some(take_string(r).unwrap_or_else(|| "false".into()))
    }
}

/// Whether a boolean or tristate state is set to true (or mixed).
pub fn state_on(a: &impl IsA<gtk::Accessible>, s: gtk::AccessibleState) -> Option<bool> {
    state(a, s).map(|v| v != "false" && v != "undefined")
}

/// The addresses of the objects in a reference-list relation (labelled-by,
/// described-by), if set.
pub fn relation_addresses(
    a: &impl IsA<gtk::Accessible>,
    relation: gtk::AccessibleRelation,
) -> Option<Vec<usize>> {
    let a = a.as_ref();
    // SAFETY: valid accessible and relation; a reference list takes a NULL-terminated
    // list of accessibles (here empty: it never equals a set relation's list).
    let text = unsafe {
        if gtk::ffi::gtk_test_accessible_has_relation(a.to_glib_none().0, relation.into_glib()) == 0
        {
            return None;
        }
        take_string(gtk::ffi::gtk_test_accessible_check_relation(
            a.to_glib_none().0,
            relation.into_glib(),
            std::ptr::null::<c_char>(),
        ))?
    };
    Some(
        text.split_whitespace()
            .filter_map(|t| {
                let hex = t.split_once("<0x")?.1.strip_suffix('>')?;
                usize::from_str_radix(hex, 16).ok()
            })
            .collect(),
    )
}

/// The nick of an accessible role (`button`, `toggle-button`, `list-item`, …).
pub fn role_nick(role: gtk::AccessibleRole) -> String {
    let class = glib::EnumClass::new::<gtk::AccessibleRole>();
    class.value(role.into_glib()).map_or_else(
        || format!("{role:?}").to_lowercase(),
        |v| v.nick().to_string(),
    )
}
