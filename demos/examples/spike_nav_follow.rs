//! EXPERIMENT (throwaway spike for `shared-element-design.md`, not library code): can a
//! wrapper above an `AdwNavigationView` follow its push, pop and swipe-back by reading the
//! moving page's allocation transform in its own snapshot?
//!
//! A probe widget wraps the navigation view. In every snapshot it draws its child, then
//! reads (same frame, after layout) the moving page's offset (`compute_point` page → view),
//! the hero's and the tile's bounds (`compute_bounds` into the probe), derives the
//! progress from the offset, and draws an outline lerped from the tile to the hero by that
//! progress (what a shared element riding the navigation would do). One `frame` line per
//! frame on stdout.
//!
//! Scripted: push at 1 s, pop at 3 s, push again at 5 s, then prints `swipe-ready` and
//! waits for an outside driver (`demos/scripts/spike-nav-swipe.py`, a headless GNOME Shell's
//! remote desktop touchpad scroll) to swipe back. `SPIKE_CAPTURE=<dir>` saves PNGs mid-way;
//! `SMTH_REDUCED_MOTION=1` asks GTK for reduced motion.

use std::cell::{Cell, RefCell};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{glib, graphene, gsk};

mod imp {
    use super::*;

    #[derive(Default)]
    pub struct Probe {
        pub child: RefCell<Option<gtk::Widget>>,
        pub nav: RefCell<Option<adw::NavigationView>>,
        pub detail: RefCell<Option<adw::NavigationPage>>,
        pub hero: RefCell<Option<gtk::Widget>>,
        pub tile: RefCell<Option<gtk::Widget>>,
        pub captured: Cell<u32>,
        pub last_offset: Cell<f64>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Probe {
        const NAME: &'static str = "SpikeNavProbe";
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
            let (Some(nav), Some(detail), Some(hero), Some(tile)) =
                (self.nav.borrow().clone(), self.detail.borrow().clone(), self.hero.borrow().clone(), self.tile.borrow().clone())
            else {
                return;
            };
            let frame = obj.frame_clock().map_or(0, |c| c.frame_counter());
            let width = nav.width() as f64;
            // The detail page's offset in the view (its allocation transform), if it is in.
            let offset = if detail.is_mapped() && detail.parent().as_ref() == Some(nav.upcast_ref()) {
                detail.compute_point(&nav, &graphene::Point::new(0.0, 0.0)).map(|p| p.x() as f64)
            } else {
                None
            };
            let hb = if hero.is_mapped() { hero.compute_bounds(&*obj) } else { None };
            let tb = if tile.is_mapped() { tile.compute_bounds(&*obj) } else { None };
            let fmt = |b: &Option<graphene::Rect>| b.map_or("-".to_string(), |b| format!("{:.1},{:.1} {:.1}x{:.1}", b.x(), b.y(), b.width(), b.height()));
            // Progress of "detail shown": 1 at rest on the detail page, 0 off screen.
            let progress = offset.map(|o| 1.0 - (o / width).clamp(0.0, 1.0));
            println!(
                "frame {frame} t {:.3} visible {:?} detail-offset {:?} progress {:?} hero {} tile {}",
                glib::monotonic_time() as f64 / 1e6,
                nav.visible_page().and_then(|p| p.tag()).map(|t| t.to_string()),
                offset,
                progress.map(|p| (p * 1000.0).round() / 1000.0),
                fmt(&hb),
                fmt(&tb)
            );
            // The "shared element": lerped from the tile to the hero by the progress.
            if let (Some(p), Some(h)) = (progress, hb) {
                let t = tb.unwrap_or(h);
                let lerp = |a: f32, b: f32| a + (b - a) * p as f32;
                let r = graphene::Rect::new(lerp(t.x(), h.x()), lerp(t.y(), h.y()), lerp(t.width(), h.width()), lerp(t.height(), h.height()));
                let rr = gsk::RoundedRect::from_rect(r, 12.0);
                snapshot.append_border(&rr, &[4.0; 4], &[gtk::gdk::RGBA::new(0.9, 0.1, 0.1, 1.0); 4]);
                // Mid-way captures (push, pop, swipe).
                if let Ok(dir) = std::env::var("SPIKE_CAPTURE")
                    && (0.4..0.6).contains(&p)
                    && (self.last_offset.get() - offset.unwrap_or(0.0)).abs() > 0.5
                {
                    let n = self.captured.get();
                    if n < 6 {
                        self.captured.set(n + 1);
                        gtk_smth_demos::record::save_png(&obj.root().unwrap(), &std::path::Path::new(&dir).join(format!("nav-{n}-p{:.2}.png", p)));
                    }
                }
            }
            self.last_offset.set(offset.unwrap_or(0.0));
        }
    }
}

glib::wrapper! {
    pub struct Probe(ObjectSubclass<imp::Probe>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

fn main() -> glib::ExitCode {
    let app = adw::Application::builder().application_id("io.github.gtksmth.SpikeNav").build();
    app.connect_activate(|app| {
        gtk_smth_demos::toggles::reduced_motion_from_env();
        let window = adw::ApplicationWindow::builder().application(app).default_width(800).default_height(600).build();
        window.maximize();
        let nav = adw::NavigationView::new();

        // Root: a grid of tiles; tile 4 is the shared one.
        let grid = gtk::Grid::builder().row_spacing(12).column_spacing(12).margin_top(24).margin_start(24).build();
        let mut shared = None;
        for i in 0..6 {
            let tile = gtk::Button::builder().label(format!("Tile {i}")).width_request(160).height_request(110).build();
            grid.attach(&tile, i % 3, i / 3, 1, 1);
            if i == 4 {
                shared = Some(tile.upcast::<gtk::Widget>());
            }
        }
        let root_view = adw::ToolbarView::new();
        root_view.add_top_bar(&adw::HeaderBar::new());
        root_view.set_content(Some(&grid));
        let root = adw::NavigationPage::with_tag(&root_view, "Gallery", "root");

        let hero = gtk::Box::builder().height_request(320).css_classes(["card"]).margin_start(12).margin_end(12).margin_top(12).build();
        let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 12);
        detail_box.append(&hero);
        detail_box.append(&gtk::Label::new(Some("Detail text")));
        let detail_view = adw::ToolbarView::new();
        detail_view.add_top_bar(&adw::HeaderBar::new());
        detail_view.set_content(Some(&detail_box));
        let detail = adw::NavigationPage::with_tag(&detail_view, "Photo", "detail");
        nav.add(&root);

        let probe: Probe = glib::Object::new();
        nav.set_parent(&probe);
        let imp = probe.imp();
        imp.child.replace(Some(nav.clone().upcast()));
        imp.nav.replace(Some(nav.clone()));
        imp.detail.replace(Some(detail.clone()));
        imp.hero.replace(Some(hero.upcast()));
        imp.tile.replace(shared);
        window.set_content(Some(&probe));

        for (sig, page) in [("showing", &detail), ("shown", &detail), ("hiding", &detail), ("hidden", &detail)] {
            let name = sig.to_string();
            let probe = probe.clone();
            page.connect_local(sig, false, move |_| {
                let frame = probe.frame_clock().map_or(0, |c| c.frame_counter());
                println!("signal {name} frame {frame} t {:.3}", glib::monotonic_time() as f64 / 1e6);
                None
            });
        }
        nav.connect_popped(|_, page| println!("signal popped {:?}", page.tag()));
        nav.connect_pushed(|_| println!("signal pushed"));

        let (n, d) = (nav.clone(), detail.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(1000), move || {
            println!("step push");
            n.push(&d)
        });
        let n = nav.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(3000), move || {
            println!("step pop");
            n.pop();
        });
        let (n, d) = (nav.clone(), detail.clone());
        glib::timeout_add_local_once(std::time::Duration::from_millis(5000), move || {
            println!("step push");
            n.push(&d);
        });
        glib::timeout_add_local_once(std::time::Duration::from_millis(6500), || println!("swipe-ready"));
        let w = window.clone();
        glib::timeout_add_local_once(std::time::Duration::from_millis(20000), move || w.application().unwrap().quit());
        // What scroll input arrives (to see whether the driver's touchpad swipe reaches us).
        let scroll = gtk::EventControllerScroll::new(gtk::EventControllerScrollFlags::BOTH_AXES);
        scroll.set_propagation_phase(gtk::PropagationPhase::Capture);
        scroll.connect_scroll(|c, dx, dy| {
            let source = c.current_event_device().map(|d| d.source());
            println!("input scroll {dx:.1} {dy:.1} source {source:?} unit {:?}", c.unit());
            glib::Propagation::Proceed
        });
        window.add_controller(scroll);
        let motion = gtk::EventControllerMotion::new();
        motion.connect_motion(|_, x, y| println!("input motion {x:.0} {y:.0}"));
        window.add_controller(motion);
        window.present();
    });
    app.run_with_args::<&str>(&[])
}
