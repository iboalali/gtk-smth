//! Shared elements in the cells of a stock `GtkColumnView`: an element made by a
//! column's factory opens into a page above the view and closes into its cell again,
//! as one content that moves and as a container transform; the way back when the row
//! was scrolled away (it flies over the edge of the rows, below the header, in its
//! column), sorted by a column (what a click on the column's header does, through a
//! `GtkSortListModel`), removed from the model, a cell widget given another item in the
//! middle of the flight, `Resolve::Reveal` and `Resolve::ScrollTo` with the column view,
//! right to left; cut off by the header and by the columns the view is scrolled past.
//! GTK runs on the main thread, so this test has its own `main` (`harness = false`).
//! Without a display it is skipped; it fails on any GTK warning or critical.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{Rect, Resolve, SharedElement, SharedKey, SharedMode, SharedTransition, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// A frame clock's last frame drawn: (counter, time).
type LastFrame = Rc<Cell<(i64, i64)>>;

thread_local! {
    /// Each frame clock watched, with its last frame drawn.
    static DRAWN: RefCell<Vec<(gtk::gdk::FrameClock, LastFrame)>> = const { RefCell::new(Vec::new()) };
}

/// Keep the time of each frame `widget`'s frame clock draws, as its animations saw it
/// (`frame_time()` in the frame: the clock's smoothed time. The timings' frame time is
/// when the frame began, and `frame_time()` read after the frame, late on a busy
/// machine, is an updated time; neither is what the animations were at).
fn watch_frames(widget: &impl IsA<gtk::Widget>) -> LastFrame {
    let clock = widget.frame_clock().expect("realized");
    DRAWN.with_borrow_mut(|drawn| {
        if let Some((_, last)) = drawn.iter().find(|(c, _)| *c == clock) {
            return last.clone();
        }
        let last = Rc::new(Cell::new((-1, 0)));
        let l = last.clone();
        clock.connect_after_paint(move |c| l.set((c.frame_counter(), c.frame_time())));
        drawn.push((clock, last.clone()));
        last
    })
}

/// The frame clock's time of the last frame drawn (µs; see [`watch_frames`]).
fn drawn_at(widget: &impl IsA<gtk::Widget>) -> i64 {
    let clock = widget.frame_clock().expect("realized");
    let (counter, time) = watch_frames(widget).get();
    assert_eq!(counter, clock.frame_counter(), "the frame's time was kept");
    time
}

/// Run until `widget`'s frame clock has drawn `n` more frames.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    watch_frames(widget);
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

/// Where two boxes overlap.
fn overlap(a: Rect, b: Rect) -> Rect {
    let (x, y) = (a.x.max(b.x), a.y.max(b.y));
    Rect::new(x, y, (a.x + a.w).min(b.x + b.w) - x, (a.y + a.h).min(b.y + b.h) - y)
}

const ITEMS: u32 = 2000;

/// The number in an item ("Row 12": 12).
fn number(object: &glib::Object) -> u32 {
    object.downcast_ref::<gtk::StringObject>().unwrap().string().trim_start_matches("Row ").parse().unwrap()
}

/// A window with a layer around an overlay: a column view of 2000 items in a scrolled
/// window, three columns (280, 220 and 400 px wide: wider than the window, it scrolls
/// sideways too), the middle one's cells shared elements with their item for a key, sortable by the
/// item's number; above it a page with a large element that gets the key of the item it
/// shows. The page is shown and hidden with transitions the scene begins itself.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    columns: gtk::ColumnView,
    named: gtk::ColumnViewColumn,
    scrolled: gtk::ScrolledWindow,
    store: gio::ListStore,
    page: gtk::Box,
    hero: SharedElement,
    asked: Rc<RefCell<Vec<SharedKey>>>,
    finished: Rc<Cell<(u32, u32)>>,
}

impl Scene {
    fn new(mode: SharedMode, rtl: bool) -> Scene {
        let store = gio::ListStore::new::<gtk::StringObject>();
        let items: Vec<gtk::StringObject> = (0..ITEMS).map(|n| gtk::StringObject::new(&format!("Row {n}"))).collect();
        store.extend_from_slice(&items);
        let columns = gtk::ColumnView::new(None::<gtk::NoSelection>);
        let plain = |title: &str, width: i32| {
            let factory = gtk::SignalListItemFactory::new();
            factory.connect_setup(|_, item| {
                let item = item.downcast_ref::<gtk::ColumnViewCell>().unwrap();
                item.set_child(Some(&gtk::Label::builder().label("·").height_request(36).build()));
            });
            let column = gtk::ColumnViewColumn::new(Some(title), Some(factory));
            column.set_fixed_width(width);
            column
        };
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let label = gtk::Label::builder().xalign(0.0).height_request(36).css_classes(["card"]).build();
            let element = SharedElement::unkeyed();
            element.set_child(Some(label));
            element.set_mode(mode);
            element.set_radius(8.0);
            item.set_child(Some(&element));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            let element = item.child().and_downcast::<SharedElement>().unwrap();
            let object = item.item().unwrap();
            element.child().and_downcast::<gtk::Label>().unwrap().set_label(&object.downcast_ref::<gtk::StringObject>().unwrap().string());
            // The key is the item the cell shows now.
            element.set_key_item(Some(&object));
        });
        factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ColumnViewCell>().unwrap();
            item.child().and_downcast::<SharedElement>().unwrap().clear_shared_key();
        });
        let named = gtk::ColumnViewColumn::new(Some("Name"), Some(factory));
        named.set_fixed_width(220);
        named.set_sorter(Some(&gtk::CustomSorter::new(|a, b| number(a).cmp(&number(b)).into())));
        columns.append_column(&plain("Before", 280));
        columns.append_column(&named);
        columns.append_column(&plain("After", 400));
        // (Sorted by what the column view's header says: a click on it sorts.)
        let sorted = gtk::SortListModel::new(Some(store.clone()), columns.sorter());
        columns.set_model(Some(&gtk::NoSelection::new(Some(sorted))));
        let scrolled = gtk::ScrolledWindow::builder().vexpand(true).child(&columns).build();
        // Something above the view: its top edge isn't the window's.
        let elsewhere = gtk::Label::builder().label("Elsewhere").height_request(44).build();
        let below = gtk::Box::new(gtk::Orientation::Vertical, 0);
        below.append(&elsewhere);
        below.append(&scrolled);

        let hero = SharedElement::unkeyed();
        hero.set_child(Some(gtk::Label::builder().label("Open").height_request(220).hexpand(true).css_classes(["card"]).build()));
        hero.set_mode(mode);
        hero.set_valign(gtk::Align::Start);
        hero.set_margin_top(30);
        hero.set_margin_start(20);
        hero.set_margin_end(20);
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["view"]).visible(false).build();
        page.append(&hero);
        let over = gtk::Overlay::builder().child(&below).build();
        over.add_overlay(&page);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&over));
        if rtl {
            layer.set_direction(gtk::TextDirection::Rtl);
            columns.set_direction(gtk::TextDirection::Rtl);
        }
        let window = gtk::Window::builder().child(&layer).default_width(520).default_height(520).build();
        window.present();
        wait_for("shown", || columns.is_mapped() && columns.height() > 100);
        frames(&layer, 3);

        let asked: Rc<RefCell<Vec<SharedKey>>> = Rc::default();
        let finished = Rc::new(Cell::new((0, 0)));
        let f = finished.clone();
        layer.connect_transition_finished(move |_, _, committed| {
            let (yes, no) = f.get();
            f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        });
        Scene { window, layer, columns, named, scrolled, store, page, hero, asked, finished }
    }

    fn item(&self, n: u32) -> glib::Object {
        self.store.item(n).expect("an item")
    }

    /// The cell elements that are there now.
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

    /// The cell element that shows `item` now.
    fn cell_of(&self, item: &glib::Object) -> Option<SharedElement> {
        self.cells().into_iter().find(|e| e.is_mapped() && e.key_item().as_ref() == Some(item))
    }

    fn scroll_to(&self, position: u32) {
        self.columns.scroll_to(position, None::<&gtk::ColumnViewColumn>, gtk::ListScrollFlags::NONE, None);
        frames(&self.layer, 3);
    }

    /// Where the rows are drawn and seen: below the header, within the view.
    fn rows(&self) -> Rect {
        let mut child = self.columns.first_child();
        while let Some(c) = child {
            if c.is::<gtk::ListView>() {
                return overlap(bounds(&c, &self.layer), bounds(&self.scrolled, &self.layer));
            }
            child = c.next_sibling();
        }
        panic!("a column view's rows are a list view")
    }

    /// The middle column's left and right edges, now.
    fn column_x(&self) -> f64 {
        let cell = self.cells().into_iter().find(|e| e.is_mapped()).expect("a cell");
        bounds(&cell, &self.layer).x
    }

    /// Open `item`'s page; returns after the first frame that shows it.
    fn open(&self, item: &glib::Object) -> SharedTransition {
        let key = SharedKey::item(item);
        self.hero.set_shared_key(Some(key.clone()));
        let t = self.layer.begin_transition_for([key]);
        self.page.set_visible(true);
        frames(&self.layer, 1);
        t
    }

    /// Back to the view.
    fn close(&self) -> SharedTransition {
        let key = self.hero.shared_key().expect("something is open");
        let t = self.layer.begin_transition_for([key]);
        self.page.set_visible(false);
        frames(&self.layer, 1);
        t
    }

    fn opened(&self, item: &glib::Object) {
        self.open(item);
        self.landed();
    }

    fn flight(&self) -> FlightInfo {
        let flights = self.layer.shared_flights();
        assert_eq!(flights.len(), 1, "one flight: {flights:?}");
        flights[0].clone()
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
    }

    fn all_in_place(&self) -> bool {
        self.cells().iter().chain([&self.hero]).all(|e| !e.is_hidden_in_place() && !e.is_in_flight())
    }

    /// Say `said` when the layer asks about `item`'s key.
    fn answer(&self, item: &glib::Object, said: Resolve) {
        let (item, asked) = (item.clone(), self.asked.clone());
        self.layer.connect_resolve(move |_, key| {
            asked.borrow_mut().push(key.clone());
            if key.as_item() == Some(&item) { said.clone() } else { Resolve::Auto }
        });
    }
}

fn cells_open_and_close() {
    for mode in [SharedMode::Element, SharedMode::Bounds] {
        let s = Scene::new(mode, false);
        let item = s.item(5);
        let cell = s.cell_of(&item).expect("row 5 is built");
        let cell_rect = bounds(&cell, &s.layer);
        let t = s.open(&item);
        let f = s.flight();
        assert!(close(f.source, cell_rect, 0.5), "{mode:?}: from the cell: {:?} vs {cell_rect:?}", f.source);
        assert_eq!(f.bounds, mode == SharedMode::Bounds);
        assert!(!f.to_place && !f.lost, "{mode:?}: {f:?}");
        assert!(cell.is_hidden_in_place() && s.hero.is_hidden_in_place());
        s.landed();
        assert!(t.is_finished() && s.all_in_place());
        let hero_rect = bounds(&s.hero, &s.layer);
        let t = s.close();
        let f = s.flight();
        assert!(close(f.source, hero_rect, 0.5) && close(f.target.unwrap(), cell_rect, 0.5), "{mode:?}: into its cell: {f:?}");
        s.landed();
        assert!(t.is_finished() && s.all_in_place());
        wait_for("told", || s.finished.get() == (2, 0));
        assert!(s.asked.borrow().is_empty());
        s.window.destroy();
    }
}

fn back_over_the_edge_of_the_rows() {
    for (mode, rtl) in [(SharedMode::Element, false), (SharedMode::Bounds, false), (SharedMode::Element, true)] {
        let what = format!("{mode:?}, right to left {rtl}");
        let s = Scene::new(mode, rtl);
        let item = s.item(4);
        let cell_rect = bounds(&s.cell_of(&item).unwrap(), &s.layer);
        s.opened(&item);
        s.scroll_to(1000);
        assert!(s.cell_of(&item).is_none(), "{what}: its row has no widgets any more");
        let rows = s.rows();
        s.close();
        frames(&s.layer, 3);
        let f = s.flight();
        let to = f.target.expect("somewhere to go");
        assert!(f.to_place && !f.lost, "{what}: {f:?}");
        // Above the rows: below the header, not above it.
        assert!((to.y + to.h - rows.y).abs() < 0.5, "{what}: just above the rows: {to:?} vs {rows:?}");
        assert!((to.x - cell_rect.x).abs() < 0.5 && (to.w - cell_rect.w).abs() < 0.5, "{what}: in its column: {to:?} vs {cell_rect:?}");
        wait_for("nearly there", || s.layer.shared_flights().first().is_none_or(|f| f.progress > 0.9));
        if let Some(f) = s.layer.shared_flights().first() {
            let clip = f.clip.expect("cut off");
            assert!(clip.y > rows.y - 20.0 && clip.y <= rows.y + 0.5, "{what}: by the rows' edge, not the header's: {clip:?} vs {rows:?}");
        }
        s.landed();
        assert!(s.all_in_place(), "{what}");

        // Further down.
        let item = s.item(1004);
        s.opened(&item);
        s.scroll_to(0);
        s.close();
        frames(&s.layer, 3);
        let to = s.flight().target.unwrap();
        assert!((to.y - (rows.y + rows.h)).abs() < 0.5 && (to.x - cell_rect.x).abs() < 0.5, "{what}: just below the rows: {to:?} vs {rows:?}");
        s.landed();
        s.window.destroy();
    }
}

/// Close the page and check that the element goes to where its item's row is now: into
/// its cell if it is built, else over the edge of the rows it is beyond (`below`).
fn back_to_where_its_row_is(s: &Scene, item: &glib::Object, below: bool, what: &str) {
    let cell = s.cell_of(item).map(|c| bounds(&c, &s.layer));
    let rows = s.rows();
    s.close();
    frames(&s.layer, 3);
    let f = s.flight();
    let to = f.target.unwrap_or_else(|| panic!("{what}: somewhere to go: {f:?}"));
    match cell {
        Some(cell) => assert!(!f.to_place && close(to, cell, 0.5), "{what}: into its cell: {f:?}"),
        None if below => assert!(f.to_place && (to.y - (rows.y + rows.h)).abs() < 0.5, "{what}: over the bottom edge: {f:?}"),
        None => assert!(f.to_place && (to.y + to.h - rows.y).abs() < 0.5, "{what}: over the top edge: {f:?}"),
    }
    s.landed();
    assert!(s.all_in_place(), "{what}");
}

fn sorted_by_its_header() {
    let s = Scene::new(SharedMode::Bounds, false);
    // (Scrolled a little: sorted at the very top, a stock column view shows no rows
    // until it is scrolled, with or without shared elements; GTK 4.22.)
    s.scrolled.vadjustment().set_value(100.0);
    frames(&s.layer, 3);
    let item = s.item(5);
    s.opened(&item);
    // What a click on the column's header does: the view is sorted by the column, the
    // other way round. (A stock column view stays with the rows it showed: they are
    // at the far end now.)
    s.columns.sort_by_column(Some(&s.named), gtk::SortType::Descending);
    frames(&s.layer, 3);
    assert!(s.cells().iter().any(|e| e.is_mapped()), "rows are shown");
    back_to_where_its_row_is(&s, &item, true, "sorted");
    // The view at the top of the sorted rows: the item's row isn't built.
    s.opened(&item);
    s.scroll_to(0);
    assert!(s.cell_of(&item).is_none(), "at the far end");
    back_to_where_its_row_is(&s, &item, true, "sorted, at the top");
    // Sorted back while the page is open.
    s.opened(&item);
    s.columns.sort_by_column(Some(&s.named), gtk::SortType::Ascending);
    frames(&s.layer, 3);
    back_to_where_its_row_is(&s, &item, false, "sorted back");
    s.window.destroy();
}

fn removed_and_recycled() {
    // Removed while the page is open: lost, it fades where it is.
    let s = Scene::new(SharedMode::Element, false);
    let item = s.item(5);
    s.opened(&item);
    s.store.remove(5);
    frames(&s.layer, 2);
    s.close();
    frames(&s.layer, 2);
    assert!(s.layer.shared_flights().iter().all(|f| f.lost || f.stage != "flying"), "{:?}", s.layer.shared_flights());
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();

    // The view is scrolled far in the middle of the way back: the cell it flies to is
    // given another item. It goes on over the top edge, without standing still or a
    // jump, and is never turned inside out.
    let s = Scene::new(SharedMode::Bounds, false);
    let item = s.item(4);
    let cell = s.cell_of(&item).unwrap();
    s.opened(&item);
    s.close();
    wait_for("on the way", || s.flight().progress > 0.2);
    // (Each box with its frame's frame clock time, µs.)
    let now = || (s.flight().rect, drawn_at(&s.layer));
    let a = now();
    frames(&s.layer, 1);
    let b = now();
    s.columns.scroll_to(1500, None::<&gtk::ColumnViewColumn>, gtk::ListScrollFlags::NONE, None);
    frames(&s.layer, 1);
    let c = now();
    // How far it went per refresh interval (60 Hz): a frame that came late is a longer
    // step, as much longer as the time that went by, which is no jump.
    let step = |p: (Rect, i64), q: (Rect, i64)| {
        let apart = [(p.0.x - q.0.x).abs(), (p.0.y - q.0.y).abs(), (p.0.w - q.0.w).abs(), (p.0.h - q.0.h).abs()].into_iter().fold(0.0, f64::max);
        apart / ((q.1 - p.1) as f64 / 16_667.0).max(1.0)
    };
    assert!(step(b, c) < 3.0 * step(a, b) + 6.0, "no jump: {a:?} {b:?} {c:?}");
    frames(&s.layer, 1);
    assert!(cell.key_item().as_ref() != Some(&item) && !cell.is_hidden_in_place(), "the cell draws its new item");
    let f = s.flight();
    let rows = s.rows();
    let to = f.target.unwrap();
    assert!(f.to_place && !f.lost && (to.y + to.h - rows.y).abs() < 0.5, "over the top edge: {f:?}");
    while !s.layer.shared_flights().is_empty() {
        let r = s.flight().rect;
        assert!(r.w >= 0.0 && r.h >= 0.0, "{r:?}");
        frames(&s.layer, 1);
    }
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();
}

fn reveal_and_scroll_to() {
    for by_position in [false, true] {
        let s = Scene::new(SharedMode::Element, false);
        let item = s.item(700);
        s.scroll_to(700);
        s.opened(&item);
        s.scroll_to(0);
        assert!(s.cell_of(&item).is_none());
        if by_position {
            s.answer(&item, Resolve::ScrollTo { list: s.columns.clone().upcast(), position: 700 });
        } else {
            s.answer(&item, Resolve::Reveal);
        }
        let t = s.close();
        wait_for("the row", || s.cell_of(&item).is_some());
        frames(&s.layer, 2);
        let cell_rect = bounds(&s.cell_of(&item).unwrap(), &s.layer);
        let rows = s.rows();
        assert!(cell_rect.y >= rows.y - 0.5 && cell_rect.y + cell_rect.h <= rows.y + rows.h + 0.5, "by position {by_position}: the row shows below the header: {cell_rect:?} in {rows:?}");
        let f = s.flight();
        assert!(!f.to_place && close(f.target.unwrap(), cell_rect, 0.5), "by position {by_position}: {f:?}");
        s.landed();
        assert!(t.is_finished() && s.all_in_place());
        assert_eq!(*s.asked.borrow(), [SharedKey::item(&item)]);
        s.window.destroy();
    }
}

fn cut_off_by_the_header_and_the_columns() {
    let s = Scene::new(SharedMode::Element, false);
    // Scrolled sideways: the middle column is cut off on the left.
    s.scrolled.hadjustment().set_value(340.0);
    frames(&s.layer, 3);
    let rows = s.rows();
    assert!(s.column_x() < rows.x, "the column is partly scrolled away: {} vs {rows:?}", s.column_x());
    let item = s.item(3);
    let t = s.open(&item);
    let f = s.flight();
    let clip = f.clip.expect("cut off where it starts");
    assert!((clip.x - rows.x).abs() < 0.5 && (clip.y - rows.y).abs() < 0.5, "by the view's side and the header: {clip:?} vs {rows:?}");
    s.landed();
    assert!(t.is_finished());
    // Scrolled down by half a row: its row is half under the header. Back into it, cut
    // off by the header's edge, not the scrolled window's.
    s.scrolled.hadjustment().set_value(0.0);
    let cell_rect = bounds(&s.cell_of(&item).unwrap(), &s.layer);
    s.scrolled.vadjustment().set_value(cell_rect.y - rows.y + cell_rect.h / 2.0);
    frames(&s.layer, 3);
    let now = bounds(&s.cell_of(&item).unwrap(), &s.layer);
    assert!(now.y < rows.y && now.y + now.h > rows.y, "half under the header: {now:?} vs {rows:?}");
    s.close();
    wait_for("nearly there", || s.layer.shared_flights().first().is_none_or(|f| f.progress > 0.9));
    if let Some(f) = s.layer.shared_flights().first() {
        let clip = f.clip.expect("cut off");
        assert!(clip.y > rows.y - 20.0 && clip.y <= rows.y + 0.5, "by the header: {clip:?} vs {rows:?}");
    }
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the shared element column view tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    gtk_smth::init();
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 6] = [
        ("cells_open_and_close", cells_open_and_close),
        ("back_over_the_edge_of_the_rows", back_over_the_edge_of_the_rows),
        ("sorted_by_its_header", sorted_by_its_header),
        ("removed_and_recycled", removed_and_recycled),
        ("reveal_and_scroll_to", reveal_and_scroll_to),
        ("cut_off_by_the_header_and_the_columns", cut_off_by_the_header_and_the_columns),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
