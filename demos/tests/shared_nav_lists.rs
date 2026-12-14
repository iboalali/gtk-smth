//! Shared elements in the rows of a stock `GtkListView` / `GtkGridView` (with and
//! without `ListAnimator`) that open into a page of a real `AdwNavigationView` and go
//! back: the flight follows the page from the row and to it; the way back when the row
//! has no widget any more (over the list's edge, or the list scrolled to it by
//! `Resolve::Reveal`: ahead of the way back while the page rests, or when the pop
//! begins), when its item was removed (nothing flies: the page slides as it
//! does), after the list was filled anew the other way round, and when the list is
//! scrolled in the middle of the pop (the row widgets are other items' then). Open and
//! back at once, and open again before that has settled (as one content and as a whole
//! page container transform, with what is drawn under the scrim checked on the pixels);
//! right to left; reduced motion and animations off; and the keyboard focus after the
//! return, compared with the same pages without a layer. GTK runs on the main thread,
//! so this test has its own `main` (`harness = false`). Without a display it is
//! skipped; it fails on any GTK warning or critical.
//!
//! A swipe needs a real pointer: `demos/scripts/drive-long-list.py` does that in the
//! test session (`demos/scripts/headless.sh`).

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib, graphene};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{ListAnimator, Rect, Resolve, SharedElement, SharedKey, SharedMode, TransitionLayer};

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
    apart(a, b) <= by
}

/// The headless shell's refresh interval (µs; 60 Hz).
const REFRESH: f64 = 16_667.0;

/// How much larger than the steps just before it a step at a turn may be (see
/// [`Scene::steps_at_turn`]).
const TURN: f64 = 1.2;

/// A flight's box and the frame time it was drawn at (µs; [`Scene::stamped`]).
#[derive(Clone, Copy, Debug)]
struct Stamped(Rect, i64);

/// The largest side of the difference between two boxes.
fn apart(a: Rect, b: Rect) -> f64 {
    [(a.x - b.x).abs(), (a.y - b.y).abs(), (a.w - b.w).abs(), (a.h - b.h).abs()].into_iter().fold(0.0, f64::max)
}

fn bounds(widget: &impl IsA<gtk::Widget>, of: &impl IsA<gtk::Widget>) -> Rect {
    let b = widget.as_ref().compute_bounds(of.as_ref()).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

/// A block of one colour.
fn swatch(colour: (f64, f64, f64), width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(width).content_height(height).build();
    area.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(colour.0, colour.1, colour.2);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    area
}

/// What the layer draws now, as pixels (premultiplied BGRA) in its own coordinates.
fn pixels(layer: &TransitionLayer) -> impl Fn(f64, f64) -> [u8; 4] {
    let parent = layer.parent().expect("in a window");
    let window = layer.root().and_downcast::<gtk::Window>().expect("a window");
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("something drawn");
    let bounds = layer.compute_bounds(&parent).expect("bounds");
    let texture = window.renderer().expect("a renderer").render_texture(node, Some(&bounds));
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0; width * height * 4];
    texture.download(&mut data, width * 4);
    move |x: f64, y: f64| {
        let n = ((y as usize).min(height - 1) * width + (x as usize).min(width - 1)) * 4;
        [data[n], data[n + 1], data[n + 2], data[n + 3]]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    List,
    Grid,
}

#[derive(Clone, Copy, Debug)]
struct Setup {
    kind: Kind,
    animate: bool,
    mode: SharedMode,
    /// The page's element is all of its page.
    whole: bool,
    /// With a `TransitionLayer` around the view. (Without: the same pages as stock
    /// libadwaita shows them, to compare with.)
    layered: bool,
}

impl Setup {
    fn list() -> Setup {
        Setup { kind: Kind::List, animate: false, mode: SharedMode::Element, whole: false, layered: true }
    }
}

const ITEMS: u32 = 2000;

/// A window with a navigation view in a layer: a page with a list (or grid) view of
/// 2000 items, each row a shared element with its item for a key, and a red mark in
/// the corner under it; and a page with a large element that has the key of the item
/// it shows.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    view: adw::NavigationView,
    root: adw::NavigationPage,
    detail: adw::NavigationPage,
    list: gtk::Widget,
    scrolled: gtk::ScrolledWindow,
    mark: gtk::DrawingArea,
    store: gio::ListStore,
    hero: SharedElement,
    /// Where the page's element rests (in the view).
    hero_rect: Rect,
    asked: Rc<RefCell<Vec<SharedKey>>>,
    started: Rc<Cell<u32>>,
    finished: Rc<Cell<(u32, u32)>>,
}

impl Scene {
    fn new(setup: Setup) -> Scene {
        let Setup { kind, animate, mode, whole, layered } = setup;
        let store = gio::ListStore::new::<gtk::StringObject>();
        let items: Vec<gtk::StringObject> = (0..ITEMS).map(|n| gtk::StringObject::new(&format!("Row {n}"))).collect();
        store.extend_from_slice(&items);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let label = gtk::Label::builder().xalign(0.0).height_request(36).width_request(100).css_classes(["card"]).build();
            let element = SharedElement::unkeyed();
            element.set_child(Some(label));
            element.set_mode(mode);
            item.set_child(Some(&element));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let element = item.child().and_downcast::<SharedElement>().unwrap();
            let object = item.item().unwrap();
            element.child().and_downcast::<gtk::Label>().unwrap().set_label(&object.downcast_ref::<gtk::StringObject>().unwrap().string());
            element.set_key_item(Some(&object));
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
        let mark = swatch((0.9, 0.1, 0.1), 60, 60);
        mark.set_halign(gtk::Align::End);
        let below = gtk::Box::new(gtk::Orientation::Vertical, 0);
        below.append(&content);
        below.append(&mark);
        let root = adw::NavigationPage::builder().title("List").tag("list").child(&below).build();

        let hero = SharedElement::unkeyed();
        hero.set_mode(mode);
        if whole {
            let content = swatch((0.1, 0.7, 0.1), 100, 100);
            content.set_hexpand(true);
            content.set_vexpand(true);
            hero.set_child(Some(content));
        } else {
            hero.set_child(Some(gtk::Label::builder().label("Open").height_request(220).hexpand(true).css_classes(["card"]).build()));
            hero.set_valign(gtk::Align::Start);
            hero.set_margin_top(30);
            hero.set_margin_start(20);
            hero.set_margin_end(20);
        }
        let detail = adw::NavigationPage::builder().title("Row").tag("row").build();
        if whole {
            detail.set_child(Some(&hero));
        } else {
            // (Something on the page that takes the keyboard focus, as a page's back
            // button does: the view gives the focus back to the list only if the page
            // had it.)
            let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
            page.append(&hero);
            page.append(&gtk::Button::builder().label("Next").halign(gtk::Align::Start).build());
            detail.set_child(Some(&page));
        }

        let view = adw::NavigationView::new();
        view.add(&root);
        let layer = TransitionLayer::new();
        let window = gtk::Window::builder().default_width(520).default_height(520).build();
        if layered {
            layer.set_child(Some(&view));
            layer.set_navigation_view(Some(&view));
            window.set_child(Some(&layer));
        } else {
            window.set_child(Some(&view));
        }
        window.present();
        wait_for("shown", || list.is_mapped() && list.height() > 100);
        frames(&view, 3);
        // The resting place of the page's element: measured once, without an animation.
        view.set_animate_transitions(false);
        view.push(&detail);
        frames(&view, 2);
        let hero_rect = bounds(&hero, &view);
        view.pop();
        frames(&view, 2);
        view.set_animate_transitions(true);

        let asked: Rc<RefCell<Vec<SharedKey>>> = Rc::default();
        let started = Rc::new(Cell::new(0));
        let finished = Rc::new(Cell::new((0, 0)));
        let s = started.clone();
        layer.connect_transition_started(move |_, _| s.set(s.get() + 1));
        let f = finished.clone();
        layer.connect_transition_finished(move |_, _, committed| {
            let (yes, no) = f.get();
            f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        });
        let a = asked.clone();
        layer.connect_resolve(move |_, key| {
            a.borrow_mut().push(key.clone());
            Resolve::Auto
        });
        Scene { window, layer, view, root, detail, list, scrolled, mark, store, hero, hero_rect, asked, started, finished }
    }

    fn item(&self, position: u32) -> glib::Object {
        self.store.item(position).expect("an item")
    }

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

    fn row_rect(&self, item: &glib::Object) -> Rect {
        bounds(&self.row_of(item).expect("the item's row"), &self.view)
    }

    fn scroll_to(&self, position: u32, flags: gtk::ListScrollFlags) {
        match self.list.downcast_ref::<gtk::ListView>() {
            Some(list) => list.scroll_to(position, flags, None),
            None => self.list.downcast_ref::<gtk::GridView>().unwrap().scroll_to(position, flags, None),
        }
    }

    fn scroll(&self) -> f64 {
        self.scrolled.vadjustment().value()
    }

    /// The other way round, as two changes (see the library's list tests).
    fn reverse(&self) {
        let mut items: Vec<glib::Object> = (0..self.store.n_items()).map(|n| self.item(n)).collect();
        items.reverse();
        self.store.remove_all();
        self.store.extend_from_slice(&items);
    }

    /// What the list shows of itself (in the view).
    fn list_box(&self) -> Rect {
        bounds(&self.scrolled, &self.view)
    }

    /// Show `item` on the page (as the page's own "next" would).
    fn show(&self, item: &glib::Object) {
        self.hero.set_key_item(Some(item));
    }

    /// Open `item`'s page right after a frame, and give that frame's time (a slide's
    /// first frame is judged from there).
    fn open(&self, item: &glib::Object) -> i64 {
        self.show(item);
        frames(&self.view, 1);
        let start = drawn_at(&self.view);
        self.view.push(&self.detail);
        start
    }

    fn opened(&self, item: &glib::Object) {
        self.open(item);
        self.settled();
    }

    /// How much of the page the view shows.
    fn shown(&self) -> f64 {
        let x = self.detail.compute_point(&self.view, &graphene::Point::zero()).map_or(0.0, |p| p.x() as f64);
        (1.0 - x.abs() / self.view.width() as f64).clamp(0.0, 1.0)
    }

    /// Whether the view is between its two pages.
    fn sliding(&self) -> bool {
        self.detail.is_mapped() && self.root.is_mapped()
    }

    fn flight(&self) -> Option<FlightInfo> {
        let flights = self.layer.shared_flights();
        assert!(flights.len() <= 1, "one flight at most: {flights:?}");
        flights.into_iter().next()
    }

    /// Draw frame after frame while the view is between its pages, giving each frame's
    /// flight (if anything flies) and how much of the page was in. Returns the frames.
    fn each_frame(&self, mut each: impl FnMut(Option<FlightInfo>, f64)) -> usize {
        let mut n = 0;
        loop {
            frames(&self.view, 1);
            if !self.sliding() {
                return n;
            }
            each(self.flight(), self.shown());
            n += 1;
            assert!(n < 600, "the view never finished");
        }
    }

    /// The view is on one page and nothing flies; nothing is left out of its place.
    fn settled(&self) {
        wait_for("settled", || !self.sliding() && self.layer.shared_flights().is_empty());
        frames(&self.view, 2);
        for e in self.rows().iter().chain([&self.hero]) {
            assert!(!e.is_hidden_in_place() && !e.is_in_flight(), "left out of its place: {:?}", e.key_item());
        }
    }

    /// A flight's box with the frame clock's time of the frame it is drawn in (µs).
    fn stamped(&self, rect: Rect) -> Stamped {
        Stamped(rect, drawn_at(&self.view))
    }

    /// The largest step of the flight's box between two frames running, per refresh
    /// interval. libadwaita moves its page on plain frame time, and the elements stay in
    /// step with the page: after a frame that came late (a slow first frame, a busy
    /// machine) the page and the element are as much further on as the time that went
    /// by, which is no jump. A step in a frame that came on time counts in full.
    fn largest_step(boxes: &[Stamped]) -> f64 {
        boxes.windows(2).map(|w| apart(w[0].0, w[1].0) / ((w[1].1 - w[0].1) as f64 / REFRESH).max(1.0)).fold(0.0, f64::max)
    }

    /// The steps at a turn against the steps before it: the largest step of the two
    /// frames after the turn and of the three before (per refresh interval, as
    /// [`Scene::largest_step`]). `at` is how many frames were drawn before the turn.
    /// An element that goes on from where it was at its speed steps no further at the
    /// turn than it did just before; one that follows the page jumps with it (the
    /// view finishes its running animation at once: about one and a half times the
    /// step before, often more).
    fn steps_at_turn(boxes: &[Stamped], at: usize) -> (f64, f64) {
        assert!(at >= 2 && at < boxes.len(), "frames before and after the turn ({at} of {})", boxes.len());
        (Scene::largest_step(&boxes[at - 1..(at + 2).min(boxes.len())]), Scene::largest_step(&boxes[at.saturating_sub(4)..at]))
    }

    /// The item of the row the keyboard focus is in.
    fn focused(&self) -> Option<String> {
        let focus = gtk::prelude::GtkWindowExt::focus(&self.window)?;
        let element = self.rows().into_iter().find(|e| focus == *e.upcast_ref::<gtk::Widget>() || focus.is_ancestor(e) || e.parent().is_some_and(|row| row == focus))?;
        Some(element.child().and_downcast::<gtk::Label>()?.label().to_string())
    }
}

fn a_row_opens_and_closes() {
    for (kind, animate, mode) in [(Kind::List, false, SharedMode::Element), (Kind::List, true, SharedMode::Bounds), (Kind::Grid, true, SharedMode::Element), (Kind::Grid, false, SharedMode::Bounds)] {
        let what = format!("{kind:?}, animator {animate}, {mode:?}");
        let s = Scene::new(Setup { kind, animate, mode, ..Setup::list() });
        let item = s.item(5);
        let row = s.row_of(&item).unwrap();
        let row_rect = s.row_rect(&item);
        let start = s.open(&item);
        let mut seen = Vec::new();
        let mut first = None;
        let n = s.each_frame(|f, shown| {
            first.get_or_insert(drawn_at(&s.view));
            let f = f.unwrap_or_else(|| panic!("{what}: the row's element flies while the pages slide"));
            // The progress is how much of the page is in, in the same frame.
            assert_eq!(f.key, SharedKey::item(&item), "{what}");
            assert!((f.progress - shown).abs() < 1e-9, "{what}: progress {} with {shown} of the page in", f.progress);
            assert!(close(f.source, row_rect, 0.5) && close(f.target.unwrap(), s.hero_rect, 0.5), "{what}: from the row to the page: {f:?}");
            assert_eq!(f.bounds, mode == SharedMode::Bounds, "{what}");
            assert!(!f.to_place && !f.lost, "{what}");
            assert!(row.is_hidden_in_place() && s.hero.is_hidden_in_place(), "{what}");
            seen.push(f.rect);
        });
        // (Per refresh interval of the first frame's time since the push: one that came
        // late is as much further on as the time that went by.)
        let late = ((first.unwrap() - start) as f64 / REFRESH).max(1.0);
        assert!(n >= 5 && apart(seen[0], row_rect) / late < 0.4 * apart(row_rect, s.hero_rect), "{what}: from the row on: {seen:?}");
        s.settled();
        // And back into the row.
        s.view.pop();
        let mut seen = Vec::new();
        s.each_frame(|f, shown| {
            let f = f.unwrap_or_else(|| panic!("{what}: it flies back while the pages slide"));
            assert!((f.progress - (1.0 - shown)).abs() < 1e-9, "{what}");
            assert!(close(f.source, s.hero_rect, 0.5) && close(f.target.unwrap(), row_rect, 0.5), "{what}: {f:?}");
            assert!(row.is_hidden_in_place(), "{what}");
            seen.push(f.rect);
        });
        assert!(seen.len() >= 5 && apart(*seen.last().unwrap(), row_rect) < 0.2 * apart(row_rect, s.hero_rect), "{what}: into the row: {seen:?}");
        s.settled();
        wait_for("told", || s.finished.get() == (2, 0));
        assert!(s.asked.borrow().is_empty(), "{what}: every key had somewhere to go");
        s.window.destroy();
    }
}

fn back_to_a_row_that_is_not_built() {
    for (kind, animate, mode) in [(Kind::List, false, SharedMode::Element), (Kind::List, true, SharedMode::Bounds), (Kind::Grid, false, SharedMode::Element)] {
        let what = format!("{kind:?}, animator {animate}, {mode:?}");
        let s = Scene::new(Setup { kind, animate, mode, ..Setup::list() });
        let item = s.item(4);
        let row_rect = s.row_rect(&item);
        s.opened(&item);
        // The list was scrolled far down under the page.
        // (It takes it when it is shown again; the row has no widget from now on.)
        s.scroll_to(1000, gtk::ListScrollFlags::NONE);
        frames(&s.view, 2);
        s.view.pop();
        let mut boxes = Vec::new();
        let mut first = None;
        // (Where the page drew the element in the frame before.)
        let before = Cell::new(s.hero_rect);
        let n = s.each_frame(|f, shown| {
            let Some(f) = f else {
                before.set(bounds(&s.hero, &s.view));
                // (The first frame: the layer asks where the element goes before the
                // next one. Until then it is on its page.)
                assert!(boxes.is_empty(), "{what}: the flight is there from the second frame on");
                return;
            };
            let view = s.list_box();
            let to = f.target.expect("somewhere to go");
            assert!(f.to_place && !f.lost && (f.progress - (1.0 - shown)).abs() < 1e-9, "{what}: {f:?}");
            assert!((to.y + to.h - view.y).abs() < 0.5, "{what}: just above the list: {to:?} vs {view:?}");
            assert!((to.x - row_rect.x).abs() < 0.5 && (to.w - row_rect.w).abs() < 0.5 && (to.h - row_rect.h).abs() < 0.5, "{what}: a row's box in its column: {to:?} vs {row_rect:?}");
            assert!(s.hero.is_hidden_in_place(), "{what}: the page doesn't draw it too");
            if first.is_none() {
                first = Some((f.rect, before.get(), shown));
            }
            if f.progress > 0.9 {
                let clip = f.clip.expect("cut off by the list's edge at the end");
                assert!((clip.y - view.y).abs() < 0.5, "{what}: {clip:?} vs {view:?}");
            }
            boxes.push(s.stamped(f.rect));
        });
        let (rect, drawn, shown) = first.expect("it flew");
        assert!(n - boxes.len() <= 1, "{what}: {} frames, {} with the flight", n, boxes.len());
        // It starts where the page drew it in the frame before, and goes on without a
        // jump.
        assert!(apart(rect, drawn) < 2.0, "{what}: from where it was drawn ({shown} of the page in): {rect:?} vs {drawn:?}");
        assert!(Scene::largest_step(&boxes) < 0.25 * s.view.width() as f64, "{what}: no jump: {boxes:?}");
        s.settled();
        assert!(s.row_of(&s.item(1000)).is_some() && s.row_of(&item).is_none(), "{what}: the list is where the app scrolled it to");
        assert_eq!(*s.asked.borrow(), [SharedKey::item(&item)], "{what}: asked once");
        wait_for("told", || s.finished.get() == (2, 0));
        s.window.destroy();
    }
}

fn reveal_scrolls_to_the_row() {
    for (kind, animate) in [(Kind::List, false), (Kind::Grid, true)] {
        let what = format!("{kind:?}, animator {animate}");
        let s = Scene::new(Setup { kind, animate, ..Setup::list() });
        s.layer.connect_resolve(|_, _| Resolve::Reveal);
        let item = s.item(5);
        s.opened(&item);
        // The page goes on to another item, far down the list.
        let other = s.item(1200);
        s.show(&other);
        frames(&s.view, 2);
        s.view.pop();
        let mut boxes = Vec::new();
        let mut targets = Vec::new();
        s.each_frame(|f, _| {
            // (The navigation's transition isn't over while the element waits for the
            // row: only the push's has finished.)
            assert_eq!(s.finished.get(), (1, 0), "{what}: not finished before the pages are");
            if let Some(f) = f {
                assert!(!f.to_place && !f.lost, "{what}: {f:?}");
                boxes.push(s.stamped(f.rect));
                targets.push(f.target.unwrap());
            }
        });
        assert!(boxes.len() >= 5, "{what}: it flew: {} frames", boxes.len());
        let row = s.row_of(&other).expect("the list was scrolled to the row");
        let row_rect = bounds(&row, &s.view);
        let view = s.list_box();
        assert!(row_rect.y >= view.y - 0.5 && row_rect.y + row_rect.h <= view.y + view.h + 0.5, "{what}: the row shows: {row_rect:?}");
        assert!(close(*targets.last().unwrap(), row_rect, 0.5), "{what}: to the row: {targets:?}");
        // (The frame in which the list builds the rows it was scrolled to is a long
        // one, with or without a layer: the element is further on after it.)
        assert!(Scene::largest_step(&boxes) < 0.5 * s.view.height() as f64, "{what}: no jump: {boxes:?}");
        s.settled();
        assert!(s.scroll() > 1000.0, "{what}");
        // (While the page rested, and again when the pop began: the same answer.)
        let asked = s.asked.borrow();
        assert!(!asked.is_empty() && asked.len() <= 2 && asked.iter().all(|k| *k == SharedKey::item(&other)), "{what}: {asked:?}");
        drop(asked);
        wait_for("told", || s.finished.get() == (2, 0));
        s.window.destroy();
    }
}

/// On a pop right after the page went on to another item (in the same turn of the main
/// loop: no time at rest to do it ahead), `Reveal` asks, scrolls the list and lays it
/// out before the view starts its animation (in the leaving page's `hiding`), not in a
/// frame of the pop: the rows of the new place are bound and placed at the start of the
/// pop's first frame, the element flies from that frame on, into its row, and nobody
/// is asked twice.
fn reveal_lays_out_before_the_pop() {
    for (kind, animate) in [(Kind::List, false), (Kind::Grid, true)] {
        let what = format!("{kind:?}, animator {animate}");
        let s = Scene::new(Setup { kind, animate, ..Setup::list() });
        let clock = s.view.frame_clock().expect("realized");
        let in_frame = Rc::new(Cell::new(false));
        let asked_in = Rc::new(Cell::new(None));
        let (a, c, i) = (asked_in.clone(), clock.clone(), in_frame.clone());
        s.layer.connect_resolve(move |_, _| {
            a.set(Some((c.frame_counter(), i.get())));
            Resolve::Reveal
        });
        let item = s.item(5);
        s.opened(&item);
        let other = s.item(1200);
        // Each frame: its counter, and whether the row of the item was there (bound,
        // shown, laid out) at its start.
        let seen: Rc<RefCell<Vec<(i64, bool)>>> = Rc::default();
        let laid_out = {
            let (list, other) = (s.list.clone(), other.clone());
            move || {
                let mut row = list.first_child();
                while let Some(r) = row {
                    row = r.next_sibling();
                    if r.first_child().and_downcast::<SharedElement>().is_some_and(|e| e.key_item().as_ref() == Some(&other) && e.is_mapped() && e.width() > 0) {
                        return true;
                    }
                }
                false
            }
        };
        let (f, i) = (seen.clone(), in_frame.clone());
        let before = clock.connect_before_paint(move |c| {
            i.set(true);
            f.borrow_mut().push((c.frame_counter(), laid_out()));
        });
        let i = in_frame.clone();
        let after = clock.connect_after_paint(move |_| i.set(false));
        s.show(&other);
        s.view.pop();
        let mut flights = Vec::new();
        s.each_frame(|f, _| flights.push(f));
        clock.disconnect(before);
        clock.disconnect(after);
        let (asked, inside) = asked_in.get().expect("asked");
        let seen = seen.borrow();
        assert!(!inside && seen.first().is_some_and(|(n, _)| *n > asked), "{what}: asked before the pop's first frame: {seen:?} (asked after frame {asked})");
        assert!(seen.first().is_some_and(|(_, there)| *there), "{what}: the row was laid out before the first frame: {seen:?}");
        assert!(flights.len() >= 5 && flights.iter().all(Option::is_some), "{what}: it flew in every frame: {flights:?}");
        let row = s.row_of(&other).expect("the list was scrolled to the row");
        let row_rect = bounds(&row, &s.view);
        let target = flights.last().cloned().flatten().and_then(|f| f.target).expect("a target");
        assert!(close(target, row_rect, 0.5), "{what}: to the row: {target:?} {row_rect:?}");
        s.settled();
        assert!(s.scroll() > 1000.0, "{what}");
        assert_eq!(*s.asked.borrow(), [SharedKey::item(&other)], "{what}: asked once");
        wait_for("told", || s.finished.get() == (2, 0));
        s.window.destroy();
    }
}

/// The page goes on to another item and rests: `Reveal` is asked then, outside any
/// frame, and the list on the page under it, hidden, is scrolled to the row and laid
/// out at once at the view's size, so the way back (a swipe or a pop) finds the row
/// built: asked again when it begins, outside any frame, with the same answer nothing
/// more is done, no row is bound anew in a frame of it, and the element flies into the
/// row from the first frame. Then the same the other way: the page opened again from
/// the row the list was scrolled to is asked about anew.
fn reveal_ahead_of_the_way_back() {
    for (kind, animate) in [(Kind::List, false), (Kind::Grid, true)] {
        let what = format!("{kind:?}, animator {animate}");
        let s = Scene::new(Setup { kind, animate, ..Setup::list() });
        let clock = s.view.frame_clock().expect("realized");
        let in_frame = Rc::new(Cell::new(false));
        let asked_in: Rc<RefCell<Vec<bool>>> = Rc::default();
        let (a, i) = (asked_in.clone(), in_frame.clone());
        s.layer.connect_resolve(move |_, _| {
            a.borrow_mut().push(i.get());
            Resolve::Reveal
        });
        let i = in_frame.clone();
        let before = clock.connect_before_paint(move |_| i.set(true));
        let i = in_frame.clone();
        let after = clock.connect_after_paint(move |_| i.set(false));
        for (round, (from, to)) in [(5, 1200), (1200, 5)].into_iter().enumerate() {
            let what = format!("{what}, from {from} to {to}");
            asked_in.borrow_mut().clear();
            s.asked.borrow_mut().clear();
            let item = s.item(from);
            s.opened(&item);
            assert!(asked_in.borrow().is_empty(), "{what}: nothing to ask while the row is there");
            let scroll = s.scroll();
            let other = s.item(to);
            s.show(&other);
            let built = || s.rows().into_iter().find(|e| e.key_item().as_ref() == Some(&other));
            wait_for("the row built on the page under", || built().is_some());
            assert!(!s.root.is_mapped() && !s.root.is_child_visible(), "{what}: the page under it is hidden");
            assert_eq!(*asked_in.borrow(), [false], "{what}: asked once, outside any frame");
            assert!((s.scroll() - scroll).abs() > 1000.0, "{what}: scrolled ahead: {scroll} → {}", s.scroll());
            assert!(
                built().is_some_and(|row| row.width() > 0) && (s.root.width(), s.root.height()) == (s.view.width(), s.view.height()),
                "{what}: laid out at the view's size: {}×{} in {}×{}",
                s.root.width(),
                s.root.height(),
                s.view.width(),
                s.view.height()
            );
            frames(&s.view, 2);
            // The rows as they are now: none is bound anew on the way back.
            let rows = || s.rows().into_iter().map(|e| (e.key_item(), e)).collect::<Vec<_>>();
            let ready = rows();
            s.view.pop();
            let mut flights = Vec::new();
            s.each_frame(|f, _| {
                assert!(rows() == ready, "{what}: a row bound anew in a frame of the way back");
                flights.push(f);
            });
            assert!(flights.len() >= 5 && flights.iter().all(|f| f.as_ref().is_some_and(|f| !f.to_place && f.target.is_some())), "{what}: into the row in every frame: {flights:?}");
            let row_rect = bounds(&s.row_of(&other).expect("the row"), &s.view);
            let target = flights.last().cloned().flatten().and_then(|f| f.target).expect("a target");
            assert!(close(target, row_rect, 0.5), "{what}: to the row: {target:?} {row_rect:?}");
            s.settled();
            assert_eq!(*asked_in.borrow(), [false, false], "{what}: asked again when the way back began, outside any frame");
            assert_eq!(*s.asked.borrow(), [SharedKey::item(&other), SharedKey::item(&other)], "{what}: asked at rest and when the way back began");
            let told = 2 * (round as u32 + 1);
            wait_for("told", || s.finished.get() == (told, 0));
        }
        clock.disconnect(before);
        clock.disconnect(after);
        s.window.destroy();
    }
}

/// The app's answer changes while the page rests, after it was asked ahead of the way
/// back (a setting on the page, as `long-list`'s **Back** drop-down): the answer when the
/// way back begins is what happens. `Auto` ahead, `Reveal` then: the list is scrolled to
/// the row and the element flies into it in every frame. `Reveal` ahead (the list
/// scrolled while hidden), `Auto` then: the list is scrolled back where it was and the
/// element leaves over its edge; `Lost` then: back where it was, and nothing flies. And
/// the list scrolled by someone else after the look ahead stays where they put it.
fn an_answer_changed_while_the_page_rests() {
    for (kind, animate) in [(Kind::List, false), (Kind::Grid, true)] {
        let s = Scene::new(Setup { kind, animate, ..Setup::list() });
        let answer = Rc::new(RefCell::new(Resolve::Auto));
        let a = answer.clone();
        s.layer.connect_resolve(move |_, _| a.borrow().clone());
        for (ahead, then) in [(Resolve::Auto, Resolve::Reveal), (Resolve::Reveal, Resolve::Auto), (Resolve::Reveal, Resolve::Lost)] {
            let what = format!("{kind:?}, animator {animate}, {ahead:?} ahead, {then:?} when the way back began");
            s.scroll_to(0, gtk::ListScrollFlags::NONE);
            frames(&s.view, 2);
            answer.replace(ahead.clone());
            s.asked.borrow_mut().clear();
            let item = s.item(5);
            s.opened(&item);
            let scroll = s.scroll();
            let other = s.item(1200);
            s.show(&other);
            wait_for("asked ahead", || !s.asked.borrow().is_empty());
            frames(&s.view, 2);
            assert_eq!(s.scroll() > scroll + 1000.0, ahead == Resolve::Reveal, "{what}: scrolled ahead only for Reveal");
            answer.replace(then.clone());
            s.view.pop();
            let mut flights = Vec::new();
            s.each_frame(|f, _| flights.push(f));
            s.settled();
            let flown: Vec<FlightInfo> = flights.into_iter().flatten().collect();
            match then {
                Resolve::Reveal => {
                    assert!(flown.len() >= 5 && flown.iter().all(|f| !f.to_place && !f.lost && f.target.is_some()), "{what}: into the row in every frame: {flown:?}");
                    let row = s.row_of(&other).expect("the list scrolled to the row");
                    assert!(close(flown.last().unwrap().target.unwrap(), bounds(&row, &s.view), 0.5), "{what}: to the row");
                }
                Resolve::Auto => {
                    assert!(flown.len() >= 5 && flown.iter().all(|f| f.to_place && !f.lost), "{what}: over the list's edge in every frame: {flown:?}");
                    assert!(s.row_of(&other).is_none() && (s.scroll() - scroll).abs() < 0.5, "{what}: scrolled back where it was: {scroll} → {}", s.scroll());
                }
                _ => {
                    assert!(flown.is_empty(), "{what}: nothing flies: {flown:?}");
                    assert!(s.row_of(&other).is_none() && (s.scroll() - scroll).abs() < 0.5, "{what}: scrolled back where it was: {scroll} → {}", s.scroll());
                }
            }
            assert_eq!(s.asked.borrow().len(), 2, "{what}: asked at rest and when the way back began");
        }
        // Scrolled by the app after the look ahead: left where it is.
        let what = format!("{kind:?}, animator {animate}, scrolled by the app");
        s.scroll_to(0, gtk::ListScrollFlags::NONE);
        frames(&s.view, 2);
        answer.replace(Resolve::Reveal);
        s.asked.borrow_mut().clear();
        s.opened(&s.item(5));
        let other = s.item(1200);
        s.show(&other);
        wait_for("the row built on the page under", || s.rows().iter().any(|e| e.key_item().as_ref() == Some(&other)));
        s.scroll_to(1800, gtk::ListScrollFlags::NONE);
        frames(&s.view, 2);
        answer.replace(Resolve::Auto);
        s.view.pop();
        s.each_frame(|_, _| {});
        s.settled();
        assert!(s.row_of(&s.item(1800)).is_some(), "{what}: where the app scrolled it");
        s.window.destroy();
    }
}

fn removed_while_the_page_is_open() {
    let s = Scene::new(Setup { animate: true, ..Setup::list() });
    let item = s.item(5);
    s.opened(&item);
    s.store.remove(5);
    frames(&s.view, 2);
    let started = s.started.get();
    s.view.pop();
    // Nothing flies: the element stays part of its page, which slides out as it does
    // without a layer.
    let n = s.each_frame(|f, _| {
        assert_eq!(s.finished.get(), (1, 0), "the navigation's transition lasts as long as the navigation");
        assert!(f.is_none(), "nothing to fly to: {f:?}");
        assert!(!s.hero.is_hidden_in_place() && !s.hero.is_in_flight());
    });
    assert!(n >= 5);
    s.settled();
    assert_eq!(*s.asked.borrow(), [SharedKey::item(&item)], "asked: the app might know better");
    // (The navigation is a transition all the same, as it is on any page without
    // shared elements: it has no keys.)
    assert_eq!(s.started.get(), started + 1);
    wait_for("told", || s.finished.get() == (2, 0));
    s.window.destroy();
}

fn filled_anew_while_the_page_is_open() {
    for animate in [false, true] {
        let s = Scene::new(Setup { animate, ..Setup::list() });
        let item = s.item(5);
        s.opened(&item);
        s.reverse();
        frames(&s.view, 2);
        s.view.pop();
        let mut flown = 0;
        s.each_frame(|f, _| {
            let Some(f) = f else { return };
            let view = s.list_box();
            let to = f.target.unwrap();
            assert!(f.to_place && (to.y - (view.y + view.h)).abs() < 0.5, "animator {animate}: its row is at the far end now: just below the list: {f:?}");
            flown += 1;
        });
        assert!(flown >= 5, "animator {animate}");
        s.settled();
        assert_eq!(s.scroll(), 0.0);
        s.window.destroy();
    }
}

fn scrolled_in_the_middle_of_the_way_back() {
    for kind in [Kind::List, Kind::Grid] {
        let s = Scene::new(Setup { kind, ..Setup::list() });
        let item = s.item(5);
        let widget = s.row_of(&item).unwrap();
        s.opened(&item);
        s.view.pop();
        let scrolled = Cell::new(false);
        let mut boxes = Vec::new();
        let mut after = 0;
        s.each_frame(|f, shown| {
            let f = f.unwrap_or_else(|| panic!("{kind:?}: it flies all the way"));
            boxes.push(s.stamped(f.rect));
            if scrolled.get() {
                after += 1;
                // (One frame for the layer to see it and ask.)
                if after >= 2 {
                    let view = s.list_box();
                    let to = f.target.unwrap();
                    assert!(f.to_place && !f.lost && (to.y + to.h - view.y).abs() < 0.5, "{kind:?}: over the top edge: {f:?}");
                }
                assert!(widget.key_item().as_ref() != Some(&item), "{kind:?}: the row widget is another item's");
                assert!(!s.rows().iter().any(|e| e.is_hidden_in_place() || e.is_in_flight()), "{kind:?}: every row draws its own item");
            } else if shown < 0.7 {
                s.scroll_to(1500, gtk::ListScrollFlags::NONE);
                scrolled.set(true);
            }
        });
        assert!(after >= 3, "{kind:?}: scrolled mid-way: {after} frames after");
        assert!(Scene::largest_step(&boxes) < 0.25 * s.view.width() as f64, "{kind:?}: no jump: {boxes:?}");
        s.settled();
        s.window.destroy();
    }
}

/// Whether every step between the boxes from `from` on came on time (within one and a
/// half refresh intervals), and there is one.
fn on_time_since(boxes: &[Stamped], from: usize) -> bool {
    boxes.len() >= from + 2 && boxes[from..].windows(2).all(|w| ((w[1].1 - w[0].1) as f64) <= 1.5 * REFRESH)
}

/// How far past where it is asked for a turn may come: the test waits for a frame on
/// time to turn in (see [`interrupted_once_and_twice`]).
const TURN_WINDOW: f64 = 0.3;

/// How many times a case of [`interrupted_once_and_twice`] is tried before it fails
/// for frames that came late.
const TRIES: usize = 20;

/// Open and back at once; and open, back, and open again before that has settled.
///
/// Its checks need frames on time where they look. The speed before a turn is read
/// from the steps before it, per refresh interval; a step across a late frame is the
/// mean speed across it, below the fastest the page went in it (libadwaita's spring is
/// fastest early on, in the push's first frames, which come late most often). A late
/// frame can also carry the page past where the turn is asked for, to the end (the
/// push's first frames came 83–233 ms late with every core busy). And a landing in a
/// late frame lands from further away. So a turn is made only after steps that all
/// came on time (all of them before the first turn; the three that are read before the
/// second), no further than [`TURN_WINDOW`] past where it is asked for, and a try
/// whose turns couldn't be made so, or whose landing frame came late, says nothing and
/// is made again (up to [`TRIES`] times). The checks of a try made on time are as
/// strict as ever.
fn interrupted_once_and_twice() {
    for mode in [SharedMode::Element, SharedMode::Bounds] {
        for (case, run) in [("once", interrupted_once as fn(SharedMode) -> bool), ("twice", interrupted_twice)] {
            let tries = (1..=TRIES).find(|_| run(mode)).unwrap_or_else(|| panic!("{mode:?}, {case}: frames came late where the checks look, {TRIES} times"));
            if tries > 1 {
                println!("{mode:?}, {case}: checked on try {tries} (frames came late before)");
            }
        }
    }
}

/// Open and back at once: it ends in the row. `false`: frames came late where the
/// checks look (see [`interrupted_once_and_twice`]).
fn interrupted_once(mode: SharedMode) -> bool {
    let s = Scene::new(Setup { mode, animate: true, ..Setup::list() });
    let item = s.item(5);
    let row_rect = s.row_rect(&item);
    // (Opened and closed once first: the page's first push takes longest.)
    s.opened(&item);
    s.view.pop();
    s.settled();
    s.open(&item);
    let turned = Cell::new(None);
    let mut boxes = Vec::new();
    s.each_frame(|f, shown| {
        boxes.push(s.stamped(f.unwrap_or_else(|| panic!("{mode:?}: it flies all the way")).rect));
        if turned.get().is_none() && shown > 0.4 && shown < 0.4 + TURN_WINDOW && on_time_since(&boxes, 0) {
            s.view.pop();
            turned.set(Some(boxes.len()));
        }
    });
    let landed_on_time = ((drawn_at(&s.view) - boxes.last().map_or(0, |b| b.1)) as f64) <= 1.5 * REFRESH;
    let Some(at) = turned.get().filter(|_| landed_on_time) else {
        s.settled();
        s.window.destroy();
        return false;
    };
    let range = apart(row_rect, s.hero_rect);
    let (turn, before) = Scene::steps_at_turn(&boxes, at);
    assert!(turn <= TURN * before + 1.0, "{mode:?}: no jump at the turn (frame {at}): steps up to {before:.1} before, {turn:.1} at it: {boxes:?}");
    assert!(Scene::largest_step(&boxes[at - 1..]) <= Scene::largest_step(&boxes[..at]) + 1.0, "{mode:?}: no faster from the turn on: {boxes:?}");
    assert!(apart(boxes.last().unwrap().0, row_rect) < 0.15 * range, "{mode:?}: back in the row: {boxes:?}");
    assert!(boxes.iter().all(|b| b.0.h < s.hero_rect.h - 5.0), "{mode:?}: it never got to the page: {boxes:?}");
    s.settled();
    assert_eq!(s.view.visible_page().and_then(|p| p.tag()).as_deref(), Some("list"));
    s.window.destroy();
    true
}

/// Open, back, open again: it ends on the page. `false`: frames came late where the
/// checks look (see [`interrupted_once_and_twice`]).
fn interrupted_twice(mode: SharedMode) -> bool {
    let s = Scene::new(Setup { mode, animate: true, ..Setup::list() });
    let item = s.item(5);
    let row_rect = s.row_rect(&item);
    // (Opened and closed once first: the page's first push takes longest.)
    s.opened(&item);
    s.view.pop();
    s.settled();
    s.open(&item);
    let turns = Cell::new(0);
    let mut boxes = Vec::new();
    let mut at = Vec::new();
    loop {
        frames(&s.view, 1);
        if !s.sliding() && turns.get() == 2 {
            break;
        }
        if !s.sliding() && s.layer.shared_flights().is_empty() {
            // (The page got to an end before a turn could be made on time.)
            break;
        }
        let shown = s.shown();
        if let Some(f) = s.flight() {
            boxes.push(s.stamped(f.rect));
        }
        if turns.get() == 0 && shown > 0.5 && shown < 0.5 + TURN_WINDOW && on_time_since(&boxes, 0) {
            s.view.pop();
            turns.set(1);
            at.push(boxes.len());
        } else if turns.get() == 1 && s.sliding() && shown < 0.45 && shown > 0.45 - TURN_WINDOW && on_time_since(&boxes, boxes.len().saturating_sub(4)) {
            // (As a click on the row would.)
            s.view.push(&s.detail);
            turns.set(2);
            at.push(boxes.len());
        }
        assert!(boxes.len() < 900, "{mode:?}: the view never finished");
    }
    let landed_on_time = ((drawn_at(&s.view) - boxes.last().map_or(0, |b| b.1)) as f64) <= 1.5 * REFRESH;
    if at.len() != 2 || !landed_on_time {
        s.settled();
        s.window.destroy();
        return false;
    }
    let range = apart(row_rect, s.hero_rect);
    for (n, &at) in at.iter().enumerate() {
        let (turn, before) = Scene::steps_at_turn(&boxes, at);
        assert!(turn <= TURN * before + 1.0, "{mode:?}: no jump at turn {} (frame {at}): steps up to {before:.1} before, {turn:.1} at it: {boxes:?}", n + 1);
    }
    assert!(Scene::largest_step(&boxes[at[0] - 1..]) <= Scene::largest_step(&boxes[..at[0]]) + 1.0, "{mode:?}: no faster from the first turn on: {boxes:?}");
    assert!(apart(boxes.last().unwrap().0, s.hero_rect) < 0.15 * range, "{mode:?}: it ends on the page: {:?} (turns at {at:?}: {boxes:?})", boxes.last());
    s.settled();
    assert_eq!(s.view.visible_page().and_then(|p| p.tag()).as_deref(), Some("row"));
    assert!(s.hero.is_mapped());
    // Everything that started has ended, and the way back works as ever.
    wait_for("told", || s.finished.get().0 + s.finished.get().1 == s.started.get());
    s.view.pop();
    let n = s.each_frame(|f, _| assert!(f.is_some_and(|f| close(f.target.unwrap(), row_rect, 0.5)), "{mode:?}: back to the row"));
    assert!(n >= 5);
    s.settled();
    s.window.destroy();
    true
}

/// A frame that comes late just before a turn (a slow first frame, a busy machine).
/// libadwaita moves its page on plain frame time, so the page is two frames further on
/// after it, and so is the element; then the page jumps at the turn (see
/// `interrupted_once_and_twice`). The element's speed is measured on the view's time
/// too, so it sees the jump for what it is and goes on at its pace. (Measured on the
/// layer's paced clock, the late step looked twice as fast, the jump looked like the
/// element going on, and it jumped with the page: 250 → 442 px high in one frame after
/// steps of 84 px.)
fn a_late_frame_before_the_turn() {
    for (mode, whole) in [(SharedMode::Bounds, true), (SharedMode::Bounds, false), (SharedMode::Element, false)] {
        let s = Scene::new(Setup { mode, whole, animate: true, ..Setup::list() });
        let item = s.item(2);
        s.open(&item);
        let mut boxes = Vec::new();
        let (late, turned) = (Cell::new(false), Cell::new(None));
        s.each_frame(|f, shown| {
            let Some(f) = f else { return };
            boxes.push(s.stamped(f.rect));
            if !late.get() && shown > 0.0 {
                // (Nothing runs until 25 ms after this frame: the next frame misses its
                // refresh and comes one later, about half way in.)
                let until = drawn_at(&s.view) + 25_000;
                std::thread::sleep(Duration::from_micros((until - glib::monotonic_time()).max(0) as u64));
                late.set(true);
            } else if late.get() && turned.get().is_none() && shown > 0.35 {
                s.view.pop();
                turned.set(Some(boxes.len()));
            }
        });
        let at = turned.get().expect("turned");
        let gap = boxes[at - 1].1 - boxes[at - 2].1;
        assert!(gap as f64 > 1.5 * REFRESH, "{mode:?}: the frame before the turn came late ({gap} µs)");
        // It goes on at about the pace it had (per refresh interval: the late frame's
        // step is two of them).
        let before = Scene::largest_step(&boxes[..at]);
        let after = Scene::largest_step(&boxes[at - 1..]);
        let slack = 0.03 * s.view.height() as f64;
        assert!(after < 1.5 * before + slack, "{mode:?}, whole {whole}: no jump at the turn (frame {at}): steps up to {before:.1} before, {after:.1} after: {boxes:?}");
        s.settled();
        s.window.destroy();
    }
}

/// A transform that is the whole page: what is under the scrim after a turn in the
/// middle, and after a second one. The layer draws the lower page itself for as long
/// as the box isn't the whole page, whichever way the view is going.
fn under_the_scrim_after_a_turn() {
    let s = Scene::new(Setup { mode: SharedMode::Bounds, whole: true, ..Setup::list() });
    let item = s.item(2);
    let mark = bounds(&s.mark, &s.view);
    let red = |p: [u8; 4]| p[2] > p[1].saturating_add(40) && p[2] > p[0].saturating_add(40);
    assert!(red(pixels(&s.layer)(mark.x + 30.0, mark.y + 30.0)), "the mark is where it is thought to be");
    let shade = || {
        let mut child = s.view.first_child();
        while let Some(c) = child {
            if c.css_name() == "dimming" {
                return c;
            }
            child = c.next_sibling();
        }
        panic!("the view's shade")
    };
    let edges = Cell::new(0);
    // Looks at one frame: the mark shows through wherever the view has the upper page,
    // as long as the box doesn't cover it, and the view's own shade is left out.
    let look = |f: &FlightInfo, when: &str| -> bool {
        if f.rect.y + f.rect.h > mark.y - 10.0 {
            return false;
        }
        let seen = pixels(&s.layer);
        let on_mark = seen(mark.x + 30.0, mark.y + 30.0);
        assert!(red(on_mark), "{when}: the list page is drawn under the scrim: {on_mark:?} ({f:?})");
        // The view's own shade isn't drawn (in a frame between two of the view's
        // transitions it isn't shown at all), and nothing tells where the upper page's
        // edge is: two places in one row of the list, on both sides of it.
        let shade = shade();
        assert!(shade.opacity() == 0.0 || !shade.is_mapped() || !shade.is_child_visible(), "{when}: the view's shade is left out ({}; {f:?}; shown {}, flights {:?})", shade.opacity(), s.shown(), s.layer.shared_flights().len());
        let edge = s.detail.compute_point(&s.view, &graphene::Point::zero()).map_or(0.0, |p| p.x() as f64);
        if edge > 150.0 && edge < mark.x - 80.0 {
            let (left, right) = (seen(edge - 50.0, mark.y - 20.0), seen(edge + 50.0, mark.y - 20.0));
            assert!((0..3).all(|c| left[c].abs_diff(right[c]) <= 2), "{when}: no shade on one side of the page's edge ({edge}): {left:?} vs {right:?}");
            edges.set(edges.get() + 1);
        }
        true
    };
    s.open(&item);
    let turns = Cell::new(0);
    let mut looked = [0; 3];
    let mut boxes = Vec::new();
    let mut first_turn = None;
    loop {
        frames(&s.view, 1);
        if !s.sliding() && turns.get() == 2 {
            break;
        }
        let shown = s.shown();
        let Some(f) = s.flight() else { continue };
        assert!(f.bounds, "{f:?}");
        boxes.push(s.stamped(f.rect));
        if turns.get() == 0 {
            // Until the turn it is in step with the page, whatever the page does (on a
            // busy machine libadwaita's page can come in a third of the way in one frame
            // at its start, and the element with it: that is the page's jump).
            assert!((f.progress - shown).abs() < 1e-9, "opening: in step with the page: {} vs {shown}", f.progress);
        }
        let when = ["opening", "after the turn", "after the second turn"][turns.get()];
        if look(&f, when) {
            looked[turns.get()] += 1;
        }
        if turns.get() == 0 && shown > 0.35 {
            s.view.pop();
            turns.set(1);
            first_turn = Some(boxes.len());
        } else if turns.get() == 1 && s.sliding() && shown < 0.3 {
            s.view.push(&s.detail);
            turns.set(2);
        }
        assert!(boxes.len() < 900, "the view never finished");
    }
    assert_eq!(turns.get(), 2);
    assert!(looked.iter().all(|n| *n >= 1), "frames looked at before, between and after the turns: {looked:?}");
    assert!(edges.get() >= 2, "frames with the upper page's edge in the middle: {}", edges.get());
    // From the turn on it doesn't follow the page's jumps: it goes on from where it was.
    let at = first_turn.expect("turned");
    assert!(Scene::largest_step(&boxes[at - 1..]) < 0.3 * s.view.height() as f64, "no jump from the turn on (frame {at}): {boxes:?}");
    s.settled();
    // At rest on the page: the page is all there is, and the view's parts are its own.
    let seen = pixels(&s.layer);
    assert!(!red(seen(mark.x + 30.0, mark.y + 30.0)), "the page covers the list at the end");
    s.view.pop();
    let mut n = 0;
    s.each_frame(|f, _| {
        if f.is_some_and(|f| look(&f, "closing")) {
            n += 1;
        }
    });
    assert!(n >= 1);
    s.settled();
    assert!(red(pixels(&s.layer)(mark.x + 30.0, mark.y + 30.0)));
    s.window.destroy();
}

fn right_to_left() {
    gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    let s = Scene::new(Setup { kind: Kind::Grid, ..Setup::list() });
    // The second column, which is right of the middle one's left... the columns run
    // from the right.
    let item = s.item(4);
    let row_rect = s.row_rect(&item);
    assert!(row_rect.x > s.row_rect(&s.item(5)).x, "columns from the right");
    s.open(&item);
    let mut offsets = Vec::new();
    s.each_frame(|f, shown| {
        offsets.push(s.detail.compute_point(&s.view, &graphene::Point::zero()).map_or(0.0, |p| p.x()));
        let f = f.expect("it flies");
        assert!((f.progress - shown).abs() < 1e-9 && close(f.source, row_rect, 0.5));
    });
    assert!(offsets.len() >= 5 && offsets[0] < 0.0, "the page comes in from the other edge: {offsets:?}");
    s.settled();
    s.scroll_to(900, gtk::ListScrollFlags::NONE);
    frames(&s.view, 2);
    s.view.pop();
    let mut flown = 0;
    s.each_frame(|f, _| {
        let Some(f) = f else { return };
        let view = s.list_box();
        let to = f.target.unwrap();
        assert!(f.to_place && (to.y + to.h - view.y).abs() < 0.5 && (to.x - row_rect.x).abs() < 0.5, "above the list, in its column from the right: {to:?} vs {row_rect:?}");
        flown += 1;
    });
    assert!(flown >= 5);
    s.settled();
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// The keyboard focus after the return: where libadwaita puts it without a layer.
fn focus_after_the_return() {
    // What happens while the page is open.
    #[derive(Clone, Copy, Debug, PartialEq)]
    enum While {
        Nothing,
        /// The list is scrolled away (and the page shows the same item).
        Scrolled,
        /// The page goes on to another item; the app scrolls to its row and gives it
        /// the focus when the layer asks (`Resolve::Wait`), or, without a layer, when
        /// the page is popped.
        Next,
    }
    let run = |layered: bool, what: While| -> (Option<String>, bool) {
        let s = Scene::new(Setup { layered, ..Setup::list() });
        let item = s.item(5);
        s.scroll_to(5, gtk::ListScrollFlags::FOCUS);
        frames(&s.view, 2);
        s.row_of(&item).unwrap().parent().unwrap().grab_focus();
        assert_eq!(s.focused().as_deref(), Some("Row 5"), "the row has the focus");
        s.open(&item);
        wait_for("open", || !s.sliding());
        frames(&s.view, 2);
        assert_eq!(s.focused(), None, "the focus is on the page");
        match what {
            While::Nothing => {}
            While::Scrolled => s.scroll_to(1000, gtk::ListScrollFlags::NONE),
            While::Next => {
                let other = s.item(700);
                s.show(&other);
                if layered {
                    let list = s.list.clone().downcast::<gtk::ListView>().unwrap();
                    s.layer.connect_resolve(move |_, key| {
                        if key.as_item() != Some(&other) {
                            return Resolve::Auto;
                        }
                        list.scroll_to(700, gtk::ListScrollFlags::FOCUS, None);
                        Resolve::Wait
                    });
                }
            }
        }
        frames(&s.view, 2);
        s.view.pop();
        if what == While::Next && !layered {
            s.scroll_to(700, gtk::ListScrollFlags::FOCUS);
        }
        wait_for("back", || !s.sliding());
        frames(&s.view, 3);
        if layered {
            s.settled();
        }
        let in_list = gtk::prelude::GtkWindowExt::focus(&s.window).is_some_and(|f| f.is_ancestor(&s.list) || f == s.list);
        let focused = s.focused();
        s.window.destroy();
        (focused, in_list)
    };
    for what in [While::Nothing, While::Scrolled, While::Next] {
        let stock = run(false, what);
        let ours = run(true, what);
        assert_eq!(ours, stock, "{what:?}: the focus after the return is where stock navigation leaves it");
        match what {
            While::Nothing => assert_eq!(ours.0.as_deref(), Some("Row 5"), "back on the row that was opened"),
            While::Scrolled => {}
            While::Next => assert_eq!(ours.0.as_deref(), Some("Row 700"), "on the row the app scrolled to"),
        }
    }
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let before = settings.property_value("gtk-interface-reduced-motion");
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        let s = Scene::new(Setup { animate: true, mode: SharedMode::Bounds, ..Setup::list() });
        s.layer.connect_resolve(|_, _| Resolve::Reveal);
        let item = s.item(4);
        // libadwaita crossfades its pages: nothing flies, nobody is asked, nothing is
        // scrolled. The elements fade with their pages, drawn in place.
        s.open(&item);
        let n = s.each_frame(|f, _| assert!(f.is_none() && !s.hero.is_hidden_in_place()));
        assert!(n >= 1, "both pages are shown while they crossfade");
        s.settled();
        s.scroll_to(1000, gtk::ListScrollFlags::NONE);
        frames(&s.view, 2);
        s.view.pop();
        s.each_frame(|f, _| assert!(f.is_none() && !s.hero.is_hidden_in_place()));
        s.settled();
        assert!(s.asked.borrow().is_empty() && s.started.get() == 0);
        assert!(s.row_of(&s.item(1000)).is_some(), "the list is where it was scrolled to, not at the row");
        s.window.destroy();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let s = Scene::new(Setup::list());
    s.layer.connect_resolve(|_, _| Resolve::Reveal);
    let item = s.item(4);
    s.open(&item);
    frames(&s.view, 3);
    assert!(s.layer.shared_flights().is_empty() && s.hero.is_mapped() && !s.hero.is_hidden_in_place());
    s.scroll_to(1000, gtk::ListScrollFlags::NONE);
    frames(&s.view, 2);
    s.view.pop();
    frames(&s.view, 3);
    assert!(s.layer.shared_flights().is_empty() && s.asked.borrow().is_empty() && s.started.get() == 0);
    s.settled();
    assert!(s.row_of(&s.item(1000)).is_some());
    s.window.destroy();
    settings.set_gtk_enable_animations(true);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the navigation view list tests");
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
    let tests: [(&str, fn()); 15] = [
        ("a_row_opens_and_closes", a_row_opens_and_closes),
        ("back_to_a_row_that_is_not_built", back_to_a_row_that_is_not_built),
        ("reveal_scrolls_to_the_row", reveal_scrolls_to_the_row),
        ("reveal_lays_out_before_the_pop", reveal_lays_out_before_the_pop),
        ("reveal_ahead_of_the_way_back", reveal_ahead_of_the_way_back),
        ("an_answer_changed_while_the_page_rests", an_answer_changed_while_the_page_rests),
        ("removed_while_the_page_is_open", removed_while_the_page_is_open),
        ("filled_anew_while_the_page_is_open", filled_anew_while_the_page_is_open),
        ("scrolled_in_the_middle_of_the_way_back", scrolled_in_the_middle_of_the_way_back),
        ("interrupted_once_and_twice", interrupted_once_and_twice),
        ("under_the_scrim_after_a_turn", under_the_scrim_after_a_turn),
        ("a_late_frame_before_the_turn", a_late_frame_before_the_turn),
        ("right_to_left", right_to_left),
        ("focus_after_the_return", focus_after_the_return),
        // Last: it changes the motion settings, which reloads the theme (a theme the
        // test session can't find complains then).
        ("reduced_motion_and_off", reduced_motion_and_off),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        if name == "reduced_motion_and_off" {
            complaints.retain(|c| !c.contains("Theme parser error"));
        }
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}

