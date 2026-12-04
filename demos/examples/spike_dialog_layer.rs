//! EXPERIMENT (throwaway spike for `shared-element-design.md`, not library code): where
//! can a flying element be drawn when one end is inside an `AdwDialog`?
//!
//! Three candidate layers each draw a bar across the middle of the window, where the
//! dialog will be:
//! - red: a wrapper around the window's content (what `TransitionLayer` is today);
//! - green: a wrapper inside the dialog's content, drawing outside its own allocation;
//! - blue: the window itself, a subclass of `AdwApplicationWindow` whose snapshot draws
//!   the bar after the parent's (dialogs included).
//!
//! Each frame the window's snapshot also prints the dialog content's bounds in the window
//! (`compute_bounds`), to see whether the dialog's open animation (a scale on the sheet's
//! allocation) can be measured, and whether the dialog shares the window's `GtkNative`.
//! `SPIKE_CAPTURE=<dir>` saves PNGs before and after the dialog opens.

use std::cell::RefCell;

use adw::prelude::*;
use adw::subclass::prelude::*;
use gtk::{gdk, glib, graphene};

fn bar(snapshot: &gtk::Snapshot, rgba: (f32, f32, f32), y: f32, from: &gtk::Widget, to_window: bool) {
    // A bar at window y, 1000 px wide from x 140, in `from`'s coordinates.
    let (dx, dy) = if to_window {
        (0.0, 0.0)
    } else {
        let root = from.root().unwrap();
        let p = root.compute_point(from, &graphene::Point::new(0.0, 0.0)).unwrap_or(graphene::Point::new(0.0, 0.0));
        (p.x(), p.y())
    };
    snapshot.append_color(&gdk::RGBA::new(rgba.0, rgba.1, rgba.2, 1.0), &graphene::Rect::new(140.0 + dx, y + dy, 1000.0, 30.0));
}

mod probe {
    use super::*;

    #[derive(Default)]
    pub struct Probe {
        pub child: RefCell<Option<gtk::Widget>>,
        pub colour: std::cell::Cell<(f32, f32, f32)>,
        pub y: std::cell::Cell<f32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Probe {
        const NAME: &'static str = "SpikeDialogProbe";
        type Type = super::Probe;
        type ParentType = gtk::Widget;
        fn class_init(klass: &mut Self::Class) {
            klass.set_layout_manager_type::<gtk::BinLayout>();
        }
    }
    impl ObjectImpl for Probe {
        fn dispose(&self) {
            if let Some(c) = self.child.take() {
                c.unparent();
            }
        }
    }
    impl WidgetImpl for Probe {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            if let Some(c) = self.child.borrow().as_ref() {
                obj.snapshot_child(c, snapshot);
            }
            bar(snapshot, self.colour.get(), self.y.get(), obj.upcast_ref(), false);
        }
    }
}

glib::wrapper! {
    pub struct Probe(ObjectSubclass<probe::Probe>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Probe {
    fn new(child: &impl IsA<gtk::Widget>, colour: (f32, f32, f32), y: f32) -> Self {
        let p: Probe = glib::Object::new();
        child.set_parent(&p);
        p.imp().child.replace(Some(child.clone().upcast()));
        p.imp().colour.set(colour);
        p.imp().y.set(y);
        p
    }
}

mod window {
    use super::*;

    #[derive(Default)]
    pub struct Window {
        pub watch: RefCell<Option<gtk::Widget>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Window {
        const NAME: &'static str = "SpikeDialogWindow";
        type Type = super::Window;
        type ParentType = adw::ApplicationWindow;
    }
    impl ObjectImpl for Window {}
    impl WidgetImpl for Window {
        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            self.parent_snapshot(snapshot);
            let obj = self.obj();
            bar(snapshot, (0.1, 0.3, 0.95), 420.0, obj.upcast_ref(), true);
            if let Some(w) = self.watch.borrow().as_ref()
                && w.is_mapped()
            {
                let frame = obj.frame_clock().map_or(0, |c| c.frame_counter());
                let b = w.compute_bounds(&*obj);
                let same_native = w.native().map(|n| n.upcast::<gtk::Widget>()) == Some(obj.clone().upcast());
                println!("frame {frame} dialog content in window {:?} same native {same_native}", b.map(|b| (b.x(), b.y(), b.width(), b.height())));
            }
        }
    }
    impl WindowImpl for Window {}
    impl ApplicationWindowImpl for Window {}
    impl AdwApplicationWindowImpl for Window {}
}

glib::wrapper! {
    pub struct Window(ObjectSubclass<window::Window>)
        @extends adw::ApplicationWindow, gtk::ApplicationWindow, gtk::Window, gtk::Widget,
        @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget, gtk::Native, gtk::Root, gtk::ShortcutManager, gio::ActionGroup, gio::ActionMap;
}

use gtk::gio;

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id("io.github.gtksmth.SpikeDialog").build();
    app.connect_activate(|app| {
        let window: Window = glib::Object::builder().property("application", app).build();
        window.maximize();
        let content = adw::ToolbarView::new();
        content.add_top_bar(&adw::HeaderBar::new());
        content.set_content(Some(&gtk::Label::new(Some("Window content"))));
        window.set_content(Some(&Probe::new(&content, (0.9, 0.1, 0.1), 300.0)));

        let inner = gtk::Box::builder().width_request(400).height_request(300).build();
        inner.append(&gtk::Label::builder().label("Dialog content").hexpand(true).build());
        let dialog = adw::Dialog::builder().title("A dialog").build();
        let tv = adw::ToolbarView::new();
        tv.add_top_bar(&adw::HeaderBar::new());
        tv.set_content(Some(&Probe::new(&inner, (0.1, 0.7, 0.2), 360.0)));
        dialog.set_child(Some(&tv));
        window.imp().watch.replace(Some(inner.upcast()));

        let capture = std::env::var("SPIKE_CAPTURE").ok();
        let (w, c) = (window.clone(), capture.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(1000), move || {
            if let Some(dir) = &c {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(dir).join("dialog-0-before.png"));
            }
        });
        let w = window.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(1500), move || {
            println!("step present");
            dialog.present(Some(&w));
        });
        let (w, c) = (window.clone(), capture);
        glib::timeout_add_local_once(std::time::Duration::from_millis(3000), move || {
            if let Some(dir) = &c {
                gtk_smth_demos::record::save_png(&w, &std::path::Path::new(dir).join("dialog-1-open.png"));
            }
        });
        let w = window.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(4000), move || w.application().unwrap().quit());
        window.present();
    });
    app.run_with_args::<&str>(&[])
}
