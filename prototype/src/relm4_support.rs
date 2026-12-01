//! relm4 support: `AnimatedLayout` as a factory parent, so a `FactoryVecDeque` can drive it.
//!
//! The factory's order becomes the layout order (inserts and moves animate), and the
//! factory "position" is the child's `ChildLayout` (span, featured), the same way
//! `gtk::Grid` uses `GridPosition`. relm4 only re-sends positions when the order changes,
//! so a component that changes its own span calls `AnimatedLayout::set_child_layout` on its
//! root from `update_with_view` (see `tiles-relm4`).

use relm4::factory::FactoryView;

use crate::animated_layout::{AnimatedLayout, ChildLayout};

impl FactoryView for AnimatedLayout {
    type ReturnedWidget = gtk::Widget;
    type Children = gtk::Widget;
    type Position = ChildLayout;

    fn factory_remove(&self, widget: &Self::ReturnedWidget) {
        self.remove(widget);
    }

    fn factory_append(&self, widget: impl AsRef<Self::Children>, position: &ChildLayout) -> Self::ReturnedWidget {
        let widget = widget.as_ref();
        self.append(widget, *position);
        widget.clone()
    }

    fn factory_prepend(&self, widget: impl AsRef<Self::Children>, position: &ChildLayout) -> Self::ReturnedWidget {
        let widget = widget.as_ref();
        self.insert_after(widget, *position, None);
        widget.clone()
    }

    fn factory_insert_after(
        &self,
        widget: impl AsRef<Self::Children>,
        position: &ChildLayout,
        other: &Self::ReturnedWidget,
    ) -> Self::ReturnedWidget {
        let widget = widget.as_ref();
        self.insert_after(widget, *position, Some(other));
        widget.clone()
    }

    fn returned_widget_to_child(returned_widget: &Self::ReturnedWidget) -> Self::Children {
        returned_widget.clone()
    }

    fn factory_move_after(&self, widget: &Self::ReturnedWidget, other: &Self::ReturnedWidget) {
        self.move_after(widget, Some(other));
    }

    fn factory_move_start(&self, widget: &Self::ReturnedWidget) {
        self.move_after(widget, None);
    }

    fn factory_update_position(&self, widget: &Self::ReturnedWidget, position: &ChildLayout) {
        self.set_child_layout(widget, *position);
    }
}
