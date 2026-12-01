//! Layout animation prototype for GTK4: `AnimatedLayout` (animates children to wherever a
//! layout function puts them), `FastLabel` (text that re-wraps cheaply), and a tile demo
//! that runs either on stock libadwaita animations or on `AnimatedLayout`.

pub mod animated_layout;
pub mod animated_layout_item;
pub mod demo;
pub mod fast_label;
pub mod layouts;
pub mod record;
pub mod relm4_support;
pub mod spring;
pub mod stats;
