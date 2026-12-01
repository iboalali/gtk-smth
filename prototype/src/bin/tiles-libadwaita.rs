//! The tile demo with stock libadwaita: one `AdwSpringAnimation` per tile edge in a `gtk::Fixed`.

fn main() -> gtk::glib::ExitCode {
    gtk_animation_prototype::demo::run(gtk_animation_prototype::demo::Variant::Libadwaita)
}
