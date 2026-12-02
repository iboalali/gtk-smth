//! Layout animation prototype for GTK4: `AnimatedLayout` (a container that animates its
//! children to wherever its layout puts them), the pluggable layouts
//! (`AnimatedLayoutManager` and the built-in ones), `FastLabel` (text that re-wraps
//! cheaply), and a tile demo that runs either on stock libadwaita animations or on
//! `AnimatedLayout`.

pub(crate) mod a11y;
pub mod animated_layout;
pub mod animated_layout_item;
pub mod demo;
pub mod fast_label;
pub mod flow;
pub mod layout_manager;
pub mod layouts;
pub mod pane_layout;
pub mod record;
pub mod relm4_support;
pub mod spring;
pub mod stats;
pub mod tile_layouts;
