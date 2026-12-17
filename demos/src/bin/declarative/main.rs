//! Shared elements declared the way apps declare stock widgets: one small photo app built
//! three ways, the same on screen, to show (and check, and measure) that each way works.
//!
//! - `SMTH_BUILD=ui` (the default): a `GtkBuilder` `.ui` file (`window.ui`), a composite
//!   template whose parent is `SmthApplicationWindow`. The layer's `navigation-view` is
//!   an `id`, the photo grid is a `GtkGridView` with a `GtkBuilderListItemFactory` whose
//!   template binds each tile's `key-item` to its item, the photo page's elements are
//!   bound to the template's `opened` property, the albums' container transform is set
//!   with properties only, and the callbacks are template callbacks.
//! - `SMTH_BUILD=relm4`: a relm4 component: the window, the layer around the navigation
//!   view and the elements in `view!` (children nested, `#[watch]` keys), the grid a
//!   relm4 `TypedGridView` (each tile keyed with `bind_list_item`), the album cards a
//!   factory, and the zoom an explicit transition begun from a message, its end coming
//!   back as a message.
//! - `SMTH_BUILD=rust`: plain Rust, the reference the other two are measured against.
//!
//! What it shows: a click on a photo opens its page (the photo flies from its tile, in
//! step with the navigation view); back flies it home, over the grid's edge when the
//! grid was scrolled away from it. An album card opens into its page as a container
//! transform. On a photo's page, **Details** opens a dialog the photo flies into (drawn
//! above it by the window's hook), and the zoom button switches to the photo alone, an
//! explicit transition (`begin_transition_for`).
//!
//! `SMTH_TOUR=<file.mp4>` (or `-` for no video) runs a scripted tour that checks every
//! frame of each transition and ends with `checks: N ok, M failed`; the exit status is 1
//! if any failed. `SMTH_RTL=1`, `SMTH_REDUCED_MOTION=1` and `GSK_RENDERER=cairo` work with
//! it. `SMTH_BENCH=<seconds>` opens and closes a photo every 700 ms (`SMTH_BENCH_CASE=album`
//! an album, `dialog` the details dialog) and prints the frame stats of the frames that
//! move; `SMTH_IDLE_BENCH=<seconds>` prints the CPU time while nothing moves.

mod relm4_build;
mod rust_build;
mod ui_build;

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::subclass::prelude::*;
use gtk::{gdk, gio, glib};
use gtk_smth::__private::FlightInfo;
use gtk_smth::motion::{MotionLevel, level};
use gtk_smth::{FadeMode, ProgressRange, Rect, SharedElement, SharedKey, SharedMode, TransitionLayer};
use gtk_smth_demos::stats::FrameStats;
use gtk_smth_demos::tour::Tour;

/// How many photos the grid has.
pub const PHOTOS: u32 = 60;
/// How many album cards.
pub const ALBUMS: usize = 3;
pub const ALBUM_NAMES: [&str; ALBUMS] = ["Summer", "City", "Coast"];

pub const CSS: &str = "
button.album-card { background-color: #2a5d9f; background-image: none; color: white; border-radius: 12px; min-height: 72px; padding: 12px 18px; }
.album-page { background-color: #2a5d9f; color: white; }
.tile { padding: 3px; }
";

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
    static TEXTURES: RefCell<Vec<gdk::Texture>> = const { RefCell::new(Vec::new()) };
}

/// A stand-in for photo `n`: a gradient with a sun and hills, different for every `n`.
pub fn texture(n: u32) -> gdk::Texture {
    TEXTURES.with_borrow_mut(|textures| {
        if textures.is_empty() {
            *textures = (0..PHOTOS).map(make_texture).collect();
        }
        textures[n as usize].clone()
    })
}

fn make_texture(n: u32) -> gdk::Texture {
    let (w, h) = (320_usize, 240_usize);
    let n = n as usize;
    let hue = (n as f64 * 47.0) % 360.0;
    let rgb = |hue: f64, light: f64| -> [f64; 3] {
        let f = |k: f64| {
            let k = (k + hue / 30.0) % 12.0;
            light - 0.45 * light.min(1.0 - light) * (k - 3.0).min(9.0 - k).clamp(-1.0, 1.0) * 2.0
        };
        [f(0.0), f(8.0), f(4.0)]
    };
    let (sky_top, sky_low, hill, sun) = (rgb(hue, 0.35), rgb(hue + 40.0, 0.7), rgb(hue + 150.0, 0.3), rgb(hue + 60.0, 0.9));
    let (sx, sy) = (60.0 + (n * 41 % 200) as f64, 55.0 + (n * 17 % 60) as f64);
    let mut data = vec![0_u8; w * h * 4];
    for y in 0..h {
        for x in 0..w {
            let t = y as f64 / h as f64;
            let mut c = [0.0; 3];
            for k in 0..3 {
                c[k] = sky_top[k] + (sky_low[k] - sky_top[k]) * t;
            }
            if ((x as f64 - sx).powi(2) + (y as f64 - sy).powi(2)).sqrt() < 23.0 {
                c = sun;
            }
            let ridge = 165.0 + 23.0 * ((x as f64 / 45.0) + n as f64).sin() + 9.0 * ((x as f64 / 15.0) + 2.0 * n as f64).sin();
            if y as f64 > ridge {
                let shade = 1.0 - 0.35 * ((y as f64 - ridge) / 75.0).min(1.0);
                c = [hill[0] * shade, hill[1] * shade, hill[2] * shade];
            }
            let p = (y * w + x) * 4;
            for k in 0..3 {
                data[p + k] = (c[k].clamp(0.0, 1.0) * 255.0) as u8;
            }
            data[p + 3] = 255;
        }
    }
    gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(data), w * 4).upcast()
}

pub fn title(n: u32) -> String {
    format!("Photo {}", n + 1)
}

mod photo_imp {
    use super::*;

    /// One photo of the grid, as a `.ui` file's bindings see it.
    #[derive(Default, glib::Properties)]
    #[properties(wrapper_type = super::Photo)]
    pub struct Photo {
        #[property(get, construct_only)]
        number: Cell<u32>,
        #[property(get, construct_only)]
        title: RefCell<String>,
        #[property(get, construct_only)]
        texture: RefCell<Option<gdk::Texture>>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Photo {
        const NAME: &'static str = "DeclarativePhoto";
        type Type = super::Photo;
    }

    #[glib::derived_properties]
    impl ObjectImpl for Photo {}
}

glib::wrapper! {
    pub struct Photo(ObjectSubclass<photo_imp::Photo>);
}

impl Photo {
    pub fn new(n: u32) -> Photo {
        glib::Object::builder().property("number", n).property("title", title(n)).property("texture", texture(n)).build()
    }
}

/// The photos as a list model of [`Photo`]s (the Rust and `.ui` builds).
pub fn photo_store() -> gio::ListStore {
    let store = gio::ListStore::new::<Photo>();
    store.extend_from_slice(&(0..PHOTOS).map(Photo::new).collect::<Vec<_>>());
    store
}

/// What every build hands to the tour and the benchmarks: its widgets, found by role.
pub struct Handles {
    pub window: gtk::Window,
    pub layer: TransitionLayer,
    pub nav: adw::NavigationView,
    pub grid: gtk::GridView,
    pub grid_scroll: gtk::ScrolledWindow,
    pub album_buttons: Vec<gtk::Button>,
    pub albums: Vec<SharedElement>,
    pub album_page: SharedElement,
    pub hero: SharedElement,
    pub full: SharedElement,
    pub details_button: gtk::Button,
    pub zoom_button: gtk::ToggleButton,
    pub dialog: adw::Dialog,
    pub dialog_element: SharedElement,
    /// The app's own count of its zoom transitions that ended: (committed, not).
    pub zooms: Rc<Cell<(u32, u32)>>,
    /// Keeps the build's state alive (relm4's controller).
    pub keep: RefCell<Option<Box<dyn std::any::Any>>>,
}

impl Handles {
    /// The grid's item `n` (what its tile and the photo page are keyed with).
    pub fn item(&self, n: u32) -> glib::Object {
        self.grid.model().and_then(|m| m.item(n)).expect("an item")
    }

    /// The tile elements the grid has now.
    pub fn tiles(&self) -> Vec<SharedElement> {
        let mut found = Vec::new();
        let mut cell = self.grid.first_child();
        while let Some(c) = cell {
            cell = c.next_sibling();
            if let Some(e) = c.first_child().and_downcast::<SharedElement>() {
                found.push(e);
            }
        }
        found
    }

    pub fn tile(&self, item: &glib::Object) -> Option<SharedElement> {
        self.tiles().into_iter().find(|e| e.is_mapped() && e.key_item().as_ref() == Some(item))
    }

    /// The elements that can be an end of `key` now.
    fn ends(&self, key: &SharedKey) -> Vec<SharedElement> {
        let mut all = vec![self.hero.clone(), self.full.clone(), self.dialog_element.clone(), self.album_page.clone()];
        all.extend(self.albums.iter().cloned());
        if let Some(item) = key.as_item()
            && let Some(tile) = self.tile(item)
        {
            all.push(tile);
        }
        all.into_iter().filter(|e| e.shared_key().as_ref() == Some(key)).collect()
    }

    pub fn open_photo(&self, n: u32) {
        self.grid.emit_by_name::<()>("activate", &[&n]);
    }

    pub fn open_album(&self, n: usize) {
        self.album_buttons[n].emit_clicked();
    }

    /// Two pages are shown: the navigation view is on its way.
    pub fn navigating(&self) -> bool {
        self.grid.is_mapped() && (self.hero.is_mapped() || self.full.is_mapped() || self.album_page.is_mapped())
    }

    pub fn calm(&self) -> bool {
        self.layer.shared_flights().is_empty() && !self.navigating()
    }

    fn rect(&self, e: &impl IsA<gtk::Widget>) -> Rect {
        let b = e.compute_bounds(&self.layer).expect("bounds");
        Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
    }
}

/// `SMTH_BUILD`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Build {
    Rust,
    Ui,
    Relm4,
}

impl Build {
    fn from_env() -> Build {
        match std::env::var("SMTH_BUILD").as_deref() {
            Ok("rust") => Build::Rust,
            Ok("relm4") => Build::Relm4,
            _ => Build::Ui,
        }
    }
}

fn build(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if std::env::var_os("SMTH_RTL").is_some() {
        gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    }
    if let Some(display) = gdk::Display::default() {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    }
    // Every type a `.ui` file names: the library's, and the app's own.
    gtk_smth::init();
    Photo::static_type();
    let which = Build::from_env();
    let handles = Rc::new(match which {
        Build::Rust => rust_build::build(app),
        Build::Ui => ui_build::build(app),
        Build::Relm4 => relm4_build::build(app),
    });
    handles.window.set_title(Some(&format!("Shared elements, declared ({which:?})")));
    let h = Rc::downgrade(&handles);
    let stats = FrameStats::attach(&handles.layer, move || h.upgrade().is_some_and(|h| h.navigating() || !h.layer.shared_flights().is_empty()));
    if let Some(path) = std::env::var_os("SMTH_TOUR") {
        tour(app, &handles, which, path.into());
    } else if let Some(seconds) = std::env::var("SMTH_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        bench(app, &handles, &stats, which, seconds);
    } else if let Some(seconds) = std::env::var("SMTH_IDLE_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        idle_bench(app, &handles, which, seconds);
    }
    let keep = handles.clone();
    handles.window.connect_destroy(move |_| drop(keep.keep.take()));
    handles.window.present();
}

/// `SMTH_BENCH=<seconds>`: a photo (or an album, or the details dialog) opened and closed
/// every 700 ms.
fn bench(app: &adw::Application, h: &Rc<Handles>, stats: &Rc<FrameStats>, which: Build, seconds: u64) {
    let case = std::env::var("SMTH_BENCH_CASE").unwrap_or_else(|_| "photo".into());
    let (h, s, a) = (h.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        if case == "dialog" {
            h.open_photo(7);
        }
        let (h2, case2) = (h.clone(), case.clone());
        let switches = Rc::new(Cell::new(0_u32));
        let n = switches.clone();
        let started = Rc::new(Cell::new(false));
        let st = started.clone();
        let s2 = s.clone();
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if !st.replace(true) {
                // (After the photo's page has come, for the dialog.)
                s2.reset();
            }
            match case2.as_str() {
                "album" if h2.album_page.is_mapped() => {
                    h2.nav.pop();
                }
                "album" => h2.open_album(1),
                "dialog" if h2.dialog.parent().is_some() => {
                    h2.dialog.close();
                }
                "dialog" => h2.details_button.emit_clicked(),
                _ if h2.hero.is_mapped() => {
                    h2.nav.pop();
                }
                _ => h2.open_photo(7),
            }
            n.set(n.get() + 1);
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds) + Duration::from_millis(700), move || {
            let st = s.get();
            let (takes, _) = h.layer.shared_picture_counts();
            println!("{which:?} {case}: {} · {} switches · {takes} pictures taken", st.summary(), switches.get());
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            a.quit();
        });
    });
}

/// The process's CPU time so far, in microseconds.
fn process_cpu_us() -> u64 {
    // SAFETY: getrusage fills the struct it is given.
    let usage = unsafe {
        let mut usage = std::mem::MaybeUninit::<libc::rusage>::zeroed();
        libc::getrusage(libc::RUSAGE_SELF, usage.as_mut_ptr());
        usage.assume_init()
    };
    let us = |t: libc::timeval| t.tv_sec as u64 * 1_000_000 + t.tv_usec as u64;
    us(usage.ru_utime) + us(usage.ru_stime)
}

/// `SMTH_IDLE_BENCH=<seconds>`: CPU time and frames while nothing moves (the window shown,
/// a photo's page open, nothing touched).
fn idle_bench(app: &adw::Application, h: &Rc<Handles>, which: Build, seconds: u64) {
    let (h, a) = (h.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1000), move || {
        h.open_photo(3);
        glib::timeout_add_local_once(Duration::from_millis(1500), move || {
            let clock = h.window.frame_clock().expect("shown");
            let (cpu, frame, start) = (process_cpu_us(), clock.frame_counter(), Instant::now());
            glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
                let elapsed = start.elapsed().as_secs_f64();
                println!(
                    "{which:?} idle: {:.3} ms CPU a second · {} frames drawn in {:.1} s",
                    (process_cpu_us() - cpu) as f64 / 1000.0 / elapsed,
                    clock.frame_counter() - frame,
                    elapsed
                );
                a.quit();
            });
        });
    });
}

/// What one painted frame showed of the key the tour is looking at.
#[derive(Clone, Debug)]
struct Sample {
    /// Its flight, if it flies.
    flight: Option<FlightInfo>,
    /// How many of its ends are drawn in place.
    in_place: usize,
}

fn close_to(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

/// Which element a transition of the tour ends at, found when it has ended.
type EndOf = Rc<dyn Fn(&Handles) -> Option<SharedElement>>;

/// The scripted tour (`SMTH_TOUR`): the same steps and checks for every build.
fn tour(app: &adw::Application, handles: &Rc<Handles>, which: Build, path_out: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = Tour::new(1500);
    let moving = level(&handles.layer) == MotionLevel::Full;
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path_out.as_os_str() != "-" {
        let (r, window) = (recorder.clone(), handles.window.clone());
        tour.at(0, move || match Recorder::start(&window, &path_out) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    // Every painted frame: where the key being looked at is drawn.
    let current: Rc<RefCell<Option<SharedKey>>> = Rc::default();
    let samples: Rc<RefCell<Vec<Sample>>> = Rc::default();
    let (h, c, s) = (handles.clone(), current.clone(), samples.clone());
    handles.window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (h, c, s) = (h.clone(), c.clone(), s.clone());
        clock.connect_after_paint(move |_| {
            let Some(key) = c.borrow().clone() else { return };
            let flight = h.layer.shared_flights().into_iter().find(|f| f.key == key);
            let in_place = h.ends(&key).iter().filter(|e| e.is_mapped() && !e.is_hidden_in_place() && e.width() > 0).count();
            s.borrow_mut().push(Sample { flight, in_place });
        });
    });

    let report = {
        let t = tour.clone();
        move |what: String, ok: bool| {
            if !ok {
                FAILED.set(true);
            }
            t.report(&what, ok);
        }
    };
    // Start looking at `key`, then do `action`.
    let act = |ms: u64, key: Rc<dyn Fn(&Handles) -> SharedKey>, action: Rc<dyn Fn(&Handles)>| {
        let (h, c, s) = (handles.clone(), current.clone(), samples.clone());
        tour.at(ms, move || {
            *c.borrow_mut() = Some(key(&h));
            s.borrow_mut().clear();
            action(&h);
        });
    };
    // Wait until nothing moves and `end` is shown; then judge the frames since `act`:
    // a flight in enough of them (or none, where nothing should fly), never drawn nowhere
    // or twice, and landed where `end` is.
    let settle = |ms: u64, what: &'static str, flies: bool, end: EndOf| {
        let (h, s, r) = (handles.clone(), samples.clone(), report.clone());
        let (h2, end2) = (handles.clone(), end.clone());
        tour.wait_then(
            ms,
            format!("{what}: settled"),
            move || h2.calm() && end2(&h2).is_some_and(|e| e.is_mapped() && e.width() > 0 && !e.is_hidden_in_place()),
            move || {
                let s = s.borrow();
                let flown: Vec<&FlightInfo> = s.iter().filter_map(|s| s.flight.as_ref()).collect();
                let gaps = s.iter().filter(|s| s.flight.is_none() && s.in_place == 0).count();
                let twice = s.iter().filter(|s| s.flight.is_some() && s.in_place > 0).count();
                if flies {
                    r(format!("{what}: flew ({} frames)", flown.len()), flown.len() >= 3);
                    let end = end(&h).map(|e| h.rect(&e));
                    // (Within 3 %: a dialog's run ends when its sheet is all the way open,
                    // while its spring still overshoots; the sheet is measured at rest.)
                    let last = flown.last().map(|f| f.rect);
                    r(format!("{what}: landed in place ({last:?} → {end:?})"), matches!((last, end), (Some(a), Some(b)) if close_to(a, b, (0.03 * b.w).max(3.0))));
                } else {
                    r(format!("{what}: nothing flew"), flown.is_empty());
                }
                r(format!("{what}: never missing ({gaps} frames), never twice ({twice})"), gaps == 0 && twice == 0);
            },
        );
    };
    let photo = |n: u32| -> Rc<dyn Fn(&Handles) -> SharedKey> { Rc::new(move |h: &Handles| SharedKey::item(&h.item(n))) };
    let album = |n: usize| -> Rc<dyn Fn(&Handles) -> SharedKey> { Rc::new(move |_: &Handles| SharedKey::name(format!("album-{n}"))) };
    let tile_of = |n: u32| -> EndOf { Rc::new(move |h: &Handles| h.tile(&h.item(n))) };
    let hero: EndOf = Rc::new(|h: &Handles| Some(h.hero.clone()));
    let back: Rc<dyn Fn(&Handles)> = Rc::new(|h: &Handles| {
        h.nav.pop();
    });

    // The look is what the build declared, the same in all three.
    let (h, r) = (handles.clone(), report.clone());
    tour.at(0, move || {
        let page = &h.album_page;
        let look = page.container();
        let ok = page.mode() == SharedMode::Bounds
            && look.fade == FadeMode::Through
            && look.ranges.fade == ProgressRange::new(0.0, 0.3)
            && look.ranges.shape_mask == ProgressRange::new(0.0, 0.8)
            && look.color == gdk::RGBA::parse("#2a5d9f").ok()
            && look.scrim.is_some()
            && h.albums.iter().all(|a| a.mode() == SharedMode::Bounds && a.radius() == 12.0);
        r(format!("{which:?}: the album's container transform as declared ({look:?})"), ok);
        let hero = &h.hero;
        r(
            "the photo's elements as declared".into(),
            [hero, &h.full, &h.dialog_element].iter().all(|e| e.scale_fit() == gtk_smth::ScaleFit::Cover && e.scale_xalign() == 0.5 && e.scale_yalign() == 0.5),
        );
        // (The `.ui` build's window is a subclass of `SmthApplicationWindow`.)
        r(
            "the window is libadwaita's".into(),
            h.window.downcast_ref::<gtk_smth::SmthApplicationWindow>().is_some_and(|w| w.is_adwaita()) || h.window.downcast_ref::<gtk_smth::SmthWindow>().is_some_and(|w| w.is_adwaita()),
        );
        r("the layer follows the navigation view".into(), h.layer.navigation_view().as_ref() == Some(h.nav.upcast_ref::<gtk::Widget>()));
        let tiles = h.tiles();
        r(format!("every tile is keyed with its item ({} tiles)", tiles.len()), tiles.len() > 6 && tiles.iter().filter(|t| t.is_mapped()).all(|t| t.key_item().is_some()));
    });

    // 1. A photo opens into its page and goes back into its tile.
    act(400, photo(3), Rc::new(|h: &Handles| h.open_photo(3)));
    settle(500, "photo 4 opens", moving, hero.clone());
    act(1300, photo(3), back.clone());
    settle(1400, "photo 4 goes back", moving, tile_of(3));

    // 2. Back to a tile that was scrolled away while the page was open: over the edge,
    // nothing scrolled; the recycled tiles have their new items' keys.
    act(2200, photo(1), Rc::new(|h: &Handles| h.open_photo(1)));
    settle(2300, "photo 2 opens", moving, hero.clone());
    let h = handles.clone();
    tour.at(3000, move || h.grid.scroll_to(PHOTOS - 1, gtk::ListScrollFlags::NONE, None));
    let scrolled = Rc::new(Cell::new(0.0));
    let (h, sc) = (handles.clone(), scrolled.clone());
    act(
        3300,
        photo(1),
        Rc::new(move |h: &Handles| {
            h.nav.pop();
        }),
    );
    let (h2, s, r) = (h.clone(), samples.clone(), report.clone());
    tour.wait_then(
        3400,
        "photo 2 goes back over the edge: settled",
        move || h.calm() && h.grid.is_mapped(),
        move || {
            let s = s.borrow();
            let edge = s.iter().filter_map(|s| s.flight.as_ref()).filter(|f| f.to_place).count();
            let clipped = s.iter().filter_map(|s| s.flight.as_ref()).any(|f| f.clip.is_some());
            if moving {
                r(format!("photo 2 flew over the grid's edge ({edge} frames), cut off by it"), edge >= 3 && clipped);
            } else {
                r("photo 2: nothing flew".into(), s.iter().all(|s| s.flight.is_none()));
            }
            let item = h2.item(1);
            let tiles: Vec<SharedElement> = h2.tiles().into_iter().filter(|t| t.is_mapped()).collect();
            r(
                format!("its tile was recycled: no tile has its key, all {} have theirs", tiles.len()),
                h2.tile(&item).is_none() && tiles.iter().all(|t| t.key_item().is_some()),
            );
            sc.set(h2.grid_scroll.vadjustment().value());
        },
    );
    let (h, sc, r) = (handles.clone(), scrolled.clone(), report.clone());
    tour.at(3900, move || {
        r("nothing was scrolled".into(), (h.grid_scroll.vadjustment().value() - sc.get()).abs() < 0.5 && sc.get() > 100.0);
        h.grid.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    });

    // 3. An album card opens into its page as a container transform, and back.
    act(4300, album(1), Rc::new(|h: &Handles| h.open_album(1)));
    let (h, s, r) = (handles.clone(), samples.clone(), report.clone());
    settle(4400, "album 2 opens", moving, Rc::new(|h: &Handles| Some(h.album_page.clone())));
    tour.at(4450, move || {
        let s = s.borrow();
        let open: Vec<f64> = s.iter().filter_map(|s| s.flight.as_ref()).filter(|f| f.bounds).map(|f| f.openness).collect();
        if moving {
            r(format!("album 2 as a container transform, opening ({} frames)", open.len()), open.len() >= 3 && open.windows(2).all(|w| w[1] >= w[0] - 1e-6));
        }
        drop(h);
    });
    act(5200, album(1), back.clone());
    settle(5300, "album 2 goes back", moving, Rc::new(|h: &Handles| Some(h.albums[1].clone())));

    // 4. Into the details dialog and out, drawn above it by the window's hook.
    act(6100, photo(5), Rc::new(|h: &Handles| h.open_photo(5)));
    settle(6200, "photo 6 opens", moving, hero.clone());
    act(6900, photo(5), Rc::new(|h: &Handles| h.details_button.emit_clicked()));
    let (s, r) = (samples.clone(), report.clone());
    settle(7000, "photo 6 into the dialog", moving, Rc::new(|h: &Handles| Some(h.dialog_element.clone())));
    tour.at(7050, move || {
        let s = s.borrow();
        if moving {
            r("drawn above the dialog, by the window's hook".into(), s.iter().filter_map(|s| s.flight.as_ref()).all(|f| f.in_window));
        }
    });
    act(7800, photo(5), Rc::new(|h: &Handles| {
        h.dialog.close();
    }));
    settle(7900, "photo 6 out of the dialog", moving, hero.clone());

    // 5. The zoom: an explicit transition, begun by the app, its end counted by the app.
    let zooms = Rc::new(Cell::new((0, 0)));
    let (h, z) = (handles.clone(), zooms.clone());
    tour.at(8650, move || z.set(h.zooms.get()));
    act(8700, photo(5), Rc::new(|h: &Handles| h.zoom_button.set_active(true)));
    settle(8800, "photo 6 zoomed", true, Rc::new(|h: &Handles| Some(h.full.clone())));
    let (h, z, r) = (handles.clone(), zooms.clone(), report.clone());
    tour.check(8850, "the app was told the zoom ended, committed", move || h.zooms.get() == (z.get().0 + 1, z.get().1));
    let _ = r;
    act(9600, photo(5), Rc::new(|h: &Handles| h.zoom_button.set_active(false)));
    settle(9700, "photo 6 back from the zoom", true, hero.clone());
    let (h, z) = (handles.clone(), zooms.clone());
    tour.check(9750, "and that one too", move || h.zooms.get() == (z.get().0 + 2, z.get().1));
    act(10400, photo(5), back.clone());
    settle(10500, "photo 6 goes back", moving, tile_of(5));

    let (t, r, a, w) = (tour.clone(), recorder.clone(), app.clone(), handles.window.clone());
    tour.at(11200, move || {
        if let Some(rec) = r.borrow_mut().take()
            && let Some(clock) = w.frame_clock()
        {
            rec.finish(clock.frame_time());
        }
        t.summary();
        if t.results().1 > 0 {
            FAILED.set(true);
        }
        a.quit();
    });
    tour.start();
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = ["SMTH_TOUR", "SMTH_BENCH", "SMTH_IDLE_BENCH"].iter().any(|v| std::env::var_os(v).is_some());
    let flags = if scripted { gio::ApplicationFlags::NON_UNIQUE } else { gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Declarative").flags(flags).build();
    app.connect_activate(build);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}
