//! The tile demo with the prototype `AnimatedContainer`, plus an app-side layout: the
//! drop-down's last entry is `RadialLayout` (radial.rs), written the way an app would
//! write its own layout, with nothing but the public `AnimatedLayoutManager` interface.

mod radial;

use gtk::prelude::*;

fn main() -> gtk::glib::ExitCode {
    gtk_smth_demos::start_agent();
    let extra = vec![("Ring (app's own)".to_string(), radial::RadialLayout::new().upcast())];
    gtk_smth_demos::demo::run_with_layouts(gtk_smth_demos::demo::Variant::Prototype, extra)
}
