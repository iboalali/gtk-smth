//! Shared elements in a `GtkColumnView`: a list of files in three sortable columns
//! (name, size, kind) on an `AdwNavigationView` under a `TransitionLayer` that follows
//! it. A file's name cell (made by its column's factory) is a `SharedElement` with the
//! file for its key; clicking a row opens the file's page, and the name flies from its
//! cell to the page's title (`SMTH_COLUMNS_OPEN=bounds`: the cell opens into the whole
//! page as a container transform). Back (the header's button, Escape, a swipe) closes
//! it into the cell that shows the file now: wherever the view was scrolled or sorted
//! (a click on a column's header) while the page was open, and over the edge of the
//! rows, below the header, if its row isn't built (`SMTH_RETURN=reveal` scrolls the
//! view to it instead, `fade`: nothing flies).
//!
//! - `SMTH_COLUMNS_TOUR=<file.mp4>` (or `-`): opens and closes files in every case
//!   above and checks each frame of each step; prints `check ...: ok` lines and
//!   `checks: N ok, M failed` (exit status 1 if one failed). Works with `SMTH_RTL=1`,
//!   `SMTH_REDUCED_MOTION=1` and `SMTH_ANIMATIONS=0` (nothing flies then).
//! - `SMTH_OPEN_BENCH=<seconds>`: opens a file and goes back every 700 ms for that long,
//!   prints the CPU time per frame (by phase) of the frames in which the page is on its
//!   way, and quits. `SMTH_COLUMNS_SHARED=0` is the same navigation without shared
//!   elements.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::Duration;

use adw::prelude::*;
use gtk::{gdk, gio, glib};

use gtk_smth::__private::FlightInfo;
use gtk_smth::motion::{MotionLevel, level};
use gtk_smth::{Rect, Resolve, SharedElement, SharedKey, SharedMode, TransitionLayer};
use gtk_smth_demos::stats::FrameStats;

const FILES: u32 = 3000;
const KINDS: [&str; 5] = ["Document", "Picture", "Spreadsheet", "Archive", "Text"];

const CSS: &str = "
.file-title { font-size: 28pt; font-weight: 800; }
.file-icon { -gtk-icon-size: 24px; }
";

thread_local! {
    static FAILED: Cell<bool> = const { Cell::new(false) };
}

/// A file's number ("File 12": 12).
fn number(object: &glib::Object) -> u32 {
    object.downcast_ref::<gtk::StringObject>().map_or(0, |s| s.string().trim_start_matches("File ").parse().unwrap_or(0))
}

/// Its size in KB, made up from its number.
fn size(n: u32) -> u32 {
    (n.wrapping_mul(7919) % 99_000) + 1
}

fn kind(n: u32) -> &'static str {
    KINDS[(n % KINDS.len() as u32) as usize]
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WayBack {
    Edge,
    Reveal,
    Fade,
}

struct Demo {
    layer: TransitionLayer,
    nav: adw::NavigationView,
    root: adw::NavigationPage,
    detail: adw::NavigationPage,
    columns: gtk::ColumnView,
    named: gtk::ColumnViewColumn,
    scrolled: gtk::ScrolledWindow,
    store: gio::ListStore,
    /// The page's end: the title (`Element`), or the whole page (`Bounds`).
    hero: SharedElement,
    title: gtk::Label,
    mode: SharedMode,
    /// Shared elements at all (`SMTH_COLUMNS_SHARED=0`: the same navigation without).
    shared: bool,
    opened: RefCell<Option<glib::Object>>,
    way_back: Cell<WayBack>,
}

impl Demo {
    fn on_page(&self) -> bool {
        self.nav.visible_page().as_ref() == Some(&self.detail)
    }

    /// Open `file`'s page.
    fn open(&self, file: &glib::Object) {
        if self.on_page() {
            return;
        }
        self.title.set_label(&file.downcast_ref::<gtk::StringObject>().unwrap().string());
        if self.shared {
            self.hero.set_shared_key(Some(SharedKey::item(file)));
        }
        self.opened.replace(Some(file.clone()));
        self.nav.push(&self.detail);
    }

    fn open_at(&self, position: u32) {
        if let Some(file) = self.columns.model().and_then(|m| m.item(position)) {
            self.open(&file);
        }
    }

    fn back(&self) {
        self.nav.pop();
    }

    /// The name cells that are there now.
    fn cells(&self) -> Vec<SharedElement> {
        fn walk(widget: &gtk::Widget, found: &mut Vec<SharedElement>) {
            if let Some(element) = widget.downcast_ref::<SharedElement>() {
                found.push(element.clone());
                return;
            }
            let mut child = widget.first_child();
            while let Some(c) = child {
                child = c.next_sibling();
                walk(&c, found);
            }
        }
        let mut found = Vec::new();
        walk(self.columns.upcast_ref(), &mut found);
        found
    }

    fn cell_of(&self, file: &glib::Object) -> Option<SharedElement> {
        self.cells().into_iter().find(|e| e.is_mapped() && e.key_item().as_ref() == Some(file))
    }

    fn rect(&self, widget: &impl IsA<gtk::Widget>) -> Option<Rect> {
        let b = widget.as_ref().compute_bounds(&self.layer)?;
        Some(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64))
    }

    /// Where the rows are drawn and seen: below the header, within the view.
    fn rows(&self) -> Option<Rect> {
        let mut child = self.columns.first_child();
        while let Some(c) = child {
            if c.is::<gtk::ListView>() {
                let (a, b) = (self.rect(&c)?, self.rect(&self.scrolled)?);
                let (x, y) = (a.x.max(b.x), a.y.max(b.y));
                return Some(Rect::new(x, y, (a.x + a.w).min(b.x + b.w) - x, (a.y + a.h).min(b.y + b.h) - y));
            }
            child = c.next_sibling();
        }
        None
    }

    fn scroll_to(&self, position: u32) {
        self.columns.scroll_to(position, None::<&gtk::ColumnViewColumn>, gtk::ListScrollFlags::NONE, None);
    }

    fn flight(&self) -> Option<FlightInfo> {
        self.layer.shared_flights().into_iter().next()
    }

    fn pages_busy(&self) -> bool {
        self.root.is_mapped() && self.detail.is_mapped()
    }

    fn page_shown(&self) -> Option<f64> {
        if !self.detail.is_mapped() {
            return None;
        }
        let offset = self.detail.compute_point(&self.nav, &gtk::graphene::Point::zero())?.x() as f64;
        Some((1.0 - offset.abs() / self.nav.width().max(1) as f64).clamp(0.0, 1.0))
    }

    fn calm(&self) -> bool {
        self.layer.shared_flights().is_empty() && !self.pages_busy()
    }
}

fn build_ui(app: &adw::Application) {
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if std::env::var("SMTH_ANIMATIONS").is_ok_and(|v| v == "0")
        && let Some(settings) = gtk::Settings::default()
    {
        settings.set_gtk_enable_animations(false);
    }
    let shared = std::env::var("SMTH_COLUMNS_SHARED").map_or(true, |v| v != "0");
    let mode = if std::env::var("SMTH_COLUMNS_OPEN").is_ok_and(|v| v == "bounds") { SharedMode::Bounds } else { SharedMode::Element };
    let way_back = match std::env::var("SMTH_RETURN").as_deref() {
        Ok("reveal") => WayBack::Reveal,
        Ok("fade") => WayBack::Fade,
        _ => WayBack::Edge,
    };
    let store = gio::ListStore::new::<gtk::StringObject>();
    let files: Vec<gtk::StringObject> = (0..FILES).map(|n| gtk::StringObject::new(&format!("File {n}"))).collect();
    store.extend_from_slice(&files);

    // The name column: a shared element per cell, with the file it shows for its key.
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, cell| {
        let cell = cell.downcast_ref::<gtk::ColumnViewCell>().unwrap();
        let row = gtk::Box::builder().spacing(8).build();
        row.append(&gtk::Image::builder().icon_name("text-x-generic-symbolic").css_classes(["file-icon"]).build());
        row.append(&gtk::Label::builder().xalign(0.0).build());
        let element = SharedElement::unkeyed();
        element.set_mode(mode);
        element.set_child(Some(row));
        cell.set_child(Some(&element));
    });
    factory.connect_bind(move |_, cell| {
        let cell = cell.downcast_ref::<gtk::ColumnViewCell>().unwrap();
        let element = cell.child().and_downcast::<SharedElement>().unwrap();
        let file = cell.item().unwrap();
        if let Some(label) = element.child().and_then(|row| row.last_child()).and_downcast::<gtk::Label>() {
            label.set_label(&file.downcast_ref::<gtk::StringObject>().unwrap().string());
        }
        if shared {
            element.set_key_item(Some(&file));
        }
    });
    factory.connect_unbind(|_, cell| {
        let cell = cell.downcast_ref::<gtk::ColumnViewCell>().unwrap();
        cell.child().and_downcast::<SharedElement>().unwrap().clear_shared_key();
    });
    let named = gtk::ColumnViewColumn::new(Some("Name"), Some(factory));
    named.set_expand(true);
    named.set_sorter(Some(&gtk::CustomSorter::new(|a, b| number(a).cmp(&number(b)).into())));
    let text_column = |title: &str, text: fn(u32) -> String, sorter: gtk::CustomSorter| {
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, cell| {
            let cell = cell.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            cell.set_child(Some(&gtk::Label::builder().xalign(0.0).css_classes(["dim-label"]).build()));
        });
        factory.connect_bind(move |_, cell| {
            let cell = cell.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let n = number(&cell.item().unwrap());
            cell.child().and_downcast::<gtk::Label>().unwrap().set_label(&text(n));
        });
        let column = gtk::ColumnViewColumn::new(Some(title), Some(factory));
        column.set_fixed_width(160);
        column.set_sorter(Some(&sorter));
        column
    };
    let columns = gtk::ColumnView::new(None::<gtk::NoSelection>);
    columns.append_column(&named);
    columns.append_column(&text_column("Size", |n| format!("{} KB", size(n)), gtk::CustomSorter::new(|a, b| size(number(a)).cmp(&size(number(b))).into())));
    columns.append_column(&text_column("Kind", |n| kind(n).to_string(), gtk::CustomSorter::new(|a, b| kind(number(a)).cmp(kind(number(b))).into())));
    // Sorted by what the header says: a click on a column's header sorts by it.
    let sorted = gtk::SortListModel::new(Some(store.clone()), columns.sorter());
    columns.set_model(Some(&gtk::SingleSelection::new(Some(sorted))));
    columns.set_single_click_activate(true);
    let scrolled = gtk::ScrolledWindow::builder().vexpand(true).child(&columns).build();
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&adw::HeaderBar::new());
    toolbar.set_content(Some(&scrolled));
    let root = adw::NavigationPage::builder().title("Files").tag("files").child(&toolbar).build();

    // The file's page.
    let title = gtk::Label::builder().xalign(0.0).css_classes(["file-title"]).build();
    let header = gtk::Box::builder().spacing(16).build();
    header.append(&gtk::Image::builder().icon_name("text-x-generic-symbolic").pixel_size(48).build());
    header.append(&title);
    let body = gtk::Label::builder().label("A file of the list. Back closes it into its cell, wherever that is now.").wrap(true).xalign(0.0).build();
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(18).margin_top(24).margin_start(24).margin_end(24).build();
    let hero = SharedElement::unkeyed();
    let page_child: gtk::Widget = if mode == SharedMode::Bounds {
        // The whole page is the open end.
        content.append(&header);
        content.append(&body);
        hero.set_mode(SharedMode::Bounds);
        hero.set_child(Some(content.clone()));
        hero.set_vexpand(true);
        hero.clone().upcast()
    } else {
        hero.set_child(Some(header.clone()));
        hero.set_halign(gtk::Align::Start);
        content.append(&hero);
        content.append(&body);
        content.upcast()
    };
    let page_toolbar = adw::ToolbarView::new();
    page_toolbar.add_top_bar(&adw::HeaderBar::new());
    page_toolbar.set_content(Some(&page_child));
    let detail = adw::NavigationPage::builder().title("File").tag("file").child(&page_toolbar).build();

    let nav = adw::NavigationView::new();
    nav.add(&root);
    let layer = TransitionLayer::new();
    gtk_smth_demos::toggles::software_effects_from_env(&layer);
    layer.set_child(Some(&nav));
    if shared {
        layer.set_navigation_view(Some(&nav));
    }
    let demo = Rc::new(Demo {
        layer: layer.clone(),
        nav: nav.clone(),
        root,
        detail,
        columns: columns.clone(),
        named,
        scrolled,
        store,
        hero,
        title,
        mode,
        shared,
        opened: RefCell::default(),
        way_back: Cell::new(way_back),
    });
    let d = Rc::downgrade(&demo);
    layer.connect_resolve(move |_, _| match d.upgrade().map(|d| d.way_back.get()) {
        Some(WayBack::Reveal) => Resolve::Reveal,
        Some(WayBack::Fade) => Resolve::Lost,
        _ => Resolve::Auto,
    });
    let d = demo.clone();
    columns.connect_activate(move |_, position| d.open_at(position));

    let window = adw::ApplicationWindow::builder().application(app).title("Columns").default_width(720).default_height(640).content(&layer).build();
    if let Some(path) = std::env::var_os("SMTH_COLUMNS_TOUR") {
        tour(app, &window, &demo, path.into());
    } else if let Some(seconds) = std::env::var("SMTH_OPEN_BENCH").ok().and_then(|v| v.parse::<u64>().ok()) {
        // (The frames in which the page is on its way: the frame that ends a push
        // unmaps the list page, with or without shared elements.)
        let d = demo.clone();
        let stats = FrameStats::attach(&window, move || d.pages_busy() && d.page_shown().is_some_and(|shown| shown > 0.02 && shown < 0.98));
        open_bench(app, &demo, &stats, seconds);
    }
    window.present();
}

/// `SMTH_OPEN_BENCH`: open a file and go back, every 700 ms.
fn open_bench(app: &adw::Application, demo: &Rc<Demo>, stats: &Rc<FrameStats>, seconds: u64) {
    let (d, s, a) = (demo.clone(), stats.clone(), app.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        s.reset();
        let switches = Rc::new(Cell::new(0_u32));
        let (d2, n) = (d.clone(), switches.clone());
        glib::timeout_add_local(Duration::from_millis(700), move || {
            if d2.on_page() { d2.back() } else { d2.open_at(3) }
            n.set(n.get() + 1);
            glib::ControlFlow::Continue
        });
        glib::timeout_add_local_once(Duration::from_secs(seconds), move || {
            let st = s.get();
            println!("cells that open ({:?}, shared {}): {} · {} page switches", d.mode, d.shared, st.summary(), switches.get());
            println!("{}", st.phases_summary());
            println!("{}", st.presented_summary());
            a.quit();
        });
    });
}

/// What one painted frame showed.
struct Sample {
    flight: Option<FlightInfo>,
    in_place: bool,
    busy: bool,
}

fn sampler(window: &adw::ApplicationWindow, demo: &Rc<Demo>) -> Rc<RefCell<Vec<Sample>>> {
    let samples: Rc<RefCell<Vec<Sample>>> = Rc::default();
    let (d, s) = (demo.clone(), samples.clone());
    window.connect_realize(move |window| {
        let Some(clock) = window.frame_clock() else { return };
        let (d, s) = (d.clone(), s.clone());
        clock.connect_after_paint(move |_| {
            s.borrow_mut().push(Sample { flight: d.flight(), in_place: d.hero.is_mapped() && !d.hero.is_hidden_in_place(), busy: d.pages_busy() });
        });
    });
    samples
}

fn flown(samples: &[Sample]) -> Vec<&FlightInfo> {
    samples.iter().filter_map(|s| s.flight.as_ref()).collect()
}

/// Five frames of flight, or every frame the navigation had and at least three (a busy
/// machine's first frame maps the page).
fn enough_frames(samples: &[Sample]) -> bool {
    let flown = flown(samples).len();
    flown >= 5 || (flown >= 3 && flown >= samples.iter().filter(|s| s.busy).count())
}

/// No frame without it while the pages move, none with it twice.
fn seamless(samples: &[Sample]) -> Result<(), String> {
    let gaps = samples.iter().filter(|s| s.busy && s.flight.is_none() && !s.in_place).count();
    let twice = samples.iter().filter(|s| s.flight.is_some() && s.in_place).count();
    if gaps + twice == 0 { Ok(()) } else { Err(format!("{} frames: {gaps} without it, {twice} with it twice", samples.len())) }
}

/// A jump of the flight's box: a frame in which it moved much further than in the
/// frames before and after it.
fn no_jump(samples: &[Sample]) -> Result<(), String> {
    let boxes: Vec<Rect> = flown(samples).iter().map(|f| f.rect).collect();
    let steps: Vec<f64> = boxes.windows(2).map(|w| (w[1].x - w[0].x).abs().max((w[1].y - w[0].y).abs()).max((w[1].w - w[0].w).abs()).max((w[1].h - w[0].h).abs())).collect();
    for n in 1..steps.len().saturating_sub(1) {
        if steps[n] > 3.0 * steps[n - 1].max(steps[n + 1]) + 25.0 {
            return Err(format!("a jump of {:.0} px between {:.0} and {:.0}", steps[n], steps[n - 1], steps[n + 1]));
        }
    }
    if let Some(b) = boxes.iter().find(|b| b.w < 0.0 || b.h < 0.0) {
        return Err(format!("turned inside out: {b:?}"));
    }
    Ok(())
}

fn near(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

type Judge = Box<dyn Fn(&Rc<Demo>, &[Sample]) -> Result<(), String>>;
type Step = Box<dyn FnOnce(&Rc<Demo>)>;

/// `SMTH_COLUMNS_TOUR`: files that open into their page and go back, in every case.
fn tour(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    let tour = gtk_smth_demos::tour::Tour::new(1000);
    let samples = sampler(window, demo);
    let flies = level(&demo.layer) == MotionLevel::Full;
    println!("tour: {:?}, motion {:?}", demo.mode, level(&demo.layer));
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        tour.at(0, move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        });
    }
    let clock = Cell::new(200_u64);
    let after = |ms: u64| {
        clock.set(clock.get() + ms);
        clock.get()
    };
    let act = |ms: u64, f: Step| {
        let (d, s) = (demo.clone(), samples.clone());
        tour.at(ms, move || {
            s.borrow_mut().clear();
            f(&d);
        });
    };
    let midway = |ms: u64, what: &'static str, f: Step| {
        let (d, d2) = (demo.clone(), demo.clone());
        tour.wait_then(ms, what, move || !flies || (d.pages_busy() && d.page_shown().is_some_and(|s| s < 0.75)), move || f(&d2));
    };
    let landed = |ms: u64, what: &'static str, on_page: bool| {
        let d = demo.clone();
        tour.check(ms, what, move || d.calm() && d.on_page() == on_page);
    };
    let judge = |ms: u64, what: &'static str, f: Judge| {
        let (d, s, t) = (demo.clone(), samples.clone(), tour.clone());
        tour.at(ms, move || {
            let samples = s.borrow();
            let mut result = if flies {
                f(&d, &samples)
            } else if flown(&samples).is_empty() {
                Ok(())
            } else {
                Err("something flew".into())
            };
            let left = d.cells().iter().chain([&d.hero]).filter(|e| e.is_hidden_in_place() || e.is_in_flight()).count();
            if left > 0 {
                result = Err(format!("{left} elements left out of their place"));
            }
            if let Err(why) = &result {
                println!("  {why}");
            }
            t.report(what, result.is_ok());
        });
    };
    // Where the cell that is about to open is.
    let from: Rc<Cell<Option<Rect>>> = Rc::default();
    let open = |ms: u64, position: u32| {
        let from = from.clone();
        act(ms, Box::new(move |d| {
            let file = d.columns.model().and_then(|m| m.item(position));
            from.set(file.as_ref().and_then(|f| d.cell_of(f)).and_then(|e| d.rect(&e)));
            // (As a click would: the view has the focus.)
            d.columns.grab_focus();
            d.open_at(position);
        }));
    };
    let back = |ms: u64| act(ms, Box::new(|d| d.back()));
    let opened_from_its_cell = {
        let from = from.clone();
        move || -> Judge {
            let from = from.clone();
            Box::new(move |_, samples| {
                let flown = flown(samples);
                let from = from.get().ok_or("the cell wasn't there")?;
                let first = flown.first().ok_or("nothing flew")?;
                if !enough_frames(samples) || !near(first.source, from, 2.0) || flown.iter().any(|f| f.to_place || f.lost) {
                    return Err(format!("{} frames, from {:?} (the cell: {from:?})", flown.len(), first.source));
                }
                seamless(samples)
            })
        }
    };
    // Back into the cell that shows the file now; or over the edge of the rows it is
    // beyond (below the header), cut off there.
    let back_to_where_it_is = || -> Judge {
        Box::new(|d, samples| {
            let flown = flown(samples);
            let last = flown.last().ok_or("nothing flew")?;
            let to = last.target.ok_or("nowhere to go")?;
            let file = d.opened.borrow().clone().ok_or("nothing was open")?;
            let rows = d.rows().ok_or("no rows")?;
            match d.cell_of(&file).and_then(|e| d.rect(&e)) {
                Some(cell) if !last.to_place && near(to, cell, 2.0) => {}
                None if last.to_place && ((to.y + to.h - rows.y).abs() < 1.0 || (to.y - (rows.y + rows.h)).abs() < 1.0) => {
                    let clip = last.clip.ok_or("not cut off")?;
                    if clip.y < rows.y - 1.0 {
                        return Err(format!("cut off above the rows (over the header): {clip:?} vs {rows:?}"));
                    }
                }
                cell => return Err(format!("{} frames, to {to:?} (a place: {}), its cell {cell:?}, the rows {rows:?}", flown.len(), last.to_place)),
            }
            if !enough_frames(samples) {
                return Err(format!("{} frames", flown.len()));
            }
            seamless(samples)?;
            no_jump(samples)
        })
    };
    let focus_in_the_view = || -> Judge {
        Box::new(|d, _| {
            let focus = d.columns.root().and_then(|r| r.focus());
            if focus.as_ref().is_some_and(|f| f.is_ancestor(&d.columns) || f == d.columns.upcast_ref::<gtk::Widget>()) { Ok(()) } else { Err(format!("the focus is on {focus:?}")) }
        })
    };

    // A file opens into its page and closes into its cell.
    open(after(300), 3);
    landed(after(150), "a file's page is shown", true);
    judge(after(20), "it opened from its cell, in every frame", opened_from_its_cell());
    back(after(350));
    landed(after(150), "back on the list", false);
    judge(after(20), "and closed into its cell", back_to_where_it_is());
    judge(after(1), "the focus is back in the column view", focus_in_the_view());

    // Sorted by a column's header while the page is open (what a click on it does).
    // (Scrolled a little: sorted at the very top, a stock column view shows no rows
    // until it is scrolled, with or without shared elements; GTK 4.22.)
    act(after(200), Box::new(|d| d.scrolled.vadjustment().set_value(60.0)));
    open(after(350), 4);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.columns.sort_by_column(Some(&d.named), gtk::SortType::Descending)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "sorted by the header: to where its row is now", back_to_where_it_is());
    open(after(350), 2);
    landed(after(150), "open, sorted", true);
    act(after(200), Box::new(|d| d.columns.sort_by_column(Some(&d.named), gtk::SortType::Ascending)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "sorted back: to where its row is now", back_to_where_it_is());

    // Scrolled far while the page is open: over the edge of the rows, below the header.
    act(after(300), Box::new(|d| d.scroll_to(0)));
    open(after(350), 5);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.scroll_to(1500)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "scrolled away: over the top edge of the rows", back_to_where_it_is());

    // Scrolled away in the middle of the way back: the cell is another file's then.
    act(after(300), Box::new(|d| d.scroll_to(0)));
    open(after(400), 6);
    landed(after(150), "open again", true);
    back(after(300));
    midway(after(1), "the page is part of the way out", Box::new(|d| d.scroll_to(1600)));
    landed(after(150), "back on the list", false);
    judge(after(20), "scrolled away mid-way: on over the edge, without a jump", back_to_where_it_is());

    // Removed while the page is open: nothing to go back to; nothing is drawn wrong.
    act(after(300), Box::new(|d| d.scroll_to(0)));
    open(after(400), 7);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| {
        if let Some(file) = d.opened.borrow().clone()
            && let Some(at) = d.store.find(&file)
        {
            d.store.remove(at);
        }
    }));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "removed: it doesn't fly to a place", Box::new(|_, samples| {
        if flown(samples).iter().any(|f| f.to_place) { Err("it flew to a place".into()) } else { seamless(samples) }
    }));

    // Reveal: the view is scrolled to the row.
    act(after(300), Box::new(|d| {
        d.way_back.set(WayBack::Reveal);
        d.scroll_to(0);
    }));
    open(after(400), 8);
    landed(after(150), "open again", true);
    act(after(200), Box::new(|d| d.scroll_to(2000)));
    back(after(250));
    landed(after(150), "back on the list", false);
    judge(after(20), "reveal: the view is scrolled to its row, and it flies into its cell", Box::new(|d, samples| {
        let file = d.opened.borrow().clone().ok_or("nothing was open")?;
        let cell = d.cell_of(&file).and_then(|e| d.rect(&e)).ok_or("its row isn't shown")?;
        let rows = d.rows().ok_or("no rows")?;
        if cell.y < rows.y - 1.0 || cell.y + cell.h > rows.y + rows.h + 1.0 {
            return Err(format!("not shown: {cell:?} in {rows:?}"));
        }
        let last = *flown(samples).last().ok_or("nothing flew")?;
        if last.to_place || !last.target.is_some_and(|t| near(t, cell, 2.0)) {
            return Err(format!("to {:?}, the cell {cell:?}", last.target));
        }
        seamless(samples)
    }));
    act(after(200), Box::new(|d| d.way_back.set(WayBack::Edge)));

    let (t, a, r) = (tour.clone(), app.clone(), recorder.clone());
    let w = window.clone();
    tour.at(after(500), move || {
        t.summary();
        if let Some(rec) = r.borrow_mut().take() {
            rec.finish(w.frame_clock().map_or(0, |c| c.frame_time()));
        }
        FAILED.set(t.results().1 > 0);
        a.quit();
    });
    tour.start();
}

fn main() -> glib::ExitCode {
    gtk_smth_demos::start_agent();
    let scripted = std::env::var_os("SMTH_COLUMNS_TOUR").is_some() || std::env::var_os("SMTH_OPEN_BENCH").is_some();
    let flags = if scripted { gio::ApplicationFlags::NON_UNIQUE } else { gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.Columns").flags(flags).build();
    app.connect_startup(|_| {
        let provider = gtk::CssProvider::new();
        provider.load_from_string(CSS);
        if let Some(display) = gdk::Display::default() {
            gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
        }
        if std::env::var_os("SMTH_RTL").is_some() {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
    });
    app.connect_activate(build_ui);
    let code = app.run_with_args::<&str>(&[]);
    if FAILED.get() { glib::ExitCode::FAILURE } else { code }
}
