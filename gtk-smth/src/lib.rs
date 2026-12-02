//! Layout animation for GTK4: `AnimatedLayout` (a container that animates its children to
//! wherever its layout puts them), the pluggable layouts (`AnimatedLayoutManager` and the
//! built-in ones), the springs, and `FastLabel` (text that re-wraps cheaply).

pub(crate) mod a11y;
pub mod animated_layout;
pub mod animated_layout_item;
pub mod fast_label;
pub mod flow;
pub mod layout_manager;
pub mod layouts;
pub mod pane_layout;
#[cfg(feature = "relm4")]
pub mod relm4_support;
pub mod spring;
pub mod tile_layouts;
