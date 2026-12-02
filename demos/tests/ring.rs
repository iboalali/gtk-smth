//! The tiles-prototype demo's own layout, `RadialLayout`, in a real `AnimatedLayout`: it is
//! written outside the library with nothing but its public interface. GTK runs on the main
//! thread, so this test has its own `main` (`harness = false`). Without a display it is
//! skipped; it fails on any GTK warning or critical.

use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use gtk_smth::animated_layout::{AnimatedLayout, ChildLayout};
use gtk_smth::layout_manager::AnimatedLayoutManager;

fn block(w: i32, h: i32) -> gtk::Widget {
    gtk::Box::builder().width_request(w).height_request(h).build().upcast()
}

fn span(columns: u32, rows: u32) -> ChildLayout {
    ChildLayout { columns, rows, featured: false }
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[path = "../src/bin/tiles-prototype/radial.rs"]
#[allow(dead_code)]
mod radial;

fn the_demos_own_layout() {
    // The tiles-prototype demo's `RadialLayout`, written with the public interface only.
    let layout = AnimatedLayout::new();
    let ring = radial::RadialLayout::new();
    layout.set_layout(ring.upcast_ref::<AnimatedLayoutManager>());
    layout.set_selection_mode(gtk::SelectionMode::Multiple);
    let children: Vec<gtk::Widget> = (0..8).map(|_| block(80, 60)).collect();
    for c in &children {
        layout.append(c, span(1, 1));
    }
    let window = gtk::Window::builder().child(&layout).build();
    window.present();
    wait_for("allocation", || layout.width() > 0 && !layout.is_animating());
    let front = |l: &AnimatedLayout| (0..8).max_by_key(|&k| l.drawn_placement(&children[k]).unwrap().z).unwrap();
    assert_eq!(front(&layout), 0);
    // Selecting a child turns the ring: it comes to the front, sharp and full size.
    layout.select_child(&layout.item_for(&children[5]).unwrap());
    wait_for("turning", || front(&layout) == 5);
    wait_for("settling", || !layout.is_animating());
    let p = layout.drawn_placement(&children[5]).unwrap();
    assert!((p.opacity - 1.0).abs() < 0.01 && (p.transform.scale_x - 1.0).abs() < 0.01, "{p:?}");
    // The one opposite is small, faint and at the back.
    let back = layout.drawn_placement(&children[1]).unwrap();
    assert!(back.opacity < 0.4 && back.transform.scale_x < 0.6, "{back:?}");
    // With several selected, the newly selected one comes to the front.
    layout.select_child(&layout.item_for(&children[2]).unwrap());
    wait_for("turning to the newly selected", || front(&layout) == 2);
    assert_eq!(layout.selected_children().len(), 2);
    assert!(ring.radius() > 0.0);
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the ring test");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    the_demos_own_layout();
    let complaints = LOGGED.lock().unwrap().clone();
    assert!(complaints.is_empty(), "GTK complained: {complaints:?}");
    println!("test the_demos_own_layout ... ok");
}
