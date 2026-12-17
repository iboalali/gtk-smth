//! Shared element transitions out of a source that an `AnimatedContainer` or a
//! `ListAnimator` is moving right now (a reorder, a resize, a child flying in from
//! another container, a hide or show; rows gliding apart, closing a gap or flying in, in a
//! list and a grid view): the flight leaves from where the source is drawn with the
//! source's speed, on springs and timed curves, for a source that goes away with the
//! change and one that stays shown, nested deeper in the moving child or in a container
//! inside a moving child, right to left, in a scrolled container, and a source that goes
//! away mid-flight; at reduced motion nothing moves (a crossfade in place), with
//! animations off nothing flies. Each step is judged per refresh interval of the frame's
//! own time (see `demos/testing.md`). GTK runs on the main thread, so this test has its
//! own `main` (`harness = false`). Without a display it is skipped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, graphene, prelude::*};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, ChildLayout, ListAnimator, Rect, SharedElement, SharedTransition, SizeMode, TileLayout, TransitionLayer};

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
/// (`frame_time()` in the frame).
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

/// The frame clock's time of the last frame drawn (µs).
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

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

/// A block of one colour.
fn swatch(rgb: (f64, f64, f64), width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(width).content_height(height).build();
    area.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(rgb.0, rgb.1, rgb.2);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    area
}

/// The headless shell's refresh interval (µs; 60 Hz).
const REFRESH: f64 = 16_667.0;

/// A box and the frame clock's time of the frame it is drawn in (µs).
#[derive(Clone, Copy, Debug)]
struct Stamped(Rect, i64);

/// How far each side of the box went from `a` to `b` (x, y, width, height), per refresh
/// interval: a frame that came late is a longer step, which is no jump.
fn step(a: Stamped, b: Stamped) -> [f64; 4] {
    let n = ((b.1 - a.1) as f64 / REFRESH).max(1.0);
    [(b.0.x - a.0.x) / n, (b.0.y - a.0.y) / n, (b.0.w - a.0.w) / n, (b.0.h - a.0.h) / n]
}

fn largest(s: [f64; 4]) -> f64 {
    s.into_iter().map(f64::abs).fold(0.0, f64::max)
}

/// A window with a layer around a stack: a "grid" page that the scene fills, and a
/// "detail" page with a large hero that takes the key of the tile it opens.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    grid: gtk::Box,
    hero: SharedElement,
    /// Hold the main loop until this long (µs) after the frame before the flight's first
    /// one, so that one comes late.
    late: Cell<Option<i64>>,
}

impl Scene {
    fn new(transition: gtk::StackTransitionType, duration: u32) -> Scene {
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(transition).transition_duration(duration).hexpand(true).vexpand(true).build();
        let grid = gtk::Box::new(gtk::Orientation::Vertical, 0);
        stack.add_named(&grid, Some("grid"));
        let hero = SharedElement::unkeyed();
        hero.set_child(Some(swatch((0.9, 0.1, 0.1), 200, 300)));
        hero.set_halign(gtk::Align::End);
        hero.set_valign(gtk::Align::End);
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        detail.append(&hero);
        stack.add_named(&detail, Some("detail"));
        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(640).default_height(520).build();
        Scene { window, layer, stack, grid, hero, late: Cell::new(None) }
    }

    fn show(&self, tile: &SharedElement) {
        self.window.present();
        wait_for("shown", || tile.is_mapped() && tile.width() > 0);
        frames(&self.layer, 2);
    }

    /// Run until nothing moves in `container` and the scene is drawn.
    fn settle(&self, container: &AnimatedContainer) {
        wait_for("settled", || {
            frames(&self.layer, 1);
            !container.is_animating()
        });
        frames(&self.layer, 2);
    }

    fn flight(&self) -> gtk_smth::__private::FlightInfo {
        let flights = self.layer.shared_flights();
        assert_eq!(flights.len(), 1, "one flight: {flights:?}");
        flights[0].clone()
    }

    /// Open `tile` (a transition and the detail page) after `n` frames of what `start`
    /// set moving, and check that the flight's first frame goes on at the tile's pace
    /// of the frame before, side by side (the flight's own progress starts at rest:
    /// what moves it in that frame is the tile's speed alone). Returns the transition,
    /// after that frame.
    fn open_moving(&self, tile: &SharedElement, start: impl FnOnce(), what: &str) -> SharedTransition {
        self.open_moving_after(tile, 4, false, start, what)
    }

    /// The same after `n` frames; `resized`: the tile's width is changing then too.
    fn open_moving_after(&self, tile: &SharedElement, n: i64, resized: bool, start: impl FnOnce(), what: &str) -> SharedTransition {
        let t = tile.clone();
        self.open_drawn(tile, n, resized, start, move |layer| bounds(&t, layer), what)
    }

    /// The same, with where the tile is drawn told by `drawn` (in the layer).
    fn open_drawn(&self, tile: &SharedElement, n: i64, resized: bool, start: impl FnOnce(), drawn: impl Fn(&TransitionLayer) -> Rect, what: &str) -> SharedTransition {
        start();
        frames(&self.layer, n);
        let a = Stamped(drawn(&self.layer), drawn_at(&self.layer));
        frames(&self.layer, 1);
        let b = Stamped(drawn(&self.layer), drawn_at(&self.layer));
        let pace = step(a, b);
        assert!(largest(pace) > 3.0, "{what}: the tile moves ({a:?} → {b:?})");
        assert!(!resized || pace[2] > 3.0, "{what}: the tile grows ({a:?} → {b:?})");
        self.hero.set_shared_key(tile.shared_key());
        let t = self.layer.begin_transition_for([tile.shared_key().unwrap()]);
        self.stack.set_visible_child_name("detail");
        if let Some(late) = self.late.get() {
            std::thread::sleep(Duration::from_micros((b.1 + late - glib::monotonic_time()).max(0) as u64));
        }
        frames(&self.layer, 1);
        let f = self.flight();
        assert_eq!(f.stage, "flying", "{what}");
        assert!(!f.crossfade, "{what}");
        let c = Stamped(f.rect, drawn_at(&self.layer));
        if self.late.get().is_some() {
            assert!((c.1 - b.1) as f64 > 1.5 * REFRESH, "{what}: the flight's first frame came late ({a:?}, {b:?}, {c:?})");
        }
        // A source still shown (the stack's crossfade keeps its page) is followed: the
        // flight is where its container draws it, on frame time, so a frame that came
        // late is as much further on as the time that went by. One that went away leaves
        // with its speed on the flight's clock, where the frame that shows the change
        // counts no longer than a refresh interval, as for every animation here: a late
        // one is no further on.
        let followed = tile.is_mapped() && tile.width() > 0;
        let first = if followed { step(b, c) } else { step(b, Stamped(c.0, b.1)) };
        for side in 0..4 {
            // (A side that stood still stays where the tile is drawn: no step at all.)
            assert!(pace[side] != 0.0 || first[side].abs() <= 0.5, "{what}: the flight starts where the tile is drawn (side {side}): {pace:?} then {first:?} ({a:?}, {b:?}, {c:?})");
            assert!(
                (first[side] - pace[side]).abs() <= 0.3 * pace[side].abs() + 0.1 * largest(pace) + 1.5,
                "{what}: the flight goes on at the tile's pace (side {side}): {pace:?} then {first:?} ({a:?}, {b:?}, {c:?})"
            );
        }
        t
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
    }

    /// Back to the grid at once, with nothing flying, for the next step.
    fn back(&self) {
        self.landed();
        self.hero.set_shared_key(None::<&str>);
        self.stack.set_visible_child_full("grid", gtk::StackTransitionType::None);
        frames(&self.layer, 2);
    }
}

/// `n` tiles in `container`, four to a row.
fn tiles(container: &AnimatedContainer, n: usize, prefix: &str) -> Vec<SharedElement> {
    container.layout().downcast::<TileLayout>().expect("a tile layout").set_columns(4);
    (0..n)
        .map(|i| {
            let tile = SharedElement::new(format!("{prefix}-{i}"));
            tile.set_child(Some(swatch((0.1, 0.1, 0.9), 90, 70)));
            container.append(&tile, ChildLayout::default());
            tile
        })
        .collect()
}

/// A reorder (on its spring, then on a timed curve) and a resize, out of a page that goes
/// away (the source is captured with its speed) and one that stays shown for the stack's
/// crossfade (the source is followed): the flight goes on at the tile's pace.
fn reorder_and_resize() {
    for (transition, duration) in [(gtk::StackTransitionType::None, 0), (gtk::StackTransitionType::Crossfade, 400)] {
        for timed in [false, true] {
            let s = Scene::new(transition, duration);
            let container = AnimatedContainer::new();
            if timed {
                container.set_timed(Some(TimedParams::new(0.5, Easing::STANDARD)));
            }
            s.grid.append(&container);
            let t = tiles(&container, 8, "tile");
            s.show(&t[0]);
            s.settle(&container);
            let what = format!("{transition:?}, timed {timed}");
            s.open_moving(&t[6], || container.move_to(&t[6], 0), &format!("reorder, {what}"));
            s.back();
            s.settle(&container);
            // A resize: the tile takes the whole row.
            let item = container.item_for(&t[2]).unwrap();
            s.open_moving_after(&t[2], 4, true, || item.set_column_span(4), &format!("resize, {what}"));
            s.back();
            s.window.destroy();
        }
    }
}

/// The flight's first frame held late, for a source that went away and one still shown:
/// the one goes on as if it came on time, the other with the tile's drawn place.
fn a_late_first_frame() {
    for (transition, duration) in [(gtk::StackTransitionType::None, 0), (gtk::StackTransitionType::Crossfade, 400)] {
        let s = Scene::new(transition, duration);
        let container = AnimatedContainer::new();
        s.grid.append(&container);
        let t = tiles(&container, 8, "late");
        s.show(&t[0]);
        s.settle(&container);
        // (Two refresh intervals and a bit: the frame misses two refreshes.)
        s.late.set(Some(36_000));
        s.open_moving(&t[6], || container.move_to(&t[6], 0), &format!("a late first frame, {transition:?}"));
        s.late.set(None);
        s.back();
        s.window.destroy();
    }
}

/// The `Scale` size mode: the box is drawn by scaling the child laid out at its final
/// size; an element inside it is scaled with it.
fn scaled_and_nested() {
    let s = Scene::new(gtk::StackTransitionType::None, 0);
    let container = AnimatedContainer::new();
    container.set_size_mode(SizeMode::Scale);
    s.grid.append(&container);
    // Each child a box with a margin around the element.
    let mut inner = Vec::new();
    for i in 0..6 {
        let tile = SharedElement::new(format!("deep-{i}"));
        let area = swatch((0.1, 0.1, 0.9), 70, 50);
        tile.set_child(Some(area.clone()));
        let card = gtk::Box::new(gtk::Orientation::Vertical, 0);
        card.append(&gtk::Label::new(Some("Title")));
        tile.set_margin_start(12);
        tile.set_margin_bottom(8);
        card.append(&tile);
        container.append(&card, ChildLayout::default());
        inner.push(tile);
    }
    s.show(&inner[0]);
    s.settle(&container);
    let card = inner[4].parent().unwrap();
    s.open_moving(&inner[4], || container.move_to(&card, 0), "nested, reorder");
    s.back();
    s.settle(&container);
    let item = container.item_for(&inner[1].parent().unwrap()).unwrap();
    s.open_moving_after(&inner[1], 4, true, || item.set_column_span(4), "nested, scaled resize");
    s.back();
    s.window.destroy();
}

/// A container inside a moving child of another container: the outer one's motion is
/// carried through to the element.
fn container_in_a_moving_child() {
    let s = Scene::new(gtk::StackTransitionType::None, 0);
    let outer = AnimatedContainer::new();
    s.grid.append(&outer);
    let mut fillers = Vec::new();
    for _ in 0..3 {
        let f = swatch((0.5, 0.5, 0.5), 150, 90);
        outer.append(&f, ChildLayout::default());
        fillers.push(f);
    }
    let inner = AnimatedContainer::new();
    let t = tiles(&inner, 2, "inner");
    outer.append(&inner, ChildLayout::default());
    s.show(&t[1]);
    s.settle(&outer);
    s.open_moving(&t[1], || outer.move_to(&inner, 0), "a container in a moving child");
    s.back();
    s.window.destroy();
}

/// Children closing the gap of one hidden and opening it when it is shown again, and one
/// moved into another container (it flies in from where it was drawn).
fn shown_and_moved_between_containers() {
    let s = Scene::new(gtk::StackTransitionType::None, 0);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    let a = AnimatedContainer::new();
    let b = AnimatedContainer::new();
    a.set_hexpand(true);
    b.set_hexpand(true);
    row.append(&a);
    row.append(&b);
    s.grid.append(&row);
    let ta = tiles(&a, 4, "a");
    let tb = tiles(&b, 4, "b");
    s.show(&ta[0]);
    s.settle(&a);
    s.settle(&b);

    // A child hidden, and shown again: the ones after it close the gap, and open it.
    s.open_moving(&ta[2], || ta[0].set_visible(false), "next to one hidden");
    s.back();
    s.settle(&a);
    s.open_moving(&ta[2], || ta[0].set_visible(true), "next to one shown again");
    s.back();
    s.settle(&a);

    // Into the other container: it flies there from where it was drawn.
    s.open_moving(&ta[3], || drop(a.move_child_to(&ta[3], &b, 0)), "moved into another container");
    s.back();
    s.settle(&b);
    let _ = tb;
    s.window.destroy();
}

/// Right to left, and a container scrolled down.
fn rtl_and_scrolled() {
    let s = Scene::new(gtk::StackTransitionType::None, 0);
    let container = AnimatedContainer::new();
    container.set_direction(gtk::TextDirection::Rtl);
    let t = tiles(&container, 8, "rtl");
    s.grid.append(&container);
    s.show(&t[0]);
    s.settle(&container);
    assert!(bounds(&t[0], &s.layer).x > bounds(&t[1], &s.layer).x, "right to left");
    s.open_moving(&t[5], || container.move_to(&t[5], 0), "right to left");
    s.back();
    s.window.destroy();

    let s = Scene::new(gtk::StackTransitionType::None, 0);
    let container = AnimatedContainer::new();
    let t = tiles(&container, 40, "scrolled");
    let scrolled = gtk::ScrolledWindow::builder().child(&container).vexpand(true).hscrollbar_policy(gtk::PolicyType::Never).build();
    s.grid.append(&scrolled);
    s.show(&t[0]);
    s.settle(&container);
    let adj = scrolled.vadjustment();
    adj.set_value(150.0);
    s.settle(&container);
    let tile = t.iter().find(|t| bounds(*t, &s.layer).y > 120.0).unwrap().clone();
    let at = container.final_rects().into_iter().position(|r| r.is_some_and(|r| r.y > adj.value() + 260.0)).unwrap();
    s.open_moving(&tile, || container.move_to(&tile, at), "scrolled");
    s.back();
    s.window.destroy();
}

/// A list (or grid) view run by a `ListAnimator` of `n` rows, each a shared element
/// with its item for a key.
fn keyed_list(n: usize, grid: bool) -> (ListAnimator, gio::ListStore) {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for i in 0..n {
        store.append(&gtk::StringObject::new(&format!("Row {i}")));
    }
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let element = SharedElement::unkeyed();
        element.set_child(Some(swatch((0.1, 0.6, 0.2), 120, 40)));
        item.set_child(Some(&element));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.child().and_downcast::<SharedElement>().unwrap().set_key_item(Some(&item.item().unwrap()));
    });
    factory.connect_unbind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.child().and_downcast::<SharedElement>().unwrap().clear_shared_key();
    });
    let selection = gtk::NoSelection::new(Some(store.clone()));
    let list: gtk::Widget = if grid {
        let g = gtk::GridView::new(Some(selection), Some(factory));
        g.set_min_columns(3);
        g.set_max_columns(3);
        g.upcast()
    } else {
        gtk::ListView::new(Some(selection), Some(factory)).upcast()
    };
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).hexpand(true).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list));
    (animator, store)
}

/// The shared element of the row showing `item`.
fn row_element(animator: &ListAnimator, item: &glib::Object) -> SharedElement {
    animator.row_widget(item).and_then(|w| w.first_child()).and_downcast::<SharedElement>().expect("the row's element")
}

fn settle_list(s: &Scene, animator: &ListAnimator) {
    wait_for("settled", || {
        frames(&s.layer, 1);
        !animator.is_animating()
    });
    frames(&s.layer, 2);
}

/// Rows a `ListAnimator` moves: gliding apart for one put in above them, closing the gap
/// of one taken out, in a list view and a grid view, on the animator's spring and a timed
/// curve; the flight goes on at the row's pace.
fn list_rows_gliding() {
    for grid in [false, true] {
        for timed in [false, true] {
            let s = Scene::new(gtk::StackTransitionType::None, 0);
            let (animator, store) = keyed_list(60, grid);
            if timed {
                animator.set_timed(Some(TimedParams::new(0.5, Easing::STANDARD)));
            }
            s.grid.append(&animator);
            s.window.present();
            wait_for("shown", || animator.row_widget(&store.item(0).unwrap()).is_some_and(|w| w.is_mapped()));
            settle_list(&s, &animator);
            let what = format!("grid {grid}, timed {timed}");
            let item = store.item(4).unwrap();
            let tile = row_element(&animator, &item);
            let new = gtk::StringObject::new("New row");
            s.open_moving(&tile, || store.insert(1, &new), &format!("rows gliding apart, {what}"));
            s.back();
            settle_list(&s, &animator);
            let item = store.item(6).unwrap();
            let tile = row_element(&animator, &item);
            s.open_moving(&tile, || store.remove(0), &format!("closing a gap, {what}"));
            s.back();
            s.window.destroy();
        }
    }
}

/// A row flying into a `ListAnimator`'s list from an `AnimatedContainer` (laid out out of
/// sight, drawn in flight): the flight leaves from where the row is drawn, with its
/// speed, in `clip` and `reflow-all`, on a spring and a timed curve.
fn list_row_flying_in() {
    for mode in [SizeMode::Clip, SizeMode::ReflowAll] {
        for timed in [false, true] {
            let s = Scene::new(gtk::StackTransitionType::None, 0);
            let row = gtk::Box::builder().spacing(30).homogeneous(true).vexpand(true).build();
            let cards = gio::ListStore::new::<gtk::StringObject>();
            for i in 0..3 {
                cards.append(&gtk::StringObject::new(&format!("Card {i}")));
            }
            let container = AnimatedContainer::new();
            container.set_layout(gtk_smth::ListLayout::new().upcast_ref::<gtk_smth::AnimatedLayoutManager>());
            container.bind_model(Some(&cards), |_| swatch((0.6, 0.1, 0.1), 200, 90).upcast());
            let (animator, store) = keyed_list(30, false);
            animator.set_size_mode(mode);
            if timed {
                animator.set_timed(Some(TimedParams::new(0.6, Easing::STANDARD)));
            }
            row.append(&container);
            row.append(&animator);
            s.grid.append(&row);
            s.window.present();
            wait_for("shown", || animator.row_widget(&store.item(0).unwrap()).is_some_and(|w| w.is_mapped()) && container.is_mapped());
            settle_list(&s, &animator);
            let what = format!("flying in, {mode:?}, timed {timed}");
            let item = cards.item(2).unwrap();
            cards.remove(2);
            store.insert(2, &item);
            frames(&s.layer, 4);
            assert!(animator.arrival_rect(&item).is_some_and(|a| a.1), "{what}: flying to its row");
            let tile = row_element(&animator, &item);
            // Where the row is drawn in flight: its box's corner, at the size the row is
            // laid out at (its own in `clip`, the box's in `reflow-all`).
            let (a, t) = (animator.clone(), tile.clone());
            let drawn = move |layer: &TransitionLayer| {
                let r = a.arrival_rect(&item).expect("flying").0;
                let p = a.list().unwrap().compute_point(layer, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
                Rect::new(p.x() as f64, p.y() as f64, t.width() as f64, t.height() as f64)
            };
            s.open_drawn(&tile, 0, false, || {}, drawn, &what);
            s.back();
            s.window.destroy();
        }
    }
}

/// The source stays shown for the stack's crossfade, then goes away mid-flight while
/// its container still moves it: the flight goes on without a kink.
fn source_goes_away_mid_flight() {
    let s = Scene::new(gtk::StackTransitionType::Crossfade, 120);
    let container = AnimatedContainer::new();
    container.set_timed(Some(TimedParams::new(3.0, Easing::LINEAR)));
    s.grid.append(&container);
    let t = tiles(&container, 8, "away");
    s.show(&t[0]);
    s.settle(&container);
    container.move_to(&t[7], 0);
    frames(&s.layer, 3);
    s.hero.set_shared_key(t[7].shared_key());
    let transition = s.layer.begin_transition_for([t[7].shared_key().unwrap()]);
    transition.set_curve(TimedParams::new(1.2, Easing::LINEAR));
    s.stack.set_visible_child_name("detail");
    let mut seen: Vec<Stamped> = Vec::new();
    let mut gone_at = None;
    for n in 0..30 {
        frames(&s.layer, 1);
        seen.push(Stamped(s.flight().rect, drawn_at(&s.layer)));
        if gone_at.is_none() && !t[7].is_mapped() {
            gone_at = Some(n);
        }
    }
    let gone_at = gone_at.expect("the grid went away mid-flight");
    assert!(gone_at > 2 && gone_at < 25, "{gone_at}");
    // On linear curves every step is about the one before; where the source went away,
    // too.
    let steps: Vec<[f64; 4]> = seen.windows(2).map(|w| step(w[0], w[1])).collect();
    for (n, w) in steps.windows(2).enumerate().skip(1) {
        let change = largest([w[1][0] - w[0][0], w[1][1] - w[0][1], w[1][2] - w[0][2], w[1][3] - w[0][3]]);
        assert!(change < 1.5, "a kink at frame {} (the source went at {gone_at}): {:?} then {:?}", n + 2, w[0], w[1]);
    }
    s.landed();
    s.window.destroy();
}

/// At reduced motion the two ends crossfade in place: nothing moves, so no speed is
/// carried. With animations off nothing flies.
fn reduced_motion_and_off() {
    let settings = settings();
    if settings.find_property("gtk-interface-reduced-motion").is_some() {
        let before = settings.property_value("gtk-interface-reduced-motion");
        let mut reduced = glib::Value::from_type(before.type_());
        unsafe { glib::gobject_ffi::g_value_set_enum(glib::translate::ToGlibPtrMut::to_glib_none_mut(&mut reduced).0, 1) };
        settings.set_property_from_value("gtk-interface-reduced-motion", &reduced);
        let s = Scene::new(gtk::StackTransitionType::None, 0);
        let container = AnimatedContainer::new();
        container.set_timed(Some(TimedParams::new(0.6, Easing::LINEAR)));
        s.grid.append(&container);
        let t = tiles(&container, 6, "reduced");
        s.show(&t[0]);
        s.settle(&container);
        // (The container crossfades too: a child that grows is laid out at its new size
        // and fades in there.)
        container.item_for(&t[3]).unwrap().set_column_span(2);
        frames(&s.layer, 2);
        let source = bounds(&t[3], &s.layer);
        s.hero.set_shared_key(t[3].shared_key());
        s.layer.begin_transition_for([t[3].shared_key().unwrap()]);
        s.stack.set_visible_child_name("detail");
        for _ in 0..4 {
            frames(&s.layer, 1);
            let f = s.flight();
            // (Both ends are drawn in place; the box on the way is on the base path,
            // with no speed carried.)
            assert!(f.crossfade, "{f:?}");
            assert!(close(f.source, source, 1.0), "from where it was: {f:?} vs {source:?}");
            assert!(close(f.rect, lerp(f.source, f.target.unwrap(), f.progress), 0.5), "nothing carried: {f:?}");
        }
        s.landed();
        s.window.destroy();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let s = Scene::new(gtk::StackTransitionType::None, 0);
    let container = AnimatedContainer::new();
    s.grid.append(&container);
    let t = tiles(&container, 6, "off");
    s.show(&t[0]);
    container.move_to(&t[5], 0);
    frames(&s.layer, 1);
    s.hero.set_shared_key(t[5].shared_key());
    let transition = s.layer.begin_transition_for([t[5].shared_key().unwrap()]);
    s.stack.set_visible_child_name("detail");
    frames(&s.layer, 2);
    assert!(transition.is_finished() && s.layer.shared_flights().is_empty());
    s.window.destroy();
    settings.set_gtk_enable_animations(true);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the moving source tests");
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
    let tests: [(&str, fn()); 9] = [
        ("reorder_and_resize", reorder_and_resize),
        ("a_late_first_frame", a_late_first_frame),
        ("list_rows_gliding", list_rows_gliding),
        ("list_row_flying_in", list_row_flying_in),
        ("scaled_and_nested", scaled_and_nested),
        ("container_in_a_moving_child", container_in_a_moving_child),
        ("shown_and_moved_between_containers", shown_and_moved_between_containers),
        ("rtl_and_scrolled", rtl_and_scrolled),
        ("source_goes_away_mid_flight", source_goes_away_mid_flight),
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
