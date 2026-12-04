//! A long list (5000 items by default) in a stock `GtkListView` or `GtkGridView`, animated
//! from outside by `ListAnimator`. GTK does the virtualization, recycling, scrolling,
//! selection (multiple: click, Ctrl/Shift, rubber band, keyboard), sections and
//! accessibility; the animator makes model changes glide.
//!
//! The model chain is what an app would have: a `gio::ListStore` of `RowObject`s, a
//! `GtkSortListModel` (the sort drop-down; sections by hundreds when **Sections** is on), a
//! `GtkFilterListModel` (the search field) and a `GtkMultiSelection`. Every button changes
//! the store or the filter and sorter, never the list view:
//!
//! - **+** inserts a row near the top of the view, the bin removes the selected rows, ✕ on a
//!   row removes it;
//! - **Shuffle** replaces the store in one `splice` (every row moves);
//! - **Live** inserts and removes a row near the view every 300 ms, also while you scroll;
//! - **Grid** swaps the list view for a grid view (same model); resizing the window
//!   changes its column count, which animates;
//! - **Animate** off shows the stock list view without the animator, to compare;
//! - **Slow** runs the animations at 20%.
//!
//! Scripted runs (`SMTH_SEED` fixes the random choices, `SMTH_ITEMS=<n>` the size):
//!
//! - `SMTH_BENCH=<seconds>`: scrolls up and down continuously while inserting, removing,
//!   filtering, sorting and shuffling every 150 ms, then prints the frame stats and quits.
//!   `SMTH_ANIMATE=0` runs the same on the stock list view (no animator in the widget
//!   tree), `SMTH_GRID=1` on a grid view.
//! - `SMTH_DEMO=<file.mp4>` records a tour (`-` for none; `SMTH_CAPTURE=<dir>` saves PNGs
//!   mid-animation) and prints checks after each step.
//! - `SMTH_TIMED=<ms>[,<easing>]` runs the animator on a timed curve, and
//!   `SMTH_SLOW_FIRST_FRAME=<ms>` makes the first frame of each animation slow
//!   (`SMTH_PACING_GUARD=0` turns the frame-pacing guard off): see
//!   `gtk_smth_demos::toggles`.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use adw::prelude::*;
use gtk::{gdk, gio, glib, subclass::prelude::*};

use gtk_smth::ListAnimator;
use gtk_smth_demos::stats::FrameStats;

const WORDS: [&str; 12] =
    ["apple", "river", "cloud", "stone", "lamp", "garden", "window", "paper", "orbit", "maple", "harbor", "violet"];

const CSS: &str = "
.row-number { font-weight: bold; font-feature-settings: 'tnum'; min-width: 4em; }
.cell { padding: 10px; border-radius: 10px; background-color: alpha(currentColor, 0.06); }
gridview > child { padding: 4px; }
";

mod imp {
    use super::*;

    #[derive(glib::Properties, Default)]
    #[properties(wrapper_type = super::RowObject)]
    pub struct RowObject {
        #[property(get, construct_only)]
        number: Cell<u32>,
        #[property(get, construct_only)]
        text: RefCell<String>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for RowObject {
        const NAME: &'static str = "DemoRowObject";
        type Type = super::RowObject;
    }

    #[glib::derived_properties]
    impl ObjectImpl for RowObject {}
}

glib::wrapper! {
    pub struct RowObject(ObjectSubclass<imp::RowObject>);
}

impl RowObject {
    fn new(number: u32, text: &str) -> Self {
        glib::Object::builder().property("number", number).property("text", text).build()
    }
}

/// Small xorshift generator; `SMTH_SEED` makes runs repeatable.
struct Rng(Cell<u64>);

impl Rng {
    fn new() -> Self {
        let seed = std::env::var("SMTH_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or_else(|| {
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64)
        });
        Self(Cell::new(seed | 1))
    }

    fn below(&self, n: usize) -> usize {
        let mut x = self.0.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0.set(x);
        (x % n.max(1) as u64) as usize
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Sort {
    Store,
    Up,
    Down,
}

struct Demo {
    store: gio::ListStore,
    sorted: gtk::SortListModel,
    sort: Cell<Sort>,
    sections: Cell<bool>,
    filter: gtk::CustomFilter,
    query: RefCell<String>,
    selection: gtk::MultiSelection,
    animator: Option<ListAnimator>,
    scrolled: gtk::ScrolledWindow,
    list: RefCell<gtk::Widget>,
    status: gtk::Label,
    stats: RefCell<Option<Rc<FrameStats>>>,
    rng: Rng,
    next_number: Cell<u32>,
    live: RefCell<Option<glib::SourceId>>,
}

fn number_of(o: &glib::Object) -> u32 {
    o.downcast_ref::<RowObject>().map_or(0, RowObject::number)
}

impl Demo {
    fn random_row(&self) -> RowObject {
        let number = self.next_number.get();
        self.next_number.set(number + 1);
        let n = 2 + self.rng.below(4);
        let text: Vec<&str> = (0..n).map(|_| WORDS[self.rng.below(WORDS.len())]).collect();
        RowObject::new(number, &text.join(" "))
    }

    fn vadjustment(&self) -> gtk::Adjustment {
        self.scrolled.vadjustment()
    }

    /// The item of a row drawn near the top of the view (a row at about `y` px down), as
    /// a position in the store.
    fn store_position_near_top(&self, y: f64) -> u32 {
        let list = self.list.borrow().clone();
        let picked = list.pick(40.0, y, gtk::PickFlags::DEFAULT);
        let number = picked.and_then(|w| {
            let mut w = Some(w);
            while let Some(widget) = w {
                if let Some(n) = unsafe { widget.data::<u32>("row-number") } {
                    return Some(unsafe { *n.as_ptr() });
                }
                w = widget.parent();
            }
            None
        });
        let found = number.and_then(|n| (0..self.store.n_items()).find(|&i| self.store.item(i).is_some_and(|o| number_of(&o) == n)));
        found.unwrap_or(0)
    }

    fn insert_near_top(&self) {
        let at = self.store_position_near_top(30.0 + self.rng.below(200) as f64);
        self.store.insert(at.min(self.store.n_items()), &self.random_row());
    }

    fn remove_near_top(&self) {
        if self.store.n_items() > 1 {
            let at = self.store_position_near_top(30.0 + self.rng.below(200) as f64);
            self.store.remove(at.min(self.store.n_items() - 1));
        }
    }

    fn remove_selected(&self) {
        let selected = self.selection.selection();
        let numbers: Vec<u32> = (0..selected.size()).filter_map(|i| self.selection.item(selected.nth(i as u32))).map(|o| number_of(&o)).collect();
        for n in numbers {
            if let Some(i) = (0..self.store.n_items()).find(|&i| self.store.item(i).is_some_and(|o| number_of(&o) == n)) {
                self.store.remove(i);
            }
        }
    }

    fn shuffle(&self) {
        let mut items: Vec<glib::Object> = (0..self.store.n_items()).filter_map(|i| self.store.item(i)).collect();
        for i in (1..items.len()).rev() {
            items.swap(i, self.rng.below(i + 1));
        }
        self.store.splice(0, self.store.n_items(), &items);
    }

    fn set_sort(&self, sort: Sort) {
        self.sort.set(sort);
        let sorter = match sort {
            Sort::Store => None,
            Sort::Up => Some(gtk::CustomSorter::new(|a, b| number_of(a).cmp(&number_of(b)).into())),
            Sort::Down => Some(gtk::CustomSorter::new(|a, b| number_of(b).cmp(&number_of(a)).into())),
        };
        self.sorted.set_sorter(sorter.as_ref());
    }

    fn set_sections(&self, on: bool) {
        self.sections.set(on);
        let sorter = on.then(|| gtk::CustomSorter::new(|a, b| (number_of(a) / 100).cmp(&(number_of(b) / 100)).into()));
        self.sorted.set_section_sorter(sorter.as_ref());
        if let Some(list) = self.list.borrow().downcast_ref::<gtk::ListView>() {
            list.set_header_factory(on.then(header_factory).as_ref());
        }
    }

    fn set_query(&self, query: &str) {
        self.query.replace(query.to_lowercase());
        self.filter.changed(gtk::FilterChange::Different);
    }

    fn set_live(self: &Rc<Self>, on: bool) {
        if let Some(id) = self.live.take() {
            id.remove();
        }
        if on {
            let d = Rc::downgrade(self);
            self.live.replace(Some(glib::timeout_add_local(Duration::from_millis(300), move || {
                let Some(d) = d.upgrade() else { return glib::ControlFlow::Break };
                if d.rng.below(2) == 0 {
                    d.insert_near_top();
                } else {
                    d.remove_near_top();
                }
                glib::ControlFlow::Continue
            })));
        }
    }

    /// A list view or a grid view over the same selection.
    fn make_list(&self, grid: bool) -> gtk::Widget {
        let list: gtk::Widget = if grid {
            let g = gtk::GridView::new(Some(self.selection.clone()), Some(row_factory(true)));
            g.set_max_columns(12);
            g.set_enable_rubberband(true);
            g.upcast()
        } else {
            let l = gtk::ListView::new(Some(self.selection.clone()), Some(row_factory(false)));
            l.set_enable_rubberband(true);
            l.set_show_separators(true);
            if self.sections.get() {
                l.set_header_factory(Some(&header_factory()));
            }
            l.upcast()
        };
        list
    }

    fn set_grid(&self, grid: bool) {
        let old = self.list.borrow().clone();
        if old.is::<gtk::GridView>() == grid {
            return;
        }
        if let Some(a) = &self.animator {
            a.set_list(None::<&gtk::Widget>);
        }
        // Give the old one its model back before dropping it (the animator did).
        let list = self.make_list(grid);
        self.scrolled.set_child(Some(&list));
        self.list.replace(list.clone());
        if let Some(a) = &self.animator {
            a.set_list(Some(&list));
        }
    }

    fn update_status(&self) {
        let shown = self.selection.n_items();
        let selected = self.selection.selection().size();
        let stats = self.stats.borrow().as_ref().map(|s| s.get().summary()).unwrap_or_default();
        let anim = self.animator.as_ref().map_or(" · stock list view", |a| if a.is_animating() { " · animating" } else { "" });
        self.status.set_label(&format!("{} items · {shown} shown · {selected} selected{anim} · {stats}", self.store.n_items()));
    }
}

/// A row: number, words, and a button that removes it (clicks keep working while rows
/// move).
fn row_factory(grid: bool) -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(move |_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let number = gtk::Label::builder().xalign(0.0).css_classes(["row-number"]).build();
        let text = gtk::Label::builder().xalign(0.0).hexpand(true).ellipsize(gtk::pango::EllipsizeMode::End).build();
        let remove = gtk::Button::builder().icon_name("window-close-symbolic").css_classes(["flat", "circular"]).valign(gtk::Align::Center).build();
        remove.update_property(&[gtk::accessible::Property::Label("Remove")]);
        let row = if grid {
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            header.append(&number);
            header.append(&remove);
            let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(140).css_classes(["cell"]).build();
            b.append(&header);
            text.set_lines(2);
            text.set_wrap(true);
            b.append(&text);
            b
        } else {
            let b = gtk::Box::builder().spacing(12).margin_start(12).margin_end(6).margin_top(6).margin_bottom(6).build();
            b.append(&number);
            b.append(&text);
            b.append(&remove);
            b
        };
        item.set_child(Some(&row));
        let item = item.downgrade();
        remove.connect_clicked(move |button| {
            let Some(item) = item.upgrade() else { return };
            let Some(object) = item.item() else { return };
            // The demo's store is the base of the model chain.
            let Some(window) = button.root() else { return };
            if let Some(store) = unsafe { window.data::<gio::ListStore>("store") }.map(|s| unsafe { s.as_ref() }.clone())
                && let Some(i) = store.find(&object)
            {
                store.remove(i);
            }
        });
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let object = item.item().and_downcast::<RowObject>().unwrap();
        let row = item.child().unwrap();
        unsafe { row.set_data("row-number", object.number()) };
        let mut labels = Vec::new();
        let mut stack = vec![row.clone()];
        while let Some(w) = stack.pop() {
            if let Some(l) = w.downcast_ref::<gtk::Label>() {
                labels.push(l.clone());
            }
            let mut c = w.last_child();
            while let Some(child) = c {
                stack.push(child.clone());
                c = child.prev_sibling();
            }
        }
        labels[0].set_label(&format!("#{}", object.number()));
        labels[1].set_label(&object.text());
        item.set_accessible_label(&format!("Row {}: {}", object.number(), object.text()));
    });
    factory
}

fn header_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, header| {
        let header = header.downcast_ref::<gtk::ListHeader>().unwrap();
        header.set_child(Some(&gtk::Label::builder().xalign(0.0).css_classes(["heading"]).build()));
    });
    factory.connect_bind(|_, header| {
        let header = header.downcast_ref::<gtk::ListHeader>().unwrap();
        let first = header.item().map_or(0, |o| number_of(&o)) / 100 * 100;
        header.child().and_downcast::<gtk::Label>().unwrap().set_label(&format!("{first}–{}", first + 99));
    });
    factory
}

fn build_ui(app: &adw::Application) {
    let animate = std::env::var("SMTH_ANIMATE").map_or(true, |v| v != "0");
    let n: u32 = std::env::var("SMTH_ITEMS").ok().and_then(|s| s.parse().ok()).unwrap_or(5000);
    let store = gio::ListStore::new::<RowObject>();
    let sorted = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
    let filter = gtk::CustomFilter::new(|_| true);
    let filtered = gtk::FilterListModel::new(Some(sorted.clone()), Some(filter.clone()));
    let selection = gtk::MultiSelection::new(Some(filtered));
    let scrolled = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).build();
    let status = gtk::Label::builder().xalign(0.0).css_classes(["caption", "numeric"]).margin_start(12).margin_end(12).margin_top(6).margin_bottom(6).build();
    let demo = Rc::new(Demo {
        store: store.clone(),
        sorted,
        sort: Cell::new(Sort::Store),
        sections: Cell::new(false),
        filter: filter.clone(),
        query: RefCell::default(),
        selection,
        animator: animate.then(ListAnimator::new),
        scrolled: scrolled.clone(),
        list: RefCell::new(gtk::Label::new(None).upcast()),
        status: status.clone(),
        stats: RefCell::default(),
        rng: Rng::new(),
        next_number: Cell::new(0),
        live: RefCell::default(),
    });
    let rows: Vec<RowObject> = (0..n).map(|_| demo.random_row()).collect();
    store.extend_from_slice(&rows);
    // SMTH_TIMED: a timed curve instead of the spring; SMTH_SLOW_FIRST_FRAME: the first
    // frame of each animation is slow (see `gtk_smth_demos::toggles`).
    let slow_start = gtk_smth_demos::toggles::SlowStart::from_env();
    gtk_smth_demos::toggles::reduced_motion_from_env();
    if let Some(animator) = &demo.animator {
        if let Some(timed) = gtk_smth_demos::toggles::timed_from_env() {
            animator.set_timed(Some(timed));
        }
        let a = animator.clone();
        slow_start.watch(animator, move || a.is_animating());
    }
    let d = Rc::downgrade(&demo);
    filter.set_filter_func(move |o| {
        let Some(d) = d.upgrade() else { return true };
        let q = d.query.borrow();
        if q.is_empty() {
            return true;
        }
        let row = o.downcast_ref::<RowObject>().unwrap();
        row.text().contains(q.as_str()) || row.number().to_string().starts_with(q.as_str())
    });

    let grid = std::env::var("SMTH_GRID").is_ok_and(|v| v == "1");
    let list = demo.make_list(grid);
    scrolled.set_child(Some(&list));
    demo.list.replace(list.clone());
    let content: gtk::Widget = match &demo.animator {
        Some(a) => {
            a.set_child(Some(&scrolled));
            a.set_list(Some(&list));
            a.clone().upcast()
        }
        None => scrolled.clone().upcast(),
    };

    // Header bar.
    let header = adw::HeaderBar::new();
    let add = gtk::Button::builder().icon_name("list-add-symbolic").tooltip_text("Insert a row near the top").build();
    let remove = gtk::Button::builder().icon_name("user-trash-symbolic").tooltip_text("Remove the selected rows").build();
    let shuffle = gtk::Button::builder().icon_name("media-playlist-shuffle-symbolic").tooltip_text("Shuffle").build();
    let live = gtk::ToggleButton::builder().label("Live").tooltip_text("Insert and remove rows near the view").build();
    header.pack_start(&add);
    header.pack_start(&remove);
    header.pack_start(&shuffle);
    header.pack_start(&live);
    let search = gtk::SearchEntry::builder().placeholder_text("Filter").width_chars(12).build();
    header.set_title_widget(Some(&search));
    let sort = gtk::DropDown::from_strings(&["Store order", "Number ↑", "Number ↓"]);
    let view = gtk::DropDown::from_strings(&["List", "Grid"]);
    view.set_selected(grid as u32);
    let sections = gtk::ToggleButton::with_label("Sections");
    let anim = gtk::ToggleButton::builder().label("Animate").active(animate).sensitive(animate).build();
    let slow = gtk::ToggleButton::with_label("Slow");
    for w in [slow.upcast_ref::<gtk::Widget>(), anim.upcast_ref(), sections.upcast_ref(), view.upcast_ref(), sort.upcast_ref()] {
        header.pack_end(w);
    }

    let d = demo.clone();
    add.connect_clicked(move |_| d.insert_near_top());
    let d = demo.clone();
    remove.connect_clicked(move |_| d.remove_selected());
    let d = demo.clone();
    shuffle.connect_clicked(move |_| d.shuffle());
    let d = demo.clone();
    live.connect_toggled(move |b| d.set_live(b.is_active()));
    let d = demo.clone();
    search.connect_search_changed(move |e| d.set_query(&e.text()));
    let d = demo.clone();
    sort.connect_selected_notify(move |dd| d.set_sort([Sort::Store, Sort::Up, Sort::Down][dd.selected() as usize]));
    let d = demo.clone();
    view.connect_selected_notify(move |dd| d.set_grid(dd.selected() == 1));
    let d = demo.clone();
    sections.connect_toggled(move |b| d.set_sections(b.is_active()));
    let d = demo.clone();
    anim.connect_toggled(move |b| {
        if let Some(a) = &d.animator {
            a.set_list(b.is_active().then(|| d.list.borrow().clone()).as_ref());
        }
    });
    let d = demo.clone();
    slow.connect_toggled(move |b| {
        if let Some(a) = &d.animator {
            a.set_time_scale(if b.is_active() { 0.2 } else { 1.0 });
        }
    });

    let body = gtk::Box::new(gtk::Orientation::Vertical, 0);
    body.append(&content);
    body.append(&gtk::Separator::new(gtk::Orientation::Horizontal));
    body.append(&status);
    let toolbar = adw::ToolbarView::new();
    toolbar.add_top_bar(&header);
    toolbar.set_content(Some(&body));
    let window = adw::ApplicationWindow::builder()
        .application(app)
        .title("Long list")
        .default_width(720)
        .default_height(820)
        .content(&toolbar)
        .build();
    unsafe { window.set_data("store", store.clone()) };

    let bench = std::env::var("SMTH_BENCH").ok().and_then(|s| s.parse::<f64>().ok());
    let running = Rc::new(Cell::new(bench.is_none()));
    let r = running.clone();
    let stats = FrameStats::attach(&window, move || r.get());
    demo.stats.replace(Some(stats.clone()));
    let d = Rc::downgrade(&demo);
    glib::timeout_add_local(Duration::from_millis(250), move || {
        let Some(d) = d.upgrade() else { return glib::ControlFlow::Break };
        d.update_status();
        glib::ControlFlow::Continue
    });

    if let Some(seconds) = bench {
        run_bench(app, &window, &demo, seconds, running, stats);
    } else if let Some(path) = std::env::var_os("SMTH_DEMO") {
        run_tour(app, &window, &demo, path.into());
    }
    window.present();
}

/// `SMTH_BENCH`: scroll continuously while changing the model every 150 ms.
fn run_bench(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, seconds: f64, running: Rc<Cell<bool>>, stats: Rc<FrameStats>) {
    let (d, app, w) = (demo.clone(), app.clone(), window.clone());
    glib::timeout_add_local_once(Duration::from_millis(1500), move || {
        running.set(true);
        stats.reset();
        let start = std::time::Instant::now();
        // Scroll at ~600 px/s, turning at the ends of a 6000 px stretch.
        let dir = Rc::new(Cell::new(1.0));
        let (d2, dir2) = (d.clone(), dir.clone());
        let scroll_tick = Rc::new(RefCell::new(Some(d.scrolled.add_tick_callback(move |_, _| {
            let adj = d2.vadjustment();
            let v = adj.value() + 10.0 * dir2.get();
            if v > 6000.0_f64.min(adj.upper() - adj.page_size()) || v < 0.0 {
                dir2.set(-dir2.get());
            }
            adj.set_value(v);
            glib::ControlFlow::Continue
        }))));
        let step = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(150), move || {
            let k = step.get();
            step.set(k + 1);
            if start.elapsed().as_secs_f64() > seconds {
                let s = stats.get();
                let kind = if d.animator.is_some() { "animated" } else { "stock" };
                let view = if d.list.borrow().is::<gtk::GridView>() { "grid" } else { "list" };
                println!("bench {kind} {view}: {} · {} items", s.summary(), d.store.n_items());
                println!("{}", s.phases_summary());
                println!("{}", s.presented_summary());
                if let Some(id) = scroll_tick.take() {
                    id.remove();
                }
                w.close();
                app.quit();
                return glib::ControlFlow::Break;
            }
            match k % 20 {
                0 | 4 | 8 | 12 | 16 => d.insert_near_top(),
                2 | 6 | 10 | 14 | 18 => d.remove_near_top(),
                3 => d.set_query("ap"),
                5 => d.set_query(""),
                9 => d.set_sort(Sort::Up),
                11 => d.set_sort(Sort::Store),
                15 => d.shuffle(),
                _ => {}
            }
            glib::ControlFlow::Continue
        });
    });
}

/// One step of the tour.
type Step = Box<dyn Fn(&Rc<Demo>)>;

/// `SMTH_DEMO`: a tour of the changes, with checks.
fn run_tour(app: &adw::Application, window: &adw::ApplicationWindow, demo: &Rc<Demo>, path: std::path::PathBuf) {
    use gtk_smth_demos::record::Recorder;
    // Steps run in order; what a step did is looked at once two frames have shown it, not
    // after a fixed delay (see `gtk_smth_demos::tour`).
    let tour = gtk_smth_demos::tour::Tour::new(800);
    let at = |ms: u64, f: Box<dyn Fn()>| tour.at(ms, f);
    let frame_count = {
        let w = window.clone();
        move || w.frame_clock().map_or(0, |c| c.frame_counter())
    };
    let shot = |ms: u64, name: &'static str| {
        if let Some(dir) = std::env::var_os("SMTH_CAPTURE") {
            let w = window.clone();
            at(ms, Box::new(move || gtk_smth_demos::demo::capture(&w, &std::path::Path::new(&dir).join(name))));
        }
    };
    let step = |ms: u64, what: &'static str, f: Step| {
        let (d, start) = (demo.clone(), Rc::new(Cell::new(i64::MAX)));
        let (s, fc, w) = (start.clone(), frame_count.clone(), window.clone());
        at(ms, Box::new(move || {
            f(&d);
            s.set(fc());
            w.queue_draw();
        }));
        // Two frames later: what moves and how many pictures of gone rows fade.
        let (d, fc, w) = (demo.clone(), frame_count.clone(), window.clone());
        tour.wait_then(
            ms + 1,
            format!("{what}: two frames drawn"),
            move || {
                w.queue_draw();
                fc() >= start.get().saturating_add(2)
            },
            move || {
                let ghosts = d.animator.as_ref().map_or(0, ListAnimator::n_ghosts);
                let animating = d.animator.as_ref().is_some_and(ListAnimator::is_animating);
                println!("{what}: {} items, {} shown, rows moving {animating}, {ghosts} pictures", d.store.n_items(), d.selection.n_items());
            },
        );
    };
    let recorder: Rc<RefCell<Option<Rc<Recorder>>>> = Rc::default();
    if path.as_os_str() != "-" {
        let (r, w) = (recorder.clone(), window.clone());
        at(0, Box::new(move || match Recorder::start(&w, &path) {
            Ok(rec) => *r.borrow_mut() = Some(rec),
            Err(err) => eprintln!("can't start ffmpeg: {err}"),
        }));
    }
    // Select the third row; it keeps its selection through moves.
    step(200, "select row 3", Box::new(|d| {
        d.selection.select_item(2, true);
    }));
    step(700, "insert near the top", Box::new(|d| d.store.insert(1, &d.random_row())));
    shot(780, "1-insert-mid.png");
    step(1600, "remove row 2", Box::new(|d| d.store.remove(1)));
    shot(1680, "2-remove-mid.png");
    step(2500, "move row 0 to 5 (remove + insert)", Box::new(|d| {
        let o = d.store.item(0).unwrap();
        d.store.remove(0);
        d.store.insert(5, &o);
    }));
    shot(2580, "3-move-mid.png");
    step(3400, "filter \"ap\"", Box::new(|d| d.set_query("ap")));
    shot(3480, "4-filter-mid.png");
    step(4400, "clear the filter", Box::new(|d| d.set_query("")));
    step(5400, "sort by number", Box::new(|d| d.set_sort(Sort::Up)));
    shot(5480, "5-sort-mid.png");
    step(6400, "back to store order, shuffle (one splice of every row)", Box::new(|d| {
        d.set_sort(Sort::Store);
        d.shuffle();
    }));
    shot(6480, "6-shuffle-mid.png");
    step(7400, "sections by hundreds", Box::new(|d| d.set_sections(true)));
    shot(7480, "7-sections-mid.png");
    step(8400, "insert in a section", Box::new(|d| d.insert_near_top()));
    step(9200, "live changes while scrolling", Box::new(|d| {
        d.set_live(true);
        let adj = d.vadjustment();
        let n = Rc::new(Cell::new(0u32));
        glib::timeout_add_local(Duration::from_millis(16), move || {
            n.set(n.get() + 1);
            adj.set_value(adj.value() + 8.0);
            if n.get() > 180 { glib::ControlFlow::Break } else { glib::ControlFlow::Continue }
        });
    }));
    shot(10200, "8-live-scroll.png");
    step(12400, "grid view", Box::new(|d| {
        d.set_live(false);
        d.set_sections(false);
        d.set_grid(true);
    }));
    step(13200, "grid: remove the first shown", Box::new(|d| {
        if let Some(i) = d.selection.item(0).and_then(|o| d.store.find(&o)) {
            d.store.remove(i);
        }
    }));
    shot(13280, "9-grid-remove-mid.png");
    step(14200, "grid: narrower (fewer columns)", Box::new(|d| {
        if let Some(a) = &d.animator {
            a.set_margin_end(300);
        }
    }));
    shot(14300, "10-grid-reflow-mid.png");
    step(15400, "grid: shuffle", Box::new(|d| d.shuffle()));
    let (r, app, w, d, t) = (recorder, app.clone(), window.clone(), demo.clone(), tour.clone());
    at(17000, Box::new(move || {
        let selected = d.selection.selection();
        println!("end: {} items, {} selected", d.store.n_items(), selected.size());
        if let Some(rec) = r.take() {
            rec.finish(w.frame_clock().map_or(0, |c| c.frame_time()));
        }
        t.summary();
        w.close();
        app.quit();
    }));
    tour.start();
}

fn main() -> glib::ExitCode {
    let scripted = std::env::var_os("SMTH_BENCH").is_some() || std::env::var_os("SMTH_DEMO").is_some();
    let flags = if scripted { gio::ApplicationFlags::NON_UNIQUE } else { gio::ApplicationFlags::empty() };
    let app = adw::Application::builder().application_id("org.example.LongList").flags(flags).build();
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
    app.run_with_args::<&str>(&[])
}
