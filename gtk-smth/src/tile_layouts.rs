//! The built-in tile layouts, written on the public `AnimatedLayoutManager` interface
//! like any app's own layout:
//!
//! - `GridLayout`: cells in equal columns and rows alike (every row as tall as the
//!   tallest needs); children span cells (`column-span`, `row-span` on their items),
//!   first-fit packing. What `AnimatedContainer` always did.
//! - `ListLayout`: one child per row, full width.
//! - `MasonryLayout`: equal columns, each child as tall as its content, in the shortest
//!   column.
//! - `FeaturedLayout`: the featured children (`featured` on their items, or the first)
//!   full width and large on top, the rest in a grid.
//! - `FlowLayout`: `GtkFlowBox`'s lines exactly (each line sized on its own), see
//!   `flow.rs`; horizontal or vertical.
//!
//! The first four share their settings through `TileLayout` (`columns`,
//! `min-children-per-line`, `max-children-per-line`, `homogeneous`, `row-spacing`,
//! `column-spacing`) and the arithmetic in `layouts.rs`, which the libadwaita demo uses
//! too. Settings live on the layout object, not on the container: an app that switches
//! between layouts keeps one object per layout (or sets the settings on the new one).

use std::cell::Cell;

use gtk::{glib, prelude::*, subclass::prelude::*};

use crate::flow::{self, FlowChildren, FlowConfig};
use crate::layout_manager::{
    AnimatedLayoutManager, AnimatedLayoutManagerExt, AnimatedLayoutManagerImpl, Arrangement, LayoutChildren, LayoutFeatures,
};
use crate::layouts::{self, Columns, TileLayoutKind};

mod tile_imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::TileLayout)]
    pub struct TileLayout {
        pub(crate) kind: Cell<TileLayoutKind>,
        /// Number of columns (not List). 0: as many as fit, between
        /// `min-children-per-line` and `max-children-per-line` (like `GtkFlowBox`).
        #[property(get, set = Self::set_columns, minimum = 0, maximum = 64, default = 4, explicit_notify)]
        pub(super) columns: Cell<u32>,
        /// With `columns` 0: the fewest columns, like `GtkFlowBox:min-children-per-line`.
        /// Setting it sets `columns` to 0.
        #[property(get, set = Self::set_min_children_per_line, minimum = 0, maximum = 64, default = 0, explicit_notify)]
        pub(super) min_children_per_line: Cell<u32>,
        /// With `columns` 0: the most columns, like `GtkFlowBox:max-children-per-line`.
        /// Setting it sets `columns` to 0.
        #[property(get, set = Self::set_max_children_per_line, minimum = 1, maximum = 64, default = layouts::DEFAULT_MAX_CHILDREN_PER_LINE, explicit_notify)]
        pub(super) max_children_per_line: Cell<u32>,
        /// Every child the same size, like `GtkFlowBox:homogeneous`: List rows, Masonry
        /// and the featured children of Featured. Grid is homogeneous either way.
        #[property(get, set = Self::set_homogeneous, default = false, explicit_notify)]
        pub(super) homogeneous: Cell<bool>,
        /// Space between rows. Changes animate.
        #[property(get, set = Self::set_row_spacing, minimum = 0, maximum = 10000, default = 12, explicit_notify)]
        pub(super) row_spacing: Cell<u32>,
        /// Space between columns. Changes animate.
        #[property(get, set = Self::set_column_spacing, minimum = 0, maximum = 10000, default = 12, explicit_notify)]
        pub(super) column_spacing: Cell<u32>,
    }

    impl Default for TileLayout {
        fn default() -> Self {
            Self {
                kind: Cell::new(TileLayoutKind::Grid),
                columns: Cell::new(4),
                min_children_per_line: Cell::new(0),
                max_children_per_line: Cell::new(layouts::DEFAULT_MAX_CHILDREN_PER_LINE),
                homogeneous: Cell::new(false),
                row_spacing: Cell::new(layouts::SPACING as u32),
                column_spacing: Cell::new(layouts::SPACING as u32),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for TileLayout {
        const NAME: &'static str = "SmthTileLayout";
        const ABSTRACT: bool = true;
        type Type = super::TileLayout;
        type ParentType = AnimatedLayoutManager;
    }

    #[glib::derived_properties]
    impl ObjectImpl for TileLayout {}

    impl TileLayout {
        fn set_columns(&self, columns: u32) {
            if self.columns.replace(columns) != columns {
                self.obj().layout_changed();
                self.obj().notify_columns();
            }
        }

        fn set_min_children_per_line(&self, n: u32) {
            let _guard = self.obj().freeze_notify();
            self.set_columns(0);
            if self.min_children_per_line.replace(n) != n {
                self.obj().layout_changed();
                self.obj().notify_min_children_per_line();
            }
        }

        fn set_max_children_per_line(&self, n: u32) {
            let n = n.max(1);
            let _guard = self.obj().freeze_notify();
            self.set_columns(0);
            if self.max_children_per_line.replace(n) != n {
                self.obj().layout_changed();
                self.obj().notify_max_children_per_line();
            }
        }

        fn set_homogeneous(&self, homogeneous: bool) {
            if self.homogeneous.replace(homogeneous) != homogeneous {
                self.obj().layout_changed();
                self.obj().notify_homogeneous();
            }
        }

        fn set_row_spacing(&self, spacing: u32) {
            if self.row_spacing.replace(spacing) != spacing {
                self.obj().layout_changed();
                self.obj().notify_row_spacing();
            }
        }

        fn set_column_spacing(&self, spacing: u32) {
            if self.column_spacing.replace(spacing) != spacing {
                self.obj().layout_changed();
                self.obj().notify_column_spacing();
            }
        }

        /// The settings, for `layouts`. The padding is the container's CSS, so 0 here.
        pub(crate) fn config(&self) -> layouts::Config {
            let columns = match self.columns.get() {
                0 => Columns::Fit { min: self.min_children_per_line.get(), max: self.max_children_per_line.get() },
                n => Columns::Fixed(n),
            };
            layouts::Config {
                kind: self.kind.get(),
                columns,
                homogeneous: self.homogeneous.get(),
                row_spacing: self.row_spacing.get() as f64,
                column_spacing: self.column_spacing.get() as f64,
                padding: 0.0,
            }
        }

        /// Each child's span and its minimum and natural width.
        fn inputs(children: &LayoutChildren) -> (Vec<layouts::ChildLayout>, Vec<layouts::SizeRange>) {
            (0..children.len())
                .map(|k| {
                    let item = children.item(k).child_layout();
                    let (min, nat) = children.plain(k, gtk::Orientation::Horizontal);
                    (item, (min as f64, nat as f64))
                })
                .unzip()
        }

        fn compute(&self, children: &LayoutChildren, width: f64) -> (Vec<crate::layout_manager::Rect>, f64) {
            let (items, widths) = Self::inputs(children);
            let height = |k: usize, w: f64| {
                let (min, nat) = children.measure(k, gtk::Orientation::Vertical, w as i32);
                (min as f64, nat as f64)
            };
            layouts::compute(&self.config(), &items, &widths, width, &height)
        }

        pub(crate) fn columns_at(&self, children: &LayoutChildren, width: f64) -> u32 {
            let (items, widths) = Self::inputs(children);
            layouts::columns_at(&self.config(), &items, &widths, width)
        }
    }

    impl AnimatedLayoutManagerImpl for TileLayout {
        fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
            let (items, widths) = Self::inputs(children);
            let (min_w, nat_w) = layouts::width_range(&self.config(), &items, &widths);
            match orientation {
                // The column count doesn't depend on the height.
                gtk::Orientation::Horizontal => (min_w.ceil() as i32, nat_w.ceil() as i32),
                _ if for_size >= 0 => {
                    let h = self.compute(children, for_size.max(min_w as i32) as f64).1.ceil() as i32;
                    (h, h)
                }
                _ => {
                    // No width given: the height at the natural width, like `GtkFlowBox`
                    // ("Return the height for the natural width"). The height at the
                    // minimum width would be taller, and GTK's windows measure their width
                    // for their current height, which mustn't be below this minimum.
                    let h = self.compute(children, nat_w).1.ceil() as i32;
                    (h, h)
                }
            }
        }

        fn allocate(&self, children: &LayoutChildren, width: i32, _height: i32) -> Arrangement {
            Arrangement::from_rects(self.compute(children, width as f64).0)
        }

        fn scroll_margins(&self) -> (f64, f64) {
            (self.column_spacing.get() as f64, self.row_spacing.get() as f64)
        }
    }
}

glib::wrapper! {
    /// The settings and arithmetic the tile layouts share (abstract).
    pub struct TileLayout(ObjectSubclass<tile_imp::TileLayout>) @extends AnimatedLayoutManager;
}

/// For subclasses of `TileLayout`.
pub trait TileLayoutImpl: AnimatedLayoutManagerImpl + ObjectSubclass<Type: IsA<TileLayout>> {}

unsafe impl<T: TileLayoutImpl> IsSubclassable<T> for TileLayout {}

impl TileLayout {
    /// Which arrangement this is.
    pub fn kind(&self) -> TileLayoutKind {
        self.imp().kind.get()
    }

    /// The number of columns in use now (`columns`, or what fits with `columns` 0; 1 in
    /// List), for the container it is set on (0 if none).
    pub fn columns_in_use(&self) -> u32 {
        let Some(container) = self.container() else { return 0 };
        container.with_layout_children(|children| self.imp().columns_at(children, container.width() as f64))
    }

    /// Copy `columns`, the children per line, `homogeneous` and the spacing from another
    /// tile layout (for apps that switch between them and keep the settings).
    pub fn copy_settings_from(&self, other: &TileLayout) {
        let _guard = self.freeze_notify();
        self.set_homogeneous(other.homogeneous());
        self.set_row_spacing(other.row_spacing());
        self.set_column_spacing(other.column_spacing());
        if other.columns() == 0 {
            self.set_min_children_per_line(other.min_children_per_line());
            self.set_max_children_per_line(other.max_children_per_line());
        }
        self.set_columns(other.columns());
    }
}

/// The shared settings on every tile layout (`GridLayout::new().set_columns(3)`).
pub trait TileLayoutExt: IsA<TileLayout> {
    /// This object as a [`TileLayout`].
    fn tile(&self) -> &TileLayout {
        self.upcast_ref::<TileLayout>()
    }
    /// `columns`: the column count; 0 fits as many as the width allows.
    fn columns(&self) -> u32 {
        self.tile().columns()
    }
    /// Sets `columns` (not List). 0: as many as fit, between the children per line.
    fn set_columns(&self, columns: u32) {
        self.tile().set_columns(columns);
    }
    /// `min-children-per-line`.
    fn min_children_per_line(&self) -> u32 {
        self.tile().min_children_per_line()
    }
    /// Sets `min-children-per-line` (and `columns` to 0).
    fn set_min_children_per_line(&self, n: u32) {
        self.tile().set_min_children_per_line(n);
    }
    /// `max-children-per-line`.
    fn max_children_per_line(&self) -> u32 {
        self.tile().max_children_per_line()
    }
    /// Sets `max-children-per-line` (and `columns` to 0).
    fn set_max_children_per_line(&self, n: u32) {
        self.tile().set_max_children_per_line(n);
    }
    /// `homogeneous`.
    fn homogeneous(&self) -> bool {
        self.tile().homogeneous()
    }
    /// Sets `homogeneous`: every child the same size (Grid is homogeneous either way).
    fn set_homogeneous(&self, homogeneous: bool) {
        self.tile().set_homogeneous(homogeneous);
    }
    /// `row-spacing`.
    fn row_spacing(&self) -> u32 {
        self.tile().row_spacing()
    }
    /// Sets `row-spacing`; the change animates.
    fn set_row_spacing(&self, spacing: u32) {
        self.tile().set_row_spacing(spacing);
    }
    /// `column-spacing`.
    fn column_spacing(&self) -> u32 {
        self.tile().column_spacing()
    }
    /// Sets `column-spacing`; the change animates.
    fn set_column_spacing(&self, spacing: u32) {
        self.tile().set_column_spacing(spacing);
    }
    /// See [`TileLayout::columns_in_use`].
    fn columns_in_use(&self) -> u32 {
        self.tile().columns_in_use()
    }
    /// Calls `f` when `columns` changes.
    fn connect_columns_notify<F: Fn(&TileLayout) + 'static>(&self, f: F) -> glib::SignalHandlerId {
        self.tile().connect_notify_local(Some("columns"), move |o, _| f(o.downcast_ref::<TileLayout>().expect("tile layout")))
    }
}

impl<O: IsA<TileLayout>> TileLayoutExt for O {}

/// One final class per arrangement: it only picks its `TileLayoutKind`.
macro_rules! tile_layout {
    ($name:ident, $module:ident, $type_name:literal, $kind:expr, $doc:literal) => {
        mod $module {
            use super::*;

            #[derive(Default)]
            pub struct $name;

            #[glib::object_subclass]
            impl ObjectSubclass for $name {
                const NAME: &'static str = $type_name;
                type Type = super::$name;
                type ParentType = TileLayout;
            }

            impl ObjectImpl for $name {
                fn constructed(&self) {
                    self.parent_constructed();
                    self.obj().upcast_ref::<TileLayout>().imp().kind.set($kind);
                }
            }

            impl AnimatedLayoutManagerImpl for $name {}
            impl TileLayoutImpl for $name {}
        }

        glib::wrapper! {
            #[doc = $doc]
            pub struct $name(ObjectSubclass<$module::$name>) @extends TileLayout, AnimatedLayoutManager;
        }

        impl Default for $name {
            fn default() -> Self {
                glib::Object::new()
            }
        }

        impl $name {
            /// A layout with the default settings (4 columns, spacing 12).
            pub fn new() -> Self {
                Self::default()
            }
        }
    };
}

tile_layout!(GridLayout, grid_imp, "SmthGridLayout", TileLayoutKind::Grid, "Cells in equal columns, rows all alike; children span cells (first-fit packing).");
tile_layout!(ListLayout, list_imp, "SmthListLayout", TileLayoutKind::List, "One child per row, full width; taller children get taller rows.");
tile_layout!(MasonryLayout, masonry_imp, "SmthMasonryLayout", TileLayoutKind::Masonry, "Equal columns; each child as tall as its content, in the shortest column.");
tile_layout!(FeaturedLayout, featured_imp, "SmthFeaturedLayout", TileLayoutKind::Featured, "Featured children (or the first) full width on top, the rest in a grid.");

impl TileLayoutKind {
    /// A new layout object of this kind.
    pub fn create(self) -> AnimatedLayoutManager {
        match self {
            TileLayoutKind::Grid => GridLayout::new().upcast(),
            TileLayoutKind::List => ListLayout::new().upcast(),
            TileLayoutKind::Masonry => MasonryLayout::new().upcast(),
            TileLayoutKind::Featured => FeaturedLayout::new().upcast(),
        }
    }
}

/// `LayoutChildren` as `GtkFlowBox` children.
struct FlowAdapter<'a, 'b>(&'a LayoutChildren<'b>);

impl FlowChildren for FlowAdapter<'_, '_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    fn measure(&self, k: usize, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
        self.0.measure(k, orientation, for_size)
    }
}

mod flow_imp {
    use super::*;

    #[derive(glib::Properties)]
    #[properties(wrapper_type = super::FlowLayout)]
    pub struct FlowLayout {
        /// Horizontal (default): children flow left to right in rows. Vertical: top to
        /// bottom in columns (and the view scrolls sideways).
        #[property(get, set = Self::set_orientation, explicit_notify, builder(gtk::Orientation::Horizontal))]
        pub(super) orientation: Cell<gtk::Orientation>,
        /// Every child the same size, like `GtkFlowBox:homogeneous`.
        #[property(get, set = Self::set_homogeneous, default = false, explicit_notify)]
        pub(super) homogeneous: Cell<bool>,
        /// The fewest children per line, like `GtkFlowBox:min-children-per-line`.
        #[property(get, set = Self::set_min_children_per_line, minimum = 0, maximum = 64, default = 0, explicit_notify)]
        pub(super) min_children_per_line: Cell<u32>,
        /// The most children per line, like `GtkFlowBox:max-children-per-line`.
        #[property(get, set = Self::set_max_children_per_line, minimum = 1, maximum = 64, default = 7, explicit_notify)]
        pub(super) max_children_per_line: Cell<u32>,
        /// Space between lines (rows when horizontal), like `GtkFlowBox:row-spacing`.
        #[property(get, set = Self::set_row_spacing, minimum = 0, maximum = 10000, default = 0, explicit_notify)]
        pub(super) row_spacing: Cell<u32>,
        /// Space between children in a line, like `GtkFlowBox:column-spacing`.
        #[property(get, set = Self::set_column_spacing, minimum = 0, maximum = 10000, default = 0, explicit_notify)]
        pub(super) column_spacing: Cell<u32>,
        /// Children per line in the last arrangement.
        pub(super) per_line: Cell<u32>,
    }

    impl Default for FlowLayout {
        /// `GtkFlowBox`'s defaults.
        fn default() -> Self {
            Self {
                orientation: Cell::new(gtk::Orientation::Horizontal),
                homogeneous: Cell::new(false),
                min_children_per_line: Cell::new(0),
                max_children_per_line: Cell::new(7),
                row_spacing: Cell::new(0),
                column_spacing: Cell::new(0),
                per_line: Cell::new(0),
            }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for FlowLayout {
        const NAME: &'static str = "SmthFlowLayout";
        type Type = super::FlowLayout;
        type ParentType = AnimatedLayoutManager;
    }

    #[glib::derived_properties]
    impl ObjectImpl for FlowLayout {}

    macro_rules! setter {
        ($fn:ident, $field:ident, $notify:ident, $t:ty) => {
            fn $fn(&self, value: $t) {
                if self.$field.replace(value) != value {
                    self.obj().layout_changed();
                    self.obj().$notify();
                }
            }
        };
    }

    impl FlowLayout {
        setter!(set_orientation, orientation, notify_orientation, gtk::Orientation);
        setter!(set_homogeneous, homogeneous, notify_homogeneous, bool);
        setter!(set_min_children_per_line, min_children_per_line, notify_min_children_per_line, u32);
        setter!(set_row_spacing, row_spacing, notify_row_spacing, u32);
        setter!(set_column_spacing, column_spacing, notify_column_spacing, u32);

        fn set_max_children_per_line(&self, n: u32) {
            let n = n.max(1);
            if self.max_children_per_line.replace(n) != n {
                self.obj().layout_changed();
                self.obj().notify_max_children_per_line();
            }
        }

        /// The settings; alignment is the container's `halign` and `valign`, as in
        /// `GtkFlowBox`.
        fn config(&self, children: &LayoutChildren) -> FlowConfig {
            let container = children.container();
            FlowConfig {
                orientation: self.orientation.get(),
                homogeneous: self.homogeneous.get(),
                min_children_per_line: self.min_children_per_line.get(),
                max_children_per_line: self.max_children_per_line.get(),
                row_spacing: self.row_spacing.get() as i32,
                column_spacing: self.column_spacing.get() as i32,
                halign: container.halign(),
                valign: container.valign(),
            }
        }
    }

    impl AnimatedLayoutManagerImpl for FlowLayout {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            // GtkFlowBox asks its only child; without the children here, decide by the
            // orientation (what GtkFlowBox does with two children or more).
            match self.orientation.get() {
                gtk::Orientation::Horizontal => gtk::SizeRequestMode::HeightForWidth,
                _ => gtk::SizeRequestMode::WidthForHeight,
            }
        }

        fn measure(&self, children: &LayoutChildren, orientation: gtk::Orientation, for_size: i32) -> (i32, i32) {
            flow::measure(&self.config(children), &FlowAdapter(children), orientation, for_size)
        }

        fn allocate(&self, children: &LayoutChildren, width: i32, height: i32) -> Arrangement {
            let (rects, per_line) = flow::allocate(&self.config(children), &FlowAdapter(children), width, height, false);
            self.per_line.set(per_line.max(0) as u32);
            Arrangement::from_rects(rects)
        }

        fn orientation(&self) -> gtk::Orientation {
            // Lines stack across the flow direction: that is where the view scrolls.
            match self.orientation.get() {
                gtk::Orientation::Horizontal => gtk::Orientation::Vertical,
                _ => gtk::Orientation::Horizontal,
            }
        }

        fn features(&self) -> LayoutFeatures {
            // GtkFlowBox has no spans.
            LayoutFeatures::all() - LayoutFeatures::SPANS
        }

        fn scroll_margins(&self) -> (f64, f64) {
            (self.column_spacing.get() as f64, self.row_spacing.get() as f64)
        }
    }
}

glib::wrapper! {
    /// `GtkFlowBox`'s lines: each line sized on its own, children aligned in columns as wide
    /// as the widest child in them (or all alike with `homogeneous`). Ported from GTK 4.22.
    pub struct FlowLayout(ObjectSubclass<flow_imp::FlowLayout>) @extends AnimatedLayoutManager;
}

impl Default for FlowLayout {
    fn default() -> Self {
        glib::Object::new()
    }
}

impl FlowLayout {
    /// A flow layout with `GtkFlowBox`'s defaults.
    pub fn new() -> Self {
        Self::default()
    }

    /// Children per line in the last arrangement, like `GtkFlowBox`'s internal count.
    pub fn children_per_line(&self) -> u32 {
        self.imp().per_line.get()
    }
}
