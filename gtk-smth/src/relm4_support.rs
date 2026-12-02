//! relm4 support: `AnimatedContainer` as a factory parent, so a `FactoryVecDeque` can drive it.
//!
//! The factory's order becomes the layout order (inserts and moves animate, removals fade
//! out), and the factory "position" is the child's `ChildLayout` (span, featured), the same
//! way `gtk::Grid` uses `GridPosition`. Like `gtk::FlowBox` returns its `FlowBoxChild`,
//! the returned widget is the `AnimatedContainerItem` holding the component's root. relm4 only
//! re-sends positions when the order changes, so a component that changes its own span
//! sets it on its item (the root's parent) from `update_with_view` (see `tiles-relm4`).

use gtk::prelude::*;
use relm4::factory::FactoryView;

use crate::animated_container::{AnimatedContainer, AnimatedContainerItem, ChildLayout};

impl FactoryView for AnimatedContainer {
    type ReturnedWidget = AnimatedContainerItem;
    type Children = gtk::Widget;
    type Position = ChildLayout;

    fn factory_remove(&self, widget: &Self::ReturnedWidget) {
        self.remove(widget);
    }

    fn factory_append(&self, widget: impl AsRef<Self::Children>, position: &ChildLayout) -> Self::ReturnedWidget {
        self.append(widget.as_ref(), *position).expect("factory widgets have no parent")
    }

    fn factory_prepend(&self, widget: impl AsRef<Self::Children>, position: &ChildLayout) -> Self::ReturnedWidget {
        self.prepend(widget.as_ref(), *position).expect("factory widgets have no parent")
    }

    fn factory_insert_after(
        &self,
        widget: impl AsRef<Self::Children>,
        position: &ChildLayout,
        other: &Self::ReturnedWidget,
    ) -> Self::ReturnedWidget {
        self.insert_after(widget.as_ref(), *position, Some(other)).expect("factory widgets have no parent")
    }

    fn returned_widget_to_child(returned_widget: &Self::ReturnedWidget) -> Self::Children {
        returned_widget.child().unwrap_or_else(|| returned_widget.clone().upcast())
    }

    fn factory_move_after(&self, widget: &Self::ReturnedWidget, other: &Self::ReturnedWidget) {
        self.move_after(widget, Some(other));
    }

    fn factory_move_start(&self, widget: &Self::ReturnedWidget) {
        self.move_after(widget, None::<&gtk::Widget>);
    }

    fn factory_update_position(&self, widget: &Self::ReturnedWidget, position: &ChildLayout) {
        widget.set_child_layout(*position);
    }
}
