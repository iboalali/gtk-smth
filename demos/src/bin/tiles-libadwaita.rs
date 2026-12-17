//! The tile demo with stock libadwaita: one `AdwSpringAnimation` per tile edge in a `gtk::Fixed`.

fn main() -> gtk::glib::ExitCode {
    gtk_smth_demos::start_agent();
    gtk_smth_demos::demo::run(gtk_smth_demos::demo::Variant::Libadwaita)
}
