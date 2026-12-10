//! Shared elements in lists: an element in a row of a stock `GtkListView` or
//! `GtkGridView` (rows that are recycled; with and without `ListAnimator` around it) and
//! in an `AnimatedContainer` opens into a page above the list and closes into its row
//! again, as one content that moves and as a container transform. The way back when
//! the row was scrolled elsewhere, has no widget any more (it flies over the list's
//! edge; `Resolve::Reveal` scrolls the list to it; the other answers of the layer's
//! `resolve` signal), was removed from the model, or the list was sorted while the page
//! was open; a row widget that is given another item in the middle of a flight; reduced
//! motion and animations off. Everything is paired by the model item, never by the
//! widget. GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped; it fails on any GTK warning or
//! critical.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{AnimatedContainer, ChildLayout, ListAnimator, Rect, Resolve, SharedElement, SharedFallback, SharedKey, SharedMode, SharedTransition, TransitionLayer};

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

fn settings() -> gtk::Settings {
    gtk::Settings::default().unwrap()
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    List,
    Grid,
}

const ITEMS: u32 = 2000;

/// A window with a layer around an overlay: a list (or grid) view of 2000 items, each
/// row a shared element with its item for a key, and above it a page with a large
/// element that gets the key of the item it shows. The page is shown and hidden with
/// transitions the scene begins itself; the list stays mapped under it.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    list: gtk::Widget,
    scrolled: gtk::ScrolledWindow,
    store: gio::ListStore,
    page: gtk::Box,
    hero: SharedElement,
    elsewhere: gtk::Label,
    /// Row elements bound, and rebound to another item, so far.
    binds: Rc<Cell<u32>>,
    asked: Rc<RefCell<Vec<SharedKey>>>,
    finished: Rc<Cell<(u32, u32)>>,
}

impl Scene {
    fn new(kind: Kind, animate: bool, mode: SharedMode) -> Scene {
        let store = gio::ListStore::new::<gtk::StringObject>();
        let items: Vec<gtk::StringObject> = (0..ITEMS).map(|n| gtk::StringObject::new(&format!("Row {n}"))).collect();
        store.extend_from_slice(&items);
        let binds = Rc::new(Cell::new(0));
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let label = gtk::Label::builder().xalign(0.0).height_request(36).width_request(100).css_classes(["card"]).build();
            let element = SharedElement::unkeyed();
            element.set_child(Some(label));
            element.set_mode(mode);
            element.set_radius(8.0);
            item.set_child(Some(&element));
        });
        let b = binds.clone();
        factory.connect_bind(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let element = item.child().and_downcast::<SharedElement>().unwrap();
            let object = item.item().unwrap();
            element.child().and_downcast::<gtk::Label>().unwrap().set_label(&object.downcast_ref::<gtk::StringObject>().unwrap().string());
            // The key is the item the row shows now.
            element.set_key_item(Some(&object));
            b.set(b.get() + 1);
        });
        factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            item.child().and_downcast::<SharedElement>().unwrap().clear_shared_key();
        });
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let list: gtk::Widget = match kind {
            Kind::List => gtk::ListView::new(Some(selection), Some(factory)).upcast(),
            Kind::Grid => {
                let grid = gtk::GridView::new(Some(selection), Some(factory));
                grid.set_min_columns(3);
                grid.set_max_columns(3);
                grid.upcast()
            }
        };
        let scrolled = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();
        let content: gtk::Widget = if animate {
            let animator = ListAnimator::new();
            animator.set_child(Some(&scrolled));
            animator.set_list(Some(&list));
            animator.upcast()
        } else {
            scrolled.clone().upcast()
        };
        // Something above the list: its top edge isn't the window's.
        let elsewhere = gtk::Label::builder().label("Elsewhere").height_request(44).build();
        let below = gtk::Box::new(gtk::Orientation::Vertical, 0);
        below.append(&elsewhere);
        below.append(&content);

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
        let window = gtk::Window::builder().child(&layer).default_width(420).default_height(520).build();
        window.present();
        wait_for("shown", || list.is_mapped() && list.height() > 100);
        frames(&layer, 3);

        let asked: Rc<RefCell<Vec<SharedKey>>> = Rc::default();
        let finished = Rc::new(Cell::new((0, 0)));
        let f = finished.clone();
        layer.connect_transition_finished(move |_, _, committed| {
            let (yes, no) = f.get();
            f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        });
        Scene { window, layer, list, scrolled, store, page, hero, elsewhere, binds, asked, finished }
    }

    fn item(&self, position: u32) -> glib::Object {
        self.store.item(position).expect("an item")
    }

    /// The row elements that are there now.
    fn rows(&self) -> Vec<SharedElement> {
        let mut found = Vec::new();
        let mut row = self.list.first_child();
        while let Some(r) = row {
            row = r.next_sibling();
            if let Some(element) = r.first_child().and_downcast::<SharedElement>() {
                found.push(element);
            }
        }
        found
    }

    /// The row element that shows `item` now.
    fn row_of(&self, item: &glib::Object) -> Option<SharedElement> {
        self.rows().into_iter().find(|e| e.is_mapped() && e.key_item().as_ref() == Some(item))
    }

    fn scroll_to(&self, position: u32) {
        match self.list.downcast_ref::<gtk::ListView>() {
            Some(list) => list.scroll_to(position, gtk::ListScrollFlags::NONE, None),
            None => self.list.downcast_ref::<gtk::GridView>().unwrap().scroll_to(position, gtk::ListScrollFlags::NONE, None),
        }
        frames(&self.layer, 3);
    }

    /// The other way round. (As two changes, the way a model that is filled again does
    /// it: every row is bound again. One splice of the same items leaves a stock list
    /// view without rows that show.)
    fn reverse(&self) {
        let mut items: Vec<glib::Object> = (0..self.store.n_items()).map(|n| self.item(n)).collect();
        items.reverse();
        self.store.remove_all();
        self.store.extend_from_slice(&items);
    }

    fn scroll(&self) -> f64 {
        self.scrolled.vadjustment().value()
    }

    /// What the list shows of itself (layer coordinates).
    fn view(&self) -> Rect {
        bounds(&self.scrolled, &self.layer)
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

    /// Back to the list.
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

    /// Nothing is left out of its place: no row and not the page's element.
    fn all_in_place(&self) -> bool {
        self.rows().iter().chain([&self.hero]).all(|e| !e.is_hidden_in_place() && !e.is_in_flight())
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

fn opens_and_closes(kind: Kind, animate: bool, mode: SharedMode) {
    let s = Scene::new(kind, animate, mode);
    let what = format!("{kind:?}, animator {animate}, {mode:?}");
    let item = s.item(5);
    let row = s.row_of(&item).expect("row 5 is built");
    let row_rect = bounds(&row, &s.layer);
    let t = s.open(&item);
    let f = s.flight();
    assert_eq!(f.key, SharedKey::item(&item), "{what}");
    assert_eq!(f.stage, "flying", "{what}");
    assert!(close(f.source, row_rect, 0.5), "{what}: from the row: {:?} vs {row_rect:?}", f.source);
    assert!(close(f.rect, row_rect, 2.0), "{what}: starts in the row's box: {:?}", f.rect);
    assert_eq!(f.bounds, mode == SharedMode::Bounds, "{what}");
    assert!(!f.to_place && !f.lost && f.clip.is_none(), "{what}: {f:?}");
    assert!(row.is_hidden_in_place() && s.hero.is_hidden_in_place(), "{what}");
    s.landed();
    let hero_rect = bounds(&s.hero, &s.layer);
    assert!(t.is_finished() && s.all_in_place(), "{what}");
    assert!(hero_rect.h > 4.0 * row_rect.h, "{what}");

    // And back: into the row that shows the item.
    let t = s.close();
    let f = s.flight();
    assert!(close(f.source, hero_rect, 0.5) && close(f.target.unwrap(), row_rect, 0.5), "{what}: {f:?}");
    assert!(close(f.rect, hero_rect, 2.0), "{what}: starts where the page had it: {:?}", f.rect);
    assert!(row.is_hidden_in_place(), "{what}");
    frames(&s.layer, 3);
    let f = s.flight();
    assert!(f.progress > 0.05 && f.progress < 0.99 && f.rect.h < hero_rect.h - 2.0 && f.rect.h > row_rect.h + 2.0, "{what}: on the way: {f:?}");
    s.landed();
    assert!(t.is_finished() && s.all_in_place(), "{what}");
    wait_for("told", || s.finished.get() == (2, 0));
    assert!(s.asked.borrow().is_empty());
    s.window.destroy();
}

fn rows_open_and_close() {
    opens_and_closes(Kind::List, false, SharedMode::Element);
    opens_and_closes(Kind::List, true, SharedMode::Element);
    opens_and_closes(Kind::List, false, SharedMode::Bounds);
    opens_and_closes(Kind::List, true, SharedMode::Bounds);
    opens_and_closes(Kind::Grid, false, SharedMode::Element);
    opens_and_closes(Kind::Grid, true, SharedMode::Bounds);
}

fn back_to_a_row_that_was_scrolled() {
    for animate in [false, true] {
        let s = Scene::new(Kind::List, animate, SharedMode::Element);
        let item = s.item(6);
        let before = bounds(&s.row_of(&item).unwrap(), &s.layer);
        s.opened(&item);
        // The list is scrolled under the page: the row is somewhere else now, and the
        // top edge of the list cuts it in half.
        let step = before.y - s.view().y + before.h / 2.0;
        s.scrolled.vadjustment().set_value(step);
        frames(&s.layer, 3);
        let row = s.row_of(&item).expect("still built");
        let now = bounds(&row, &s.layer);
        assert!((now.y - (before.y - step)).abs() < 1.0 && now.y < s.view().y, "scrolled: {now:?}");
        s.close();
        let f = s.flight();
        assert!(close(f.target.unwrap(), now, 0.5), "to where the row is now: {f:?}");
        assert!(!f.to_place);
        // It goes in under the list's edge: cut off by nothing at first, by what the
        // list shows at the end.
        wait_for("nearly there", || s.layer.shared_flights().first().is_none_or(|f| f.progress > 0.9));
        if let Some(f) = s.layer.shared_flights().first() {
            let clip = f.clip.expect("cut off on the way in");
            let view = s.view();
            assert!(clip.y > 0.5 * view.y && clip.y <= view.y + 0.5, "nearly the list's own edge: {clip:?} vs {view:?}");
        }
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();
    }
}

fn back_to_a_row_that_is_not_built() {
    for (kind, animate, mode) in [(Kind::List, false, SharedMode::Element), (Kind::List, true, SharedMode::Bounds), (Kind::Grid, false, SharedMode::Element), (Kind::Grid, true, SharedMode::Element)] {
        let what = format!("{kind:?}, animator {animate}, {mode:?}");
        let s = Scene::new(kind, animate, mode);
        let counted = Rc::new(Cell::new(0));
        let c = counted.clone();
        s.layer.connect_resolve(move |_, _| {
            c.set(c.get() + 1);
            Resolve::Auto
        });
        // Further up: the list was scrolled far down while the page was open.
        let item = s.item(4);
        let row_rect = bounds(&s.row_of(&item).unwrap(), &s.layer);
        s.opened(&item);
        let hero_rect = bounds(&s.hero, &s.layer);
        s.scroll_to(1000);
        assert!(s.row_of(&item).is_none(), "{what}: the row has no widget any more");
        let scrolled = s.scroll();
        let t = s.close();
        frames(&s.layer, 3);
        let f = s.flight();
        let view = s.view();
        let to = f.target.expect("somewhere to go");
        assert!(f.to_place && f.stage == "flying" && !f.lost, "{what}: {f:?}");
        assert!((to.y + to.h - view.y).abs() < 0.5, "{what}: just above the list: {to:?} vs {view:?}");
        assert!((to.w - row_rect.w).abs() < 0.5 && (to.h - row_rect.h).abs() < 0.5 && (to.x - row_rect.x).abs() < 0.5, "{what}: a row's box, in its column: {to:?} vs {row_rect:?}");
        assert!(close(f.source, hero_rect, 0.5), "{what}");
        assert_eq!(f.bounds, mode == SharedMode::Bounds, "{what}");
        // Cut off by the list's edge at the end: it leaves under it.
        wait_for("nearly there", || s.layer.shared_flights().first().is_none_or(|f| f.progress > 0.9));
        if let Some(f) = s.layer.shared_flights().first() {
            let clip = f.clip.expect("cut off");
            assert!(clip.y > 0.5 * view.y && clip.y <= view.y + 0.5, "{what}: {clip:?} vs {view:?}");
        }
        s.landed();
        assert!(t.is_finished() && s.all_in_place(), "{what}");
        assert_eq!(s.scroll(), scrolled, "{what}: nothing was scrolled");
        assert_eq!(counted.get(), 1, "{what}: asked once");

        // Further down.
        let item = s.item(1004);
        s.opened(&item);
        s.scroll_to(0);
        assert!(s.row_of(&item).is_none());
        s.close();
        frames(&s.layer, 3);
        let f = s.flight();
        let to = f.target.unwrap();
        assert!(f.to_place && (to.y - (view.y + view.h)).abs() < 0.5, "{what}: just below the list: {to:?} vs {view:?}");
        if kind == Kind::Grid {
            // Position 1004 of three columns: the third.
            let second = bounds(&s.row_of(&s.item(2)).unwrap(), &s.layer);
            assert!((to.x - second.x).abs() < 0.5, "{what}: in its column: {to:?} vs {second:?}");
        }
        s.landed();
        assert!(s.all_in_place(), "{what}");
        s.window.destroy();
    }
}

/// Another list on the same model, without shared elements in its rows, comes first in
/// the window: the element goes back over the edge of the list whose rows have them.
fn another_list_on_the_same_model() {
    let s = Scene::new(Kind::List, false, SharedMode::Element);
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&gtk::Label::new(Some("plain"))));
    });
    let plain = gtk::ListView::new(Some(gtk::NoSelection::new(Some(s.store.clone()))), Some(factory));
    let plain_scrolled = gtk::ScrolledWindow::builder().child(&plain).height_request(80).build();
    s.elsewhere.parent().unwrap().downcast::<gtk::Box>().unwrap().prepend(&plain_scrolled);
    wait_for("the other list", || plain.is_mapped() && plain.height() > 0);
    frames(&s.layer, 3);
    let item = s.item(4);
    s.opened(&item);
    s.scroll_to(1000);
    assert!(s.row_of(&item).is_none(), "the row has no widget any more");
    s.close();
    frames(&s.layer, 3);
    let f = s.flight();
    let view = s.view();
    let to = f.target.expect("somewhere to go");
    assert!(f.to_place && f.stage == "flying" && !f.lost, "{f:?}");
    assert!((to.y + to.h - view.y).abs() < 0.5, "just above the list with the elements: {to:?} vs {view:?}");
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();
}

fn reveal_scrolls_to_the_row() {
    for (kind, animate, by_position) in [(Kind::List, false, false), (Kind::List, true, true), (Kind::Grid, true, false), (Kind::Grid, false, true)] {
        let what = format!("{kind:?}, animator {animate}, by position {by_position}");
        let s = Scene::new(kind, animate, SharedMode::Element);
        let item = s.item(700);
        s.scroll_to(700);
        s.opened(&item);
        s.scroll_to(0);
        assert!(s.row_of(&item).is_none(), "{what}");
        if by_position {
            // (The animator around the list will do as well as the list.)
            let list = if animate { s.scrolled.parent().unwrap() } else { s.list.clone() };
            s.answer(&item, Resolve::ScrollTo { list, position: 700 });
        } else {
            s.answer(&item, Resolve::Reveal);
        }
        let t = s.close();
        wait_for("the row", || s.row_of(&item).is_some());
        frames(&s.layer, 2);
        let row = s.row_of(&item).unwrap();
        let row_rect = bounds(&row, &s.layer);
        let view = s.view();
        assert!(row_rect.y >= view.y - 0.5 && row_rect.y + row_rect.h <= view.y + view.h + 0.5, "{what}: the row shows: {row_rect:?} in {view:?}");
        let f = s.flight();
        assert!(!f.to_place && f.stage == "flying", "{what}: {f:?}");
        assert!(close(f.target.unwrap(), row_rect, 0.5), "{what}: to the row: {f:?}");
        assert!(row.is_hidden_in_place(), "{what}");
        s.landed();
        assert!(t.is_finished() && s.all_in_place(), "{what}");
        assert!(s.scroll() > 1000.0, "{what}: the list stays scrolled");
        assert_eq!(*s.asked.borrow(), [SharedKey::item(&item)], "{what}: asked once, about this key");
        s.window.destroy();
    }
}

/// `Reveal` (and `ScrollTo`) in an app's own transition scroll the list between two
/// frames, right after one that was drawn, not in the update phase of the frame that
/// asks: the list binds the rows of its new place in `scroll_to` (two hundred and
/// more), which made that frame miss its refresh; the next frame lays them out with
/// nothing else to do then.
fn reveal_scrolls_between_frames() {
    for kind in [Kind::List, Kind::Grid] {
        let s = Scene::new(kind, false, SharedMode::Element);
        let item = s.item(700);
        s.scroll_to(700);
        s.opened(&item);
        s.scroll_to(0);
        let clock = s.layer.frame_clock().expect("realized");
        let in_frame = Rc::new(Cell::new(false));
        let asked_in = Rc::new(Cell::new(None));
        let (a, c, i) = (asked_in.clone(), clock.clone(), in_frame.clone());
        s.layer.connect_resolve(move |_, _| {
            a.set(Some((c.frame_counter(), i.get())));
            Resolve::Auto
        });
        s.answer(&item, Resolve::Reveal);
        // Each frame: its counter, and the rows bound so far at its start and its end
        // (before the layer's own handlers of the frame's end).
        let seen: Rc<RefCell<Vec<(i64, u32, u32)>>> = Rc::default();
        let (f, b, i) = (seen.clone(), s.binds.clone(), in_frame.clone());
        let before = clock.connect_before_paint(move |c| {
            i.set(true);
            f.borrow_mut().push((c.frame_counter(), b.get(), b.get()));
        });
        let (f, b, i) = (seen.clone(), s.binds.clone(), in_frame.clone());
        let after = clock.connect_after_paint(move |_| {
            i.set(false);
            if let Some(last) = f.borrow_mut().last_mut() {
                last.2 = b.get();
            }
        });
        let t = s.close();
        wait_for("the row", || s.row_of(&item).is_some());
        s.landed();
        clock.disconnect(before);
        clock.disconnect(after);
        let seen = seen.borrow();
        let (asked, asked_inside) = asked_in.get().expect("asked");
        assert!(asked_inside, "{kind:?}: asked in a frame, as before");
        let inside = seen.iter().filter(|(_, start, end)| end - start > 50).count();
        let between = seen.windows(2).position(|w| w[1].1 - w[0].2 > 50);
        assert_eq!(inside, 0, "{kind:?}: no frame binds the rows: {seen:?}");
        let between = between.unwrap_or_else(|| panic!("{kind:?}: the rows were bound between two frames: {seen:?}"));
        assert!(seen[between].0 >= asked, "{kind:?}: after the frame that asked ({asked}): {seen:?}");
        assert!(t.is_finished() && s.all_in_place() && s.scroll() > 1000.0, "{kind:?}");
        s.window.destroy();
    }
}

fn the_other_answers() {
    // A box.
    let s = Scene::new(Kind::List, false, SharedMode::Element);
    let item = s.item(3);
    s.opened(&item);
    s.scroll_to(900);
    let to = Rect::new(300.0, 10.0, 80.0, 24.0);
    // (The first handler that says anything but `Auto` has the say.)
    s.layer.connect_resolve(|_, _| Resolve::Auto);
    s.answer(&item, Resolve::Bounds(to));
    s.layer.connect_resolve(|_, _| Resolve::Lost);
    s.close();
    frames(&s.layer, 3);
    let f = s.flight();
    assert!(f.to_place && close(f.target.unwrap(), to, 0.01) && f.clip.is_none(), "{f:?}");
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();

    // A widget, wherever it is in each frame.
    let s = Scene::new(Kind::List, false, SharedMode::Bounds);
    let item = s.item(3);
    s.opened(&item);
    s.scroll_to(900);
    s.answer(&item, Resolve::Widget(s.elsewhere.clone().upcast()));
    s.close();
    frames(&s.layer, 3);
    let f = s.flight();
    assert!(f.to_place && f.bounds && close(f.target.unwrap(), bounds(&s.elsewhere, &s.layer), 0.5), "{f:?}");
    s.elsewhere.set_margin_top(20);
    frames(&s.layer, 2);
    if let Some(f) = s.layer.shared_flights().first() {
        assert!(close(f.target.unwrap(), bounds(&s.elsewhere, &s.layer), 0.5), "it follows the widget: {f:?}");
    }
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();

    // Nothing: it fades out where it is, at once.
    for fallback in [SharedFallback::RiseAndFade, SharedFallback::Fade] {
        let s = Scene::new(Kind::List, false, SharedMode::Element);
        s.layer.set_fallback(fallback);
        assert_eq!(s.layer.property::<SharedFallback>("fallback"), fallback);
        let item = s.item(3);
        s.opened(&item);
        let hero_rect = bounds(&s.hero, &s.layer);
        s.scroll_to(900);
        s.answer(&item, Resolve::Lost);
        let t = s.close();
        frames(&s.layer, 2);
        let f = s.flight();
        assert!(f.stage == "fading" && f.target.is_none() && close(f.rect, hero_rect, 0.5), "{f:?}");
        s.landed();
        assert!(t.is_finished() && s.all_in_place());
        s.window.destroy();
    }

    // The app brings the row itself, and says so.
    let s = Scene::new(Kind::List, false, SharedMode::Element);
    let item = s.item(3);
    s.opened(&item);
    s.scroll_to(900);
    let (list, wanted) = (s.list.clone().downcast::<gtk::ListView>().unwrap(), item.clone());
    s.layer.connect_resolve(move |_, key| {
        if key.as_item() != Some(&wanted) {
            return Resolve::Auto;
        }
        list.scroll_to(3, gtk::ListScrollFlags::NONE, None);
        Resolve::Wait
    });
    s.close();
    wait_for("the row", || s.row_of(&item).is_some());
    frames(&s.layer, 2);
    let f = s.flight();
    assert!(!f.to_place && close(f.target.unwrap(), bounds(&s.row_of(&item).unwrap(), &s.layer), 0.5), "{f:?}");
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();
}

fn removed_from_the_model() {
    let s = Scene::new(Kind::List, true, SharedMode::Element);
    s.layer.set_postpone_timeout(80);
    let item = s.item(5);
    s.opened(&item);
    let hero_rect = bounds(&s.hero, &s.layer);
    s.store.remove(5);
    frames(&s.layer, 2);
    let t = s.close();
    // Nothing has the item: it is waited for like any key that was named (it might be
    // on a page that is built late), then fades out where it was.
    let f = s.flight();
    assert!(f.stage == "waiting" && f.target.is_none() && close(f.rect, hero_rect, 0.5), "{f:?}");
    wait_for("given up", || s.layer.shared_flights().first().is_none_or(|f| f.stage == "fading"));
    s.landed();
    assert!(t.is_finished() && s.all_in_place());
    s.window.destroy();
}

fn sorted_while_the_page_is_open() {
    for animate in [false, true] {
        // The other way round: the row is at the far end, with no widget.
        let s = Scene::new(Kind::List, animate, SharedMode::Element);
        let item = s.item(5);
        s.opened(&item);
        s.reverse();
        frames(&s.layer, 3);
        assert!(s.row_of(&item).is_none());
        s.close();
        frames(&s.layer, 3);
        let f = s.flight();
        let view = s.view();
        assert!(f.to_place && (f.target.unwrap().y - (view.y + view.h)).abs() < 0.5, "animator {animate}: below the list now: {f:?}");
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();

        // Two rows change places. (A stock list view keeps a row's widget with its
        // item through one change; either way it is the item that counts.)
        let s = Scene::new(Kind::List, animate, SharedMode::Element);
        let item = s.item(5);
        let before = bounds(&s.row_of(&item).unwrap(), &s.layer);
        s.opened(&item);
        let other = s.item(9);
        s.store.splice(5, 5, &[other.clone(), s.item(6), s.item(7), s.item(8), item.clone()]);
        // (The animator's own animation of the two rows is over when the page closes.)
        wait_for("the rows", || s.row_of(&item).is_some());
        frames(&s.layer, 40);
        let row = s.row_of(&item).unwrap();
        let now = bounds(&row, &s.layer);
        assert!(now.y > before.y + 3.0 * before.h, "animator {animate}: the row is further down: {now:?}");
        s.close();
        let f = s.flight();
        assert!(!f.to_place && close(f.target.unwrap(), now, 0.5), "animator {animate}: to where the item's row is now: {f:?}");
        assert!(row.is_hidden_in_place() && s.rows().iter().filter(|e| e.is_hidden_in_place()).count() == 1);
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();
    }
}

/// The headless shell's refresh interval (µs; 60 Hz).
const REFRESH: f64 = 16_667.0;

/// The flight's box and the frame clock's time of the frame it is drawn in (µs).
#[derive(Clone, Copy, Debug)]
struct Stamped(Rect, i64);

fn stamped(s: &Scene) -> Stamped {
    Stamped(s.flight().rect, drawn_at(&s.layer))
}

/// How far the box went from `a` to `b`, per refresh interval: a frame that came late
/// (a busy machine, a frame that built rows) is a longer step on the flight's way, as
/// much longer as the time that went by, which is no jump. A step in a frame that came
/// on time counts in full.
fn step(a: Stamped, b: Stamped) -> f64 {
    apart(a.0, b.0) / ((b.1 - a.1) as f64 / REFRESH).max(1.0)
}

/// The flight's box in two frames running, for [`no_jump`].
fn pace(s: &Scene) -> (Stamped, Stamped) {
    let a = stamped(s);
    frames(&s.layer, 1);
    (a, stamped(s))
}

/// The flight goes on from where it was drawn, at about its pace (`pace` before the
/// change), in the two frames after a change.
fn no_jump(s: &Scene, pace: (Stamped, Stamped), what: &str) {
    let pace_step = step(pace.0, pace.1);
    let mut last = pace.1;
    for _ in 0..2 {
        frames(&s.layer, 1);
        let now = stamped(s);
        assert!(step(last, now) < 3.0 * pace_step + 6.0, "{what}: a jump: {last:?} then {now:?} (a frame before: {:?})", pace.0);
        last = now;
    }
}

/// The largest side of the difference between two boxes.
fn apart(a: Rect, b: Rect) -> f64 {
    [(a.x - b.x).abs(), (a.y - b.y).abs(), (a.w - b.w).abs(), (a.h - b.h).abs()].into_iter().fold(0.0, f64::max)
}

fn a_row_given_another_item_mid_flight() {
    for animate in [false, true] {
        // On the way back: the row the element flies to is given another item, and the
        // item's row is another widget near by. The flight goes on to that one.
        let s = Scene::new(Kind::List, animate, SharedMode::Element);
        let item = s.item(5);
        s.opened(&item);
        let widget = s.row_of(&item).unwrap();
        s.close();
        wait_for("on the way", || s.flight().progress > 0.25);
        let before = pace(&s);
        // (Taken out and put in again three rows further down, as two changes: the
        // row it was flying to is gone, or shows something else.)
        s.store.remove(5);
        s.store.insert(8, &item);
        no_jump(&s, before, "to another row");
        assert!(widget.key_item().as_ref() != Some(&item) || s.row_of(&item).as_ref() == Some(&widget), "animator {animate}");
        let f = s.flight();
        let row = s.row_of(&item).expect("the item's row");
        assert!(row.is_hidden_in_place() && s.rows().iter().filter(|e| e.is_hidden_in_place()).count() == 1, "animator {animate}: only the item's row waits for it");
        assert!(!f.to_place && !f.lost, "animator {animate}: {f:?}");
        if !animate {
            assert!(close(f.target.unwrap(), bounds(&row, &s.layer), 0.5), "to the row that shows the item now: {f:?}");
        }
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();

        // The item's row has no widget after the change: over the edge it goes.
        let s = Scene::new(Kind::List, animate, SharedMode::Bounds);
        let item = s.item(5);
        s.opened(&item);
        let widget = s.row_of(&item).unwrap();
        s.close();
        wait_for("on the way", || s.flight().progress > 0.25);
        let before = pace(&s);
        s.reverse();
        frames(&s.layer, 1);
        assert!(widget.key_item().as_ref() != Some(&item) && !widget.is_hidden_in_place() && !widget.is_in_flight(), "animator {animate}");
        no_jump(&s, (before.0, stamped(&s)), "over the edge");
        let f = s.flight();
        let view = s.view();
        assert!(f.to_place && !f.lost && (f.target.unwrap().y - (view.y + view.h)).abs() < 0.5, "animator {animate}: {f:?}");
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();

        // The item is gone altogether: the element goes on to where it was going, and
        // fades out.
        let s = Scene::new(Kind::List, animate, SharedMode::Element);
        let item = s.item(5);
        s.opened(&item);
        let widget = s.row_of(&item).unwrap();
        let row_rect = bounds(&widget, &s.layer);
        s.close();
        wait_for("on the way", || s.flight().progress > 0.25);
        s.store.remove(5);
        frames(&s.layer, 3);
        let f = s.flight();
        assert!(f.lost && !f.to_place && close(f.target.unwrap(), row_rect, 0.5), "animator {animate}: {f:?}");
        assert!(!s.rows().iter().any(|e| e.is_hidden_in_place()), "animator {animate}: no row is left with a hole");
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();

        // On the way there: the row it comes from is given another item. That row
        // draws its new item at once; the element flies on.
        let s = Scene::new(Kind::List, animate, SharedMode::Element);
        let item = s.item(5);
        let widget = s.row_of(&item).unwrap();
        let row_rect = bounds(&widget, &s.layer);
        s.open(&item);
        frames(&s.layer, 2);
        s.reverse();
        frames(&s.layer, 2);
        assert!(widget.key_item().as_ref() != Some(&item) && !widget.is_hidden_in_place() && !widget.is_in_flight(), "animator {animate}");
        let f = s.flight();
        assert!(close(f.source, row_rect, 0.5) && !f.lost, "animator {animate}: from where the row was: {f:?}");
        s.landed();
        assert!(s.all_in_place() && s.hero.is_mapped());
        s.window.destroy();
    }
}

/// The item goes away just before the flight back lands: the element still fades out
/// all the way (for as long as a fade on the way takes), not cut off when the
/// transition comes to rest.
fn lost_just_before_landing() {
    let s = Scene::new(Kind::List, false, SharedMode::Element);
    let item = s.item(5);
    s.opened(&item);
    s.close();
    wait_for("nearly there", || s.flight().progress > 0.97);
    s.store.remove(5);
    let lost_at = std::time::Instant::now();
    wait_for("lost", || s.layer.shared_flights().first().is_some_and(|f| f.lost));
    wait_for("faded", || s.layer.shared_flights().is_empty());
    let faded = lost_at.elapsed().as_secs_f64();
    // (LOST_FADE is 0.15 s; cut short when the transition rests, it was under 0.12.)
    assert!(faded > 0.14, "faded out in {faded} s");
    s.landed();
    assert!(s.all_in_place());
    s.window.destroy();
}

/// The list is scrolled in the middle of the flight back: the row widget the element
/// flies to is used for another item (that is what a list view does with the rows that
/// leave). It draws that item at once, in place; the element goes on, over the edge
/// its own row left by.
fn a_row_widget_is_not_its_item() {
    for (kind, mode) in [(Kind::List, SharedMode::Element), (Kind::Grid, SharedMode::Element), (Kind::List, SharedMode::Bounds)] {
        let s = Scene::new(kind, false, mode);
        let item = s.item(4);
        let widget = s.row_of(&item).unwrap();
        s.opened(&item);
        let binds = s.binds.get();
        s.close();
        wait_for("on the way", || s.flight().progress > 0.2);
        let before = pace(&s);
        assert!(widget.is_hidden_in_place());
        // (Far: a list view keeps some two hundred rows around what it shows.)
        match s.list.downcast_ref::<gtk::ListView>() {
            Some(list) => list.scroll_to(1500, gtk::ListScrollFlags::NONE, None),
            None => s.list.downcast_ref::<gtk::GridView>().unwrap().scroll_to(1500, gtk::ListScrollFlags::NONE, None),
        }
        // (It goes on in the frame that takes up the new place: it doesn't stand still
        // there, where the frame before drew it, and then rush on.)
        let step = apart(before.0.0, before.1.0);
        frames(&s.layer, 1);
        let moved = apart(before.1.0, s.flight().rect);
        assert!(moved > 0.25 * step, "{kind:?} {mode:?}: it stood still: {moved} after {step}");
        no_jump(&s, (before.1, stamped(&s)), "scrolled away");
        assert!(s.binds.get() > binds, "{kind:?}: rows were bound to other items");
        assert!(s.row_of(&item).is_none(), "{kind:?}");
        assert!(widget.key_item().as_ref() != Some(&item), "{kind:?}: the widget is another item's, or nobody's");
        assert!(!s.rows().iter().any(|e| e.is_hidden_in_place() || e.is_in_flight()), "{kind:?}: every row draws its own item");
        assert_eq!(s.layer.n_shared_elements(SharedKey::item(&item)), 0, "{kind:?}");
        let f = s.flight();
        let view = s.view();
        let to = f.target.unwrap();
        assert!(f.to_place && !f.lost && (to.y + to.h - view.y).abs() < 0.5, "{kind:?}: over the top edge: {f:?}");
        // (Never turned inside out on the rest of the way.)
        while !s.layer.shared_flights().is_empty() {
            let r = s.flight().rect;
            assert!(r.w >= 0.0 && r.h >= 0.0, "{kind:?} {mode:?}: {r:?}");
            frames(&s.layer, 1);
        }
        s.landed();
        assert!(s.all_in_place());
        s.window.destroy();
    }
}

/// Tiles in an `AnimatedContainer`, each a shared element, under a page.
fn in_an_animated_container() {
    for mode in [SharedMode::Element, SharedMode::Bounds] {
        let container = AnimatedContainer::new();
        let tiles: Vec<SharedElement> = (0..8)
            .map(|n| {
                let tile = SharedElement::new(format!("tile-{n}"));
                tile.set_child(Some(gtk::Label::builder().label(format!("Tile {n}")).width_request(90).height_request(70).css_classes(["card"]).build()));
                tile.set_mode(mode);
                container.append(&tile, ChildLayout::default());
                tile
            })
            .collect();
        let hero = SharedElement::unkeyed();
        hero.set_child(Some(gtk::Label::builder().label("Open").height_request(260).hexpand(true).css_classes(["card"]).build()));
        hero.set_mode(mode);
        hero.set_valign(gtk::Align::Start);
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).css_classes(["view"]).visible(false).build();
        page.append(&hero);
        let over = gtk::Overlay::builder().child(&container).build();
        over.add_overlay(&page);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&over));
        let window = gtk::Window::builder().child(&layer).default_width(440).default_height(520).build();
        window.present();
        wait_for("shown", || tiles[7].is_mapped() && tiles[7].width() > 0);
        wait_for("settled", || {
            frames(&layer, 1);
            let a = bounds(&tiles[7], &layer);
            frames(&layer, 2);
            a == bounds(&tiles[7], &layer)
        });
        let flight = || {
            let flights = layer.shared_flights();
            assert_eq!(flights.len(), 1, "{flights:?}");
            flights[0].clone()
        };
        let landed = || {
            wait_for("landed", || layer.shared_flights().is_empty());
            frames(&layer, 2);
        };
        let tile = &tiles[6];
        let tile_rect = bounds(tile, &layer);
        hero.set_shared_key(Some("tile-6"));
        layer.begin_transition_for(["tile-6"]);
        page.set_visible(true);
        frames(&layer, 1);
        let f = flight();
        assert!(close(f.source, tile_rect, 0.5) && close(f.rect, tile_rect, 2.0), "{mode:?}: out of the tile: {f:?}");
        assert_eq!(f.bounds, mode == SharedMode::Bounds);
        assert!(tile.is_hidden_in_place());
        landed();
        let hero_rect = bounds(&hero, &layer);

        // Back, while the container moves the tile to the front: the element flies to
        // where the tile is drawn in each frame, and lands where it ends up.
        container.move_to(tile, 0);
        layer.begin_transition_for(["tile-6"]);
        page.set_visible(false);
        frames(&layer, 1);
        let f = flight();
        assert!(close(f.source, hero_rect, 0.5), "{mode:?}: {f:?}");
        let mut seen = Vec::new();
        wait_for("landed", || {
            frames(&layer, 1);
            match layer.shared_flights().first() {
                Some(f) => {
                    assert!(close(f.target.unwrap(), bounds(tile, &layer), 1.0), "{mode:?}: to where the tile is drawn now: {f:?} vs {:?}", bounds(tile, &layer));
                    seen.push(f.target.unwrap());
                    false
                }
                None => true,
            }
        });
        assert!(seen.first().is_some_and(|first| apart(*first, tile_rect) < 40.0), "{mode:?}: the tile starts out where it was: {seen:?}");
        frames(&layer, 30);
        let end = bounds(tile, &layer);
        assert!(apart(end, tile_rect) > 50.0, "{mode:?}: the tile moved: {end:?}");
        assert!(seen.last().is_some_and(|last| apart(*last, end) < 12.0), "{mode:?}: it landed on the moving tile: {seen:?} vs {end:?}");
        assert!(tiles.iter().chain([&hero]).all(|e| !e.is_hidden_in_place() && !e.is_in_flight()));
        window.destroy();
    }
}

fn reduced_motion_and_off() {
    let settings = settings();
    if settings.find_property("gtk-interface-reduced-motion").is_some() {
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &glib::Value::from_type(before.type_()).tap(|v| unsafe {
            glib::gobject_ffi::g_value_set_enum(glib::translate::ToGlibPtrMut::to_glib_none_mut(v).0, 1);
        }));
        let s = Scene::new(Kind::List, true, SharedMode::Bounds);
        let item = s.item(4);
        let row = s.row_of(&item).unwrap();
        s.open(&item);
        let f = s.flight();
        // Nothing moves and no box is drawn: the two fade into each other in place.
        assert!(f.crossfade && !f.bounds, "{f:?}");
        s.landed();
        // Back to a row that isn't built: the page's element fades out where it is;
        // the list isn't scrolled.
        s.scroll_to(1000);
        let scrolled = s.scroll();
        s.close();
        frames(&s.layer, 3);
        let f = s.flight();
        assert!(f.crossfade && f.to_place, "{f:?}");
        s.landed();
        assert!(s.all_in_place() && s.scroll() == scrolled && !row.is_hidden_in_place());
        s.window.destroy();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let s = Scene::new(Kind::List, false, SharedMode::Element);
    let item = s.item(4);
    s.answer(&item, Resolve::Reveal);
    let t = s.open(&item);
    assert!(t.is_finished() && s.layer.shared_flights().is_empty() && s.all_in_place());
    s.scroll_to(1000);
    let scrolled = s.scroll();
    let t = s.close();
    frames(&s.layer, 3);
    // Instant: nothing flies, nobody is asked, nothing is scrolled.
    assert!(t.is_finished() && s.layer.shared_flights().is_empty() && s.all_in_place());
    assert!(s.asked.borrow().is_empty() && s.scroll() == scrolled);
    s.window.destroy();
    settings.set_gtk_enable_animations(true);
}

trait Tap: Sized {
    fn tap(self, f: impl FnOnce(&mut Self)) -> Self;
}

impl Tap for glib::Value {
    fn tap(mut self, f: impl FnOnce(&mut Self)) -> Self {
        f(&mut self);
        self
    }
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the shared element list tests");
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
    let tests: [(&str, fn()); 13] = [
        ("rows_open_and_close", rows_open_and_close),
        ("back_to_a_row_that_was_scrolled", back_to_a_row_that_was_scrolled),
        ("back_to_a_row_that_is_not_built", back_to_a_row_that_is_not_built),
        ("reveal_scrolls_to_the_row", reveal_scrolls_to_the_row),
        ("reveal_scrolls_between_frames", reveal_scrolls_between_frames),
        ("the_other_answers", the_other_answers),
        ("removed_from_the_model", removed_from_the_model),
        ("sorted_while_the_page_is_open", sorted_while_the_page_is_open),
        ("a_row_given_another_item_mid_flight", a_row_given_another_item_mid_flight),
        ("a_row_widget_is_not_its_item", a_row_widget_is_not_its_item),
        ("in_an_animated_container", in_an_animated_container),
        ("lost_just_before_landing", lost_just_before_landing),
        ("another_list_on_the_same_model", another_list_on_the_same_model),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    // Last: it changes the motion settings, which reloads the theme (a theme the test
    // session can't find complains then).
    if only.as_ref().is_none_or(|o| o == "reduced_motion_and_off") {
        let mut complaints = gtk_complaints(reduced_motion_and_off);
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "reduced_motion_and_off: GTK complained: {complaints:?}");
        println!("test reduced_motion_and_off ... ok");
    }
}
