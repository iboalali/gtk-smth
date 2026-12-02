//! Changing a widget's accessible role while it is shown.
//!
//! A layout decides the accessible roles of `AnimatedContainer` and its items, and layouts
//! can be swapped at run time. GTK 4.22 fixes a widget's role once its accessible object
//! (its `GtkATContext`) has been realized, which happens as soon as assistive technology
//! may see it: `gtk_widget_set_accessible_role` then refuses with a critical
//! (`gtkwidget.c`), and there is no public way to unrealize or copy a context. A widget
//! that isn't in a window has an unrealized context, and there the role is set normally.
//!
//! For a widget in a window, the widget gets a new `GtkATContext` with the new role,
//! handed out through the `GtkAccessible` `get_at_context` virtual method (both widget
//! types override it to ask here first):
//!
//! 1. the current context is marked hidden, so AT-SPI clients hear that the old object
//!    left (`children-changed::remove` on the parent);
//! 2. a new context is created (`gtk_at_context_create`) and the old replacement, if
//!    any, disposed, which takes it off the bus;
//! 3. the widget's own accessible state is set again on the new context (the caller's
//!    `reapply`: selection, hidden, positions, ...);
//! 4. the new context is realized by briefly naming its parent
//!    (`gtk_accessible_set_accessible_parent`, which realizes a context whose parent is
//!    realized, then cleared again so sibling order comes from the widget tree), and
//!    marked shown, so clients hear that the new object arrived.
//!
//! What can't be carried over: accessible properties an app set on the container (or
//! an item) itself, such as a label, since GTK has no getter for them. Set them again
//! after swapping to a layout with another role (`notify::accessible-role` is emitted).
//! When the widget leaves its window GTK unrealizes its own context, so the replacement
//! is dropped and the role set on GTK's context, which keeps what the app set on it.

use gtk::prelude::*;

const KEY: &str = "proto-animated-layout-at-context";

/// The replacement context of `widget`, if it has one.
pub(crate) fn context_override(widget: &gtk::Widget) -> Option<gtk::ATContext> {
    // SAFETY: only this module sets the key, always to an `ATContext`.
    unsafe { widget.data::<gtk::ATContext>(KEY).map(|p| p.as_ref().clone()) }
}

fn take_override(widget: &gtk::Widget) -> Option<gtk::ATContext> {
    // SAFETY: as above.
    unsafe { widget.steal_data::<gtk::ATContext>(KEY) }
}

fn dispose(context: gtk::ATContext) {
    // Disposing unrealizes it: AT-SPI forgets the object.
    // SAFETY: the context belongs to this module; nothing else uses it afterwards (the
    // widget hands out its next context from now on).
    unsafe { context.run_dispose() };
}

/// Give `widget` the accessible `role` (see the module docs). `reapply` sets the widget's
/// own accessible state again, on the new context.
pub(crate) fn set_role(widget: &gtk::Widget, role: gtk::AccessibleRole, shown: bool, reapply: &dyn Fn()) {
    if widget.root().is_none() {
        if let Some(old) = take_override(widget) {
            dispose(old);
        }
        widget.set_property("accessible-role", role);
        return;
    }
    let Some(context) = gtk::ATContext::create(role, widget, &widget.display()) else { return };
    // The old object leaves.
    widget.update_state(&[gtk::accessible::State::Hidden(true)]);
    let old = take_override(widget);
    // SAFETY: see `context_override`.
    unsafe { widget.set_data(KEY, context) };
    if let Some(old) = old {
        dispose(old);
    }
    reapply();
    // Realize it (if its parent's is) by naming the parent, then let the widget tree
    // answer parent and siblings again.
    if let Some(parent) = widget.parent() {
        widget.set_accessible_parent(Some(&parent), widget.next_sibling().as_ref());
        widget.set_accessible_parent(None::<&gtk::Accessible>, None::<&gtk::Accessible>);
    }
    // The new object arrives.
    widget.update_state(&[gtk::accessible::State::Hidden(!shown)]);
    widget.notify("accessible-role");
}

/// The widget left its window: GTK unrealized its own context, so drop the replacement
/// and put the role on GTK's.
pub(crate) fn unrooted(widget: &gtk::Widget, role: gtk::AccessibleRole) {
    if let Some(old) = take_override(widget) {
        dispose(old);
        widget.set_property("accessible-role", role);
    }
}

/// The widget goes away.
pub(crate) fn forget(widget: &gtk::Widget) {
    if let Some(old) = take_override(widget) {
        dispose(old);
    }
}
