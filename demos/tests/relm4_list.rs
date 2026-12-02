//! `ListAnimator` on relm4's `TypedListView`: the animator wraps the typed view's list view
//! model, and relm4's own operations (insert, remove, filters, which swap the selection
//! model's model) animate. Own `main` (`harness = false`); skipped without a display; fails
//! on any GTK warning or critical.

use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use gtk_smth::{ListAnimator, ListAnimatorModel};
use relm4::typed_view::list::{RelmListItem, TypedListView};

#[derive(Debug)]
struct Row(u32);

impl RelmListItem for Row {
    type Root = gtk::Box;
    type Widgets = gtk::Label;

    fn setup(_: &gtk::ListItem) -> (gtk::Box, gtk::Label) {
        let row = gtk::Box::builder().height_request(40).build();
        let label = gtk::Label::new(None);
        row.append(&label);
        (row, label)
    }

    fn bind(&mut self, label: &mut gtk::Label, _: &mut gtk::Box) {
        label.set_label(&format!("Row {}", self.0));
    }
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn next_frame(widget: &impl IsA<gtk::Widget>) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    widget.queue_draw();
    wait_for("a frame", || clock.frame_counter() > start + 1);
}

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn typed_list_view_animates() {
    let mut typed: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    typed.extend_from_iter((0..300).map(Row));
    let scrolled = gtk::ScrolledWindow::builder().child(&typed.view).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&typed.view));
    let window = gtk::Window::builder().child(&animator).default_width(300).default_height(400).build();
    window.present();
    wait_for("rows", || typed.view.first_child().is_some() && typed.view.height() > 0);
    wait_for("idle", || !animator.is_animating());
    let model = animator.animator_model().unwrap();
    assert!(typed.view.model().is_some_and(|m| m.is::<ListAnimatorModel>()));
    assert_eq!(model.model().unwrap(), typed.selection_model.clone().upcast::<gio::ListModel>());

    // relm4's remove: a picture fades, the rows below move up.
    let fifth = model.item(5).unwrap();
    typed.remove(2);
    next_frame(&window);
    assert_eq!(animator.n_ghosts(), 1);
    let (drawn, base) = animator.row_rects(&fifth).unwrap();
    assert!(drawn.y > base.y + 20.0, "{drawn:?} → {base:?}");
    wait_for("settled", || !animator.is_animating() && animator.n_ghosts() == 0);

    // relm4's insert: grows in.
    typed.insert(1, Row(1000));
    next_frame(&window);
    let new = model.item(1).unwrap();
    assert!(animator.row_widget(&new).unwrap().opacity() < 1.0);
    wait_for("settled", || !animator.is_animating() && animator.n_ghosts() == 0);

    // A filter: relm4 gives the selection model a new model; the wrapper stays and the
    // filtered rows fade.
    typed.add_filter(|r| r.0 % 2 == 0);
    next_frame(&window);
    assert!(typed.view.model().is_some_and(|m| m.is::<ListAnimatorModel>()), "the wrapper survives the new model");
    assert!(animator.n_ghosts() > 3, "odd rows fade: {}", animator.n_ghosts());
    wait_for("settled", || !animator.is_animating() && animator.n_ghosts() == 0);

    // The selection is relm4's.
    typed.selection_model.set_selected(3);
    assert!(model.is_selected(3));
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the relm4 list test");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    typed_list_view_animates();
    let complaints = LOGGED.lock().unwrap().clone();
    assert!(complaints.is_empty(), "complaints: {complaints:?}");
    println!("test typed_list_view_animates ... ok");
}
