//! A drag and drop over a stock `GtkListView` / `GtkGridView` run by a `ListAnimator`
//! (`begin_drop`, `drop_motion`, `finish_drop_with`, `cancel_drop`): the rows part where
//! the item would land, the gap follows the pointer, the list's scrolling and the model's
//! changes, and closes when the drag leaves; on the drop the item flies from where it was
//! let go into the gap, which becomes its row. Checked in every frame: the rows glide
//! without a jump, the gap's row is never drawn, nothing is left behind as a picture, the
//! flight is drawn once and lands in the gap's box while the rows around stay put. Also a
//! grid view (the near half of a cell), a sorted model (the gap where the sorter puts the
//! item, or under the pointer when the app sorts by its own rule), a filter that refuses
//! it, sections (the section it joins, its own header; passing headers and opening a
//! section of its own where the pointer places it), the selection and positions of the
//! app's model (the stand-in isn't in them), several items at once, a stand-in that is
//! in the model (refused), reduced motion and animations off, and the rows' position in
//! the set and set size for screen readers (as a stock list's).
//! Needs a display (skipped without one) and fails on any GTK warning or critical. Own
//! `main` (`harness = false`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, graphene, prelude::*};
use gtk_smth::{ListAnimator, Rect, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(8), "timed out waiting for {what}");
    }
}

/// Run until `n` more frames have been drawn.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn strings(n: usize, prefix: &str) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for i in 0..n {
        store.append(&gtk::StringObject::new(&format!("{prefix}{i:03}")));
    }
    store
}

fn text(item: &glib::Object) -> String {
    item.downcast_ref::<gtk::StringObject>().unwrap().string().to_string()
}

fn string(s: &str) -> glib::Object {
    gtk::StringObject::new(s).upcast()
}

thread_local! {
    /// The list items bound last to each item (to read their settings).
    static LIST_ITEMS: std::cell::RefCell<Vec<(glib::WeakRef<glib::Object>, glib::WeakRef<gtk::ListItem>)>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn list_item_of(item: &glib::Object) -> Option<gtk::ListItem> {
    LIST_ITEMS.with_borrow(|v| v.iter().rev().filter_map(|(i, l)| Some((i.upgrade()?, l.upgrade()?))).find(|(i, l)| i == item && l.item().as_ref() == Some(item)).map(|(_, l)| l))
}

/// A label per row, 40 px tall.
fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::Label::builder().height_request(40).width_request(80).build()));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let label = item.child().and_downcast::<gtk::Label>().unwrap();
        // (A stand-in is an item like any: the factory shows it.)
        label.set_label(&text(&item.item().unwrap()));
        LIST_ITEMS.with_borrow_mut(|v| {
            v.retain(|(i, l)| i.upgrade().is_some() && l.upgrade().is_some());
            v.push((item.item().unwrap().downgrade(), item.downgrade()));
        });
    });
    factory
}

struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    animator: ListAnimator,
    list: gtk::Widget,
    store: gio::ListStore,
}

fn scene_with(list: gtk::Widget, store: gio::ListStore) -> Scene {
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list));
    let layer = TransitionLayer::new();
    layer.set_child(Some(&animator));
    let window = gtk::Window::builder().child(&layer).default_width(360).default_height(480).build();
    window.present();
    wait_for("shown", || list.first_child().is_some() && list.height() > 0);
    frames(&window, 3);
    wait_for("idle", || !animator.is_animating());
    Scene { window, layer, animator, list, store }
}

fn list_scene() -> Scene {
    let store = strings(200, "row ");
    let list = gtk::ListView::new(Some(gtk::SingleSelection::new(Some(store.clone()))), Some(factory()));
    scene_with(list.upcast(), store)
}

/// The point at `(fx, fy)` of the box the list view gave `item`'s row, in the
/// animator's coordinates.
fn over(s: &Scene, item: &glib::Object, fx: f64, fy: f64) -> (f64, f64) {
    let (_, base) = s.animator.row_rects(item).expect("its row is laid out");
    let p = s.list.compute_point(&s.animator, &graphene::Point::new((base.x + base.w * fx) as f32, (base.y + base.h * fy) as f32)).unwrap();
    (p.x() as f64, p.y() as f64)
}

/// Where the pointer is (the animator's coordinates) when the box it holds at `hotspot`,
/// as large as `item`'s row, has its centre at `(fx, fy)` of that row.
fn held_over(s: &Scene, item: &glib::Object, fx: f64, fy: f64, hotspot: (f64, f64)) -> (f64, f64) {
    let (_, base) = s.animator.row_rects(item).expect("its row is laid out");
    let (x, y) = over(s, item, fx, fy);
    (x - base.w / 2.0 + hotspot.0, y - base.h / 2.0 + hotspot.1)
}

/// A box in the list's coordinates, in the window.
fn in_window(s: &Scene, r: Rect) -> Rect {
    let p = s.list.compute_point(&s.window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    Rect::new(p.x() as f64, p.y() as f64, r.w, r.h)
}

fn drawn(s: &Scene, item: &glib::Object) -> Rect {
    s.animator.row_rects(item).expect("a row").0
}

fn base(s: &Scene, item: &glib::Object) -> Rect {
    s.animator.row_rects(item).expect("a row").1
}

fn near(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() < 1.0 && (a.y - b.y).abs() < 1.0 && (a.w - b.w).abs() < 1.0 && (a.h - b.h).abs() < 1.0
}

/// The list's model (the animator's, with the stand-ins).
fn shown(s: &Scene) -> gtk::SelectionModel {
    s.list.property::<gtk::SelectionModel>("model")
}

/// Whether the list view draws `item`'s row at its place (not put aside for a flight).
fn row_in_place(s: &Scene, item: &glib::Object) -> bool {
    s.animator.row_widget(item).and_then(|w| w.compute_point(&s.list, &graphene::Point::new(0.0, 0.0))).is_some_and(|p| p.x() > -1000.0)
}

/// The stand-in's row: kept empty and out of the way.
fn assert_empty_row(s: &Scene, stand_in: &glib::Object, what: &str) {
    let row = s.animator.row_widget(stand_in).unwrap_or_else(|| panic!("{what}: the gap has a row"));
    assert_eq!(row.opacity(), 0.0, "{what}: the gap's row isn't drawn");
    assert!(!row.can_target(), "{what}: the gap's row isn't under the pointer");
    let item = list_item_of(stand_in).unwrap_or_else(|| panic!("{what}: the gap's list item"));
    assert!(!item.is_focusable() && !item.is_selectable() && !item.is_activatable(), "{what}: the gap can't be focused, selected or activated");
}

/// Follow rows `moving` frame by frame until nothing moves: each glides one way from
/// where it was drawn and ends at its new place, without a jump: no step (per sixtieth
/// of a second of the animation's time, so a late frame isn't one) takes a large share
/// of the way, the first one included. The stand-in's row stays empty meanwhile.
fn follow_glide(s: &Scene, moving: &[glib::Object], stand_in: Option<&glib::Object>, what: &str) {
    let start: Vec<Rect> = moving.iter().map(|i| drawn(s, i)).collect();
    let mut path: Vec<Vec<(f64, Rect)>> = start.iter().map(|r| vec![(s.animator.animation_time(), *r)]).collect();
    let mut n = 0;
    loop {
        frames(&s.window, 1);
        n += 1;
        assert!(n < 300, "{what}: settles");
        // (A row pushed out of view slides out as a picture, as for any insert; the
        // gap leaves none: see `drop_and_follow` and the cancels.)
        assert!(s.animator.n_ghosts() <= 2, "{what}, frame {n}: at most the rows pushed out of view as pictures");
        if let Some(stand_in) = stand_in {
            assert_empty_row(s, stand_in, what);
        }
        let t = s.animator.animation_time();
        for (k, item) in moving.iter().enumerate() {
            path[k].push((t, drawn(s, item)));
        }
        if !s.animator.is_animating() {
            break;
        }
    }
    for (k, item) in moving.iter().enumerate() {
        let end = base(s, item);
        let last = path[k].last().unwrap().1;
        assert!(near(last, end), "{what}: {} ends at its place: {last:?} vs {end:?}", text(item));
        let total = (end.x - start[k].x).hypot(end.y - start[k].y);
        assert!(total > 1.0, "{what}: {} moves (from where it was drawn before the change)", text(item));
        let mut signs = Vec::new();
        for w in path[k].windows(2) {
            let ((t0, a), (t1, b)) = (w[0], w[1]);
            let intervals = ((t1 - t0) * 60.0).round().max(1.0);
            let step = (b.x - a.x).hypot(b.y - a.y) / intervals;
            assert!(step <= total * 0.5 + 1.0, "{what}: {} jumps by {step:.1} of {total:.1}: {:?}", text(item), path[k].iter().map(|p| p.1.y).collect::<Vec<_>>());
            let along = (b.x - a.x) * (end.x - start[k].x) + (b.y - a.y) * (end.y - start[k].y);
            if along.abs() > 0.05 {
                signs.push(along > 0.0);
            }
        }
        assert!(signs.windows(2).filter(|w| w[0] != w[1]).count() <= 2, "{what}: {} glides one way (a spring may overshoot once): {:?}", text(item), path[k].iter().map(|p| p.1.y).collect::<Vec<_>>());
    }
}

fn gap_opens_follows_and_closes() {
    let s = list_scene();
    let stand_in = string("dragged");
    let (row3, row4, row6) = (s.store.item(3).unwrap(), s.store.item(4).unwrap(), s.store.item(6).unwrap());
    let (y3, h) = (base(&s, &row3).y, base(&s, &row3).h);
    // The upper half of row 3 (the box held 20 px below its top edge): before row 3.
    let (x, y) = over(&s, &row3, 0.5, 0.3);
    assert!(s.animator.begin_drop(&stand_in, x, y, (20.0, 20.0)));
    assert_eq!(s.animator.drop_position(), Some(3));
    assert_eq!(s.animator.drop_stand_ins(), vec![stand_in.clone()]);
    assert_eq!(shown(&s).n_items(), 201, "the list shows the gap");
    assert_eq!(s.store.n_items(), 200, "the app's model doesn't");
    assert_eq!(shown(&s).item(3).as_ref(), Some(&stand_in));
    follow_glide(&s, &[row3.clone(), row4.clone()], Some(&stand_in), "the gap opens");
    assert!((base(&s, &row3).y - (y3 + h)).abs() < 1.0, "row 3 makes room for a row");
    let gap = base(&s, &stand_in);
    assert!((gap.y - y3).abs() < 1.0 && (gap.h - h).abs() < 1.0, "the gap is where row 3 was: {gap:?}");

    // The selection goes by the app's positions: the gap is never selected.
    let selection = s.list.property::<gtk::SelectionModel>("model");
    let inner = selection.downcast_ref::<gtk_smth::ListAnimatorModel>().unwrap().model().and_downcast::<gtk::SingleSelection>().unwrap();
    inner.set_selected(5);
    assert!(selection.is_selected(6) && !selection.is_selected(5) && !selection.is_selected(3));
    assert!(!selection.select_item(3, true), "the gap can't be selected");
    assert_eq!(inner.selected(), 5);
    assert!(selection.select_item(7, true));
    assert_eq!(inner.selected(), 6, "a row after the gap is the app's position before it");
    let set = selection.selection_in_range(0, 20);
    assert!(set.contains(7) && set.size() == 1, "the selection, moved past the gap");
    inner.set_selected(gtk::INVALID_LIST_POSITION);

    // Down to row 6's lower half: after row 6, the gap follows; rows 3..6 glide back up.
    let (x, y) = over(&s, &row6, 0.5, 0.8);
    s.animator.drop_motion(x, y);
    assert_eq!(s.animator.drop_position(), Some(7));
    assert_eq!(shown(&s).item(7).as_ref(), Some(&stand_in));
    follow_glide(&s, &[row3.clone(), row4.clone(), row6.clone()], Some(&stand_in), "the gap follows");
    assert!((base(&s, &row3).y - y3).abs() < 1.0, "row 3 is back");
    // Moving within the gap keeps it there.
    let gap = base(&s, &stand_in);
    let p = s.list.compute_point(&s.animator, &graphene::Point::new(20.0, (gap.y + 25.0) as f32)).unwrap();
    s.animator.drop_motion(p.x() as f64, p.y() as f64);
    assert_eq!(s.animator.drop_position(), Some(7), "over the gap, it stays");

    // The drag leaves: the gap closes, nothing is left.
    s.animator.cancel_drop();
    assert_eq!(shown(&s).n_items(), 200);
    assert_eq!(s.animator.drop_position(), None);
    assert!(s.animator.drop_stand_ins().is_empty());
    follow_glide(&s, &[s.store.item(7).unwrap(), s.store.item(8).unwrap()], None, "the gap closes");
    // Every row that showed the gap shows a row again, its list item as it was.
    let again = s.store.item(7).unwrap();
    let item = list_item_of(&again).expect("a list item");
    assert!(item.is_focusable() && item.is_selectable() && item.is_activatable());
    let mut row = s.list.first_child();
    while let Some(w) = row {
        if w.is_child_visible() {
            assert!(w.opacity() == 1.0 && w.can_target(), "rows are back to normal");
        }
        row = w.next_sibling();
    }
    s.window.destroy();
}

/// Open the gap before `row` and wait for it.
fn open(s: &Scene, stand_in: &glib::Object, row: u32, hotspot: (f64, f64)) {
    let item = s.store.item(row).unwrap();
    let r = base(s, &item);
    // The box held so that its centre is a quarter down the row: its near half.
    let p = s.list.compute_point(&s.animator, &graphene::Point::new((r.x + hotspot.0) as f32, (r.y - r.h * 0.25 + hotspot.1) as f32)).unwrap();
    assert!(s.animator.begin_drop(stand_in, p.x() as f64, p.y() as f64, hotspot));
    assert_eq!(s.animator.drop_position(), Some(row));
    wait_for("open", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
}

/// Drop now (the app inserts `item` at the position) and follow the flight: it starts
/// where the box was let go, is drawn once in every frame by the layer (the row put
/// aside), the rows around stay where they are, and it lands in the gap's box.
fn drop_and_follow(s: &Scene, item: &glib::Object, after: &glib::Object, expect_at: u32) {
    let gap = in_window(s, base(s, &s.animator.drop_stand_ins()[0]));
    let after_at = drawn(s, after);
    let took = s.animator.finish_drop_with(|position| {
        assert_eq!(position, expect_at, "the position in the app's model");
        s.store.insert(position, item);
    });
    assert_eq!(took.as_ref(), Some(item), "the item takes the gap");
    assert_eq!(shown(s).n_items(), s.store.n_items(), "the stand-in is gone");
    frames(&s.window, 1);
    let (start, _) = s.animator.arrival_rect(item).expect("it flies");
    let mut last = in_window(s, start);
    let mut n = 0;
    loop {
        frames(&s.window, 1);
        n += 1;
        assert!(n < 300, "lands");
        assert_eq!(s.animator.n_ghosts(), 0, "frame {n}: no picture of the gap");
        assert!(near(drawn(s, after), after_at), "frame {n}: the rows around stay put: {:?} vs {:?}", drawn(s, after), after_at);
        match s.animator.arrival_rect(item) {
            Some((r, to_row)) => {
                assert!(to_row, "frame {n}: heading for its row");
                assert_eq!(s.layer.n_flights(), 1, "frame {n}: drawn by the layer");
                assert!(!row_in_place(s, item), "frame {n}: its row isn't also drawn at its place");
                last = in_window(s, r);
            }
            None => {
                frames(&s.window, 1);
                assert_eq!(s.layer.n_flights(), 0, "landed: nothing in flight");
                assert!(row_in_place(s, item));
                let row = s.animator.row_widget(item).unwrap();
                assert_eq!(row.opacity(), 1.0);
                assert!(row.can_target());
                assert!(near(in_window(s, base(s, item)), gap), "its row is the gap: {:?} vs {gap:?}", in_window(s, base(s, item)));
                assert!((last.x - gap.x).abs() < 2.0 && (last.y - gap.y).abs() < 2.0, "lands in the gap: {last:?} → {gap:?}");
                return;
            }
        }
    }
}

fn drop_lands_in_the_gap() {
    let s = list_scene();
    // The dragged item itself is the stand-in, and goes in.
    let dragged = string("dragged");
    open(&s, &dragged, 2, (30.0, 10.0));
    let gap = base(&s, &dragged);
    // Let go away from the gap: the box under the pointer.
    let p = s.list.compute_point(&s.animator, &graphene::Point::new(150.0, (gap.y + 90.0) as f32)).unwrap();
    // (Not over another row's near half: the gap stays.)
    s.animator.drop_motion(p.x() as f64, p.y() as f64);
    let at = s.animator.drop_position().unwrap();
    wait_for("settled", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    let after = s.store.item(at).unwrap();
    drop_and_follow(&s, &dragged, &after, at);

    // A new object for the dropped thing (as relm4's typed views make), into the gap.
    let stand_in = string("copy");
    open(&s, &stand_in, 5, (10.0, 10.0));
    let copy = string("copy");
    let after = s.store.item(5).unwrap();
    // It starts where the box was let go: the pointer minus the hotspot.
    drop_and_follow(&s, &copy, &after, 5);
    assert_eq!(s.store.item(5).as_ref(), Some(&copy));

    // Nothing put in: the gap closes as for a cancel.
    let stand_in = string("nothing");
    open(&s, &stand_in, 4, (10.0, 10.0));
    assert!(s.animator.finish_drop_with(|_| {}).is_none());
    assert_eq!(shown(&s).n_items(), s.store.n_items());
    follow_glide(&s, &[s.store.item(4).unwrap()], None, "nothing dropped");
    // Without a drop going on, nothing is asked.
    assert!(s.animator.finish_drop_with(|_| panic!("no drop")).is_none());
    s.window.destroy();
}

fn drop_starts_at_the_pointer() {
    let s = list_scene();
    let stand_in = string("x");
    open(&s, &stand_in, 3, (12.0, 8.0));
    let gap = base(&s, &stand_in);
    // The pointer over the gap, 30 px right of where the box would sit.
    let (px, py) = (gap.x + 12.0 + 30.0, gap.y + 8.0 + 3.0);
    let p = s.list.compute_point(&s.animator, &graphene::Point::new(px as f32, py as f32)).unwrap();
    s.animator.drop_motion(p.x() as f64, p.y() as f64);
    assert_eq!(s.animator.drop_position(), Some(3));
    let item = string("in");
    s.animator.finish_drop_with(|position| s.store.insert(position, &item));
    frames(&s.window, 1);
    let (start, _) = s.animator.arrival_rect(&item).expect("flies");
    assert!((start.x - (px - 12.0)).abs() < 1.5 && (start.y - (py - 8.0)).abs() < 1.5, "from the box under the pointer: {start:?}");
    assert!((start.w - gap.w).abs() < 1.0 && (start.h - gap.h).abs() < 1.0, "at the gap's size");
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0
    });
    s.window.destroy();
}

/// A drag icon unlike the row (a card): the gap opens where the icon's centre is, and
/// the item flies from the icon's box (at the icon's size) into its row, the box
/// shrinking to the row's size without a jump.
fn drop_icon() {
    let s = list_scene();
    let (w, h) = (200.0, 100.0);
    let icon = gdk::MemoryTexture::new(200, 100, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(vec![200u8; 200 * 100 * 4]), 200 * 4);
    let hotspot = (20.0, 20.0);
    let row6 = s.store.item(6).unwrap();
    let r = base(&s, &row6);
    // The pointer 3 px into row 6: the icon's centre is 30 px further down, in row 6's
    // far half (after it); a box the row's size held there would be in its near half.
    let p = s.list.compute_point(&s.animator, &graphene::Point::new((r.x + 30.0) as f32, (r.y + 3.0) as f32)).unwrap();
    let (px, py) = (p.x() as f64, p.y() as f64);
    s.animator.set_drop_icon(&icon, w, h);
    let stand_in = string("x");
    assert!(s.animator.begin_drop(&stand_in, px, py, hotspot));
    assert_eq!(s.animator.drop_position(), Some(7), "at the icon's centre");
    wait_for("open", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    let gap = base(&s, &stand_in);
    let item = string("in");
    s.animator.finish_drop_with(|position| s.store.insert(position, &item));
    frames(&s.window, 1);
    let (start, _) = s.animator.arrival_rect(&item).expect("flies");
    let held = s.animator.compute_point(&s.list, &graphene::Point::new((px - hotspot.0) as f32, (py - hotspot.1) as f32)).unwrap();
    assert!((start.x - held.x() as f64).abs() < 1.5 && (start.y - held.y() as f64).abs() < 1.5, "from the icon's box: {start:?}");
    assert!((start.w - w).abs() < 2.0 && (start.h - h).abs() < 2.0, "at the icon's size: {start:?}");
    // It shrinks to the row's size and lands in the gap, a step at a time.
    let mut last = start;
    while let Some((now, _)) = s.animator.arrival_rect(&item) {
        let step = (now.x - last.x).abs().max((now.y - last.y).abs()).max((now.w - last.w).abs()).max((now.h - last.h).abs());
        assert!(step < 40.0, "no jump: {last:?} → {now:?}");
        last = now;
        frames(&s.window, 1);
    }
    assert!((last.w - gap.w).abs() < 3.0 && (last.h - gap.h).abs() < 3.0 && (last.y - gap.y).abs() < 3.0, "into the gap: {last:?} vs {gap:?}");
    assert!(near(base(&s, &item), gap), "its row is the gap's");
    // The icon is forgotten with the drop: the next drop holds a box the row's size, its
    // centre (2 px below the pointer here) in row 6's near half.
    let p = s.list.compute_point(&s.animator, &graphene::Point::new((r.x + 30.0) as f32, (base(&s, &row6).y + 3.0) as f32)).unwrap();
    let other = string("y");
    assert!(s.animator.begin_drop(&other, p.x() as f64, p.y() as f64, hotspot));
    let at6 = s.store.find(&row6).unwrap();
    assert_eq!(s.animator.drop_position(), Some(at6), "without the icon");
    s.animator.cancel_drop();
    s.window.destroy();
}

fn grid_view() {
    let store = strings(120, "cell ");
    let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory()));
    grid.set_max_columns(3);
    grid.set_min_columns(3);
    let s = scene_with(grid.upcast(), store);
    let cell4 = s.store.item(4).unwrap();
    let cell5 = s.store.item(5).unwrap();
    let r4 = base(&s, &cell4);
    // The far half of cell 4 (the middle of its line): after it.
    let stand_in = string("in grid");
    let (x, y) = held_over(&s, &cell4, 0.85, 0.5, (5.0, 20.0));
    assert!(s.animator.begin_drop(&stand_in, x, y, (5.0, 20.0)));
    assert_eq!(s.animator.drop_position(), Some(5));
    // Cell 5 (end of the line) moves to the next line's start.
    let r5 = base(&s, &cell5);
    follow_glide(&s, &[cell5.clone(), s.store.item(6).unwrap()], Some(&stand_in), "a grid's gap");
    let now5 = base(&s, &cell5);
    assert!(now5.y > r5.y + 30.0 && now5.x < r5.x, "cell 5 wraps to the next line: {r5:?} → {now5:?}");
    let gap = base(&s, &stand_in);
    assert!((gap.x - r5.x).abs() < 1.0 && (gap.y - r5.y).abs() < 1.0, "the gap is where cell 5 was");
    // The near half of cell 4: before it.
    let (x, y) = held_over(&s, &cell4, 0.1, 0.5, (5.0, 20.0));
    s.animator.drop_motion(x, y);
    assert_eq!(s.animator.drop_position(), Some(4));
    follow_glide(&s, std::slice::from_ref(&cell4), Some(&stand_in), "a grid's gap moves");
    assert!(base(&s, &cell4).x > r4.x, "cell 4 moves aside");
    let item = string("cell new");
    let after = s.store.item(4).unwrap();
    drop_and_follow(&s, &item, &after, 4);
    s.window.destroy();
}

fn sorted_and_filtered() {
    let store = strings(100, "row ");
    let sorter = gtk::StringSorter::new(Some(gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string")));
    let filter = gtk::CustomFilter::new(|o| !text(o).starts_with("hidden"));
    let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter));
    let sorted = gtk::SortListModel::new(Some(filtered), Some(sorter));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(sorted))), Some(factory()));
    let s = scene_with(list.upcast(), store);
    // "row 004x" sorts after "row 004": the gap opens there, wherever the pointer is.
    let row9 = s.store.item(9).unwrap();
    let (x, y) = over(&s, &row9, 0.5, 0.2);
    let stand_in = string("row 004x");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(5), "where the sorter puts it");
    follow_glide(&s, &[s.store.item(5).unwrap()], Some(&stand_in), "a sorted gap");
    let (x, y) = over(&s, &s.store.item(1).unwrap(), 0.5, 0.2);
    s.animator.drop_motion(x, y);
    assert_eq!(s.animator.drop_position(), Some(5), "the gap doesn't follow the pointer");
    // Dropped: the app appends to its store; the sorted model puts it in the gap.
    let item = string("row 004x");
    let gap = in_window(&s, base(&s, &stand_in));
    let took = s.animator.finish_drop_with(|_| s.store.append(&item));
    assert_eq!(took.as_ref(), Some(&item));
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0 && !s.animator.is_animating()
    });
    assert!(near(in_window(&s, base(&s, &item)), gap), "it lands in the gap");
    // A filter refuses it: no gap.
    let hidden = string("hidden 1");
    assert!(s.animator.begin_drop(&hidden, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), None);
    assert_eq!(shown(&s).n_items(), 101, "nothing opens");
    s.animator.cancel_drop();
    s.window.destroy();
}

/// A list sorted by the app's own rule (`DropOrder::Pointer`): the gap follows the
/// pointer over the sorted model, and on the drop the app gives the item a key that sorts
/// it into the gap (here its name: between its neighbours' names). With a section sorter
/// the gap joins the section it is in, and the app reads which (`drop_section`).
fn drop_order_pointer() {
    let store = strings(100, "row ");
    let expr = gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string");
    let sorted = gtk::SortListModel::new(Some(store.clone()), Some(gtk::StringSorter::new(Some(expr.clone()))));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(sorted.clone()))), Some(factory()));
    let s = scene_with(list.upcast(), store);
    assert_eq!(s.animator.drop_order(), gtk_smth::DropOrder::Sorter);
    s.animator.set_drop_order(gtk_smth::DropOrder::Pointer);
    // The sorter would put "zzz" last; the gap opens under the pointer instead.
    let (row1, row2, row9) = (s.store.item(1).unwrap(), s.store.item(2).unwrap(), s.store.item(9).unwrap());
    let (x, y) = over(&s, &row9, 0.5, 0.2);
    let stand_in = string("zzz");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(9), "under the pointer, not where the sorter puts it");
    follow_glide(&s, std::slice::from_ref(&row9), Some(&stand_in), "the gap opens at the pointer");
    let (x, y) = over(&s, &row1, 0.5, 0.2);
    s.animator.drop_motion(x, y);
    assert_eq!(s.animator.drop_position(), Some(1), "it follows the pointer");
    follow_glide(&s, &[row1.clone(), row2.clone()], Some(&stand_in), "the gap follows");
    // Dropped: the app names the item to sort between its neighbours ("row 000" and
    // "row 001"), and the sorted model puts it into the gap.
    let gap = in_window(&s, base(&s, &stand_in));
    let took = s.animator.finish_drop_with(|position| {
        assert_eq!(position, 1, "the position in the sorted model");
        assert_eq!(s.animator.drop_position(), Some(1), "asked while it is put in");
        let before = text(&sorted.item(position - 1).unwrap());
        s.store.append(&string(&format!("{before}m")));
    });
    let item = took.expect("an item took the gap");
    assert_eq!(text(&item), "row 000m");
    assert_eq!(s.animator.drop_position(), None, "after the drop");
    assert_eq!(sorted.item(1).as_ref(), Some(&item), "sorted into the gap");
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0 && !s.animator.is_animating()
    });
    assert!(near(in_window(&s, base(&s, &item)), gap), "it lands in the gap");
    // Back to the sorter mid-drop: the gap goes where the sorter puts it.
    let stand_in = string("row 004x");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(1));
    s.animator.set_drop_order(gtk_smth::DropOrder::Sorter);
    assert_eq!(s.animator.drop_position(), Some(6), "where the sorter puts it (after the drop's row 000m)");
    s.animator.cancel_drop();
    s.window.destroy();

    // Sections by the first letter: "zebra" would sort into a section of its own at the
    // end; under the pointer, at the start of banana's section, it joins the a section.
    let store = gio::ListStore::new::<gtk::StringObject>();
    for word in ["apple", "avocado", "banana", "blueberry", "cherry"] {
        store.append(&gtk::StringObject::new(word));
    }
    let by_letter = gtk::CustomSorter::new(|a, b| text(a)[..1].cmp(&text(b)[..1]).into());
    let sorted = gtk::SortListModel::new(Some(store.clone()), Some(gtk::StringSorter::new(Some(expr))));
    sorted.set_section_sorter(Some(&by_letter));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(sorted.clone()))), Some(factory()));
    let s = scene_with(list.upcast(), store);
    s.animator.set_drop_order(gtk_smth::DropOrder::Pointer);
    let sections = shown(&s).dynamic_cast::<gtk::SectionModel>().unwrap();
    let (x, y) = over(&s, &s.store.item(2).unwrap(), 0.5, 0.2);
    let stand_in = string("zebra");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(2));
    assert_eq!(s.animator.drop_section(), Some(gtk_smth::DropSection::Previous));
    assert_eq!(sections.section(2), (0, 3), "in the a section");
    assert_eq!(sections.section(3), (3, 5), "b after it");
    wait_for("open", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    let gap = in_window(&s, base(&s, &stand_in));
    let item = s.animator.finish_drop_with(|position| {
        assert_eq!(s.animator.drop_section(), Some(gtk_smth::DropSection::Previous));
        // In the a section (the one before), after avocado.
        let before = text(&sorted.item(position - 1).unwrap());
        s.store.append(&string(&format!("{before}z")));
    });
    let item = item.expect("an item took the gap");
    assert_eq!(s.animator.drop_section(), None);
    assert_eq!(sorted.item(2).as_ref(), Some(&item));
    assert_eq!(sections.section(2), (0, 3));
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0 && !s.animator.is_animating()
    });
    assert!(near(in_window(&s, base(&s, &item)), gap), "it lands in the gap");
    s.window.destroy();
}

/// The headers `factory` has bound, kept up to date.
type Headers = std::rc::Rc<std::cell::RefCell<Vec<gtk::ListHeader>>>;

fn track_headers(factory: &gtk::SignalListItemFactory) -> Headers {
    let bound = Headers::default();
    let b = bound.clone();
    factory.connect_bind(move |_, h| b.borrow_mut().push(h.clone().downcast().unwrap()));
    let b = bound.clone();
    factory.connect_unbind(move |_, h| b.borrow_mut().retain(|x| x.upcast_ref::<glib::Object>() != h));
    bound
}

/// Every header in `bound` shows the first item of its section, with the section's start
/// and end, as the list's model has them now.
fn assert_headers(list: &gtk::ListView, bound: &Headers, what: &str) {
    let model = list.model().unwrap();
    let sections = model.dynamic_cast_ref::<gtk::SectionModel>().unwrap();
    for h in bound.borrow().iter() {
        let (start, end) = sections.section(h.start());
        let item = h.item().unwrap();
        assert_eq!((h.start(), h.end(), Some(&item)), (start, end, model.item(start).as_ref()), "{what}: the header of {} ({}–{})", text(&item), h.start(), h.end());
    }
    assert!(bound.borrow().len() >= 3, "{what}: headers shown");
}

fn sections() {
    // Sections by the first letter, with headers.
    let store = gio::ListStore::new::<gtk::StringObject>();
    for word in ["apple", "avocado", "banana", "blueberry", "cherry", "date", "dragonfruit"] {
        store.append(&gtk::StringObject::new(word));
    }
    let expr = gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string");
    let by_letter = gtk::CustomSorter::new(|a, b| text(a)[..1].cmp(&text(b)[..1]).into());
    let sorted = gtk::SortListModel::new(Some(store.clone()), Some(gtk::StringSorter::new(Some(expr))));
    sorted.set_section_sorter(Some(&by_letter));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(sorted))), Some(factory()));
    let headers = gtk::SignalListItemFactory::new();
    headers.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::new(None)));
    });
    headers.connect_bind(|_, h| {
        let h = h.downcast_ref::<gtk::ListHeader>().unwrap();
        h.child().and_downcast::<gtk::Label>().unwrap().set_label(&text(&h.item().unwrap())[..1]);
    });
    let bound = track_headers(&headers);
    list.set_header_factory(Some(&headers));
    let s = scene_with(list.clone().upcast(), store);
    let model = shown(&s);
    let sections = model.dynamic_cast_ref::<gtk::SectionModel>().unwrap().clone();
    let (x, y) = over(&s, &s.store.item(0).unwrap(), 0.5, 0.5);
    // "blackberry" joins the b section: between banana and blueberry.
    let stand_in = string("blackberry");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(3));
    assert_eq!(sections.section(3), (2, 5), "in the b section");
    assert_eq!(sections.section(0), (0, 2));
    assert_eq!(sections.section(5), (5, 6), "c after it");
    frames(&s.window, 2);
    assert_headers(&list, &bound, "blackberry");
    s.animator.cancel_drop();
    assert_headers(&list, &bound, "blackberry, cancelled");
    assert_eq!(sections.section(3), (2, 4));
    // "coconut" after cherry, in c; "elderberry" at the end, its own section with its own
    // header.
    let stand_in = string("elderberry");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(7));
    assert_eq!(sections.section(7), (7, 8), "a section of its own");
    assert_eq!(sections.section(6), (5, 7), "d ends before it");
    frames(&s.window, 2);
    assert_headers(&list, &bound, "elderberry");
    s.animator.cancel_drop();
    assert_headers(&list, &bound, "elderberry, cancelled");
    let stand_in = string("aardvark");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(0));
    assert_eq!(sections.section(0), (0, 3), "first in the a section");
    assert_eq!(sections.section(3), (3, 5));
    frames(&s.window, 2);
    assert_headers(&list, &bound, "aardvark");
    s.animator.cancel_drop();
    // (No header keeps the stand-in that headed its section.)
    assert_headers(&list, &bound, "aardvark, cancelled");
    // "cranberry": its own section between b and c? No: c ("cherry" < "cranberry").
    let stand_in = string("cranberry");
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    assert_eq!(s.animator.drop_position(), Some(5));
    assert_eq!(sections.section(5), (4, 6), "after cherry, in c");
    assert_eq!(sections.section(6), (6, 8), "d after it");
    let item = string("cranberry");
    s.animator.finish_drop_with(|_| s.store.append(&item));
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0 && !s.animator.is_animating()
    });
    assert_eq!(sections.section(5), (4, 6));
    assert_headers(&list, &bound, "cranberry, dropped");
    s.window.destroy();
}

/// A list with sections of the app's own (a `GtkFlattenListModel`: each list a section)
/// and headers: the default gap joins the section before it (the first at the start);
/// with `DropSections::Headers` a header is passed like a row (the end of one section
/// or the start of the next); with `DropSections::Open` the gap also opens a section of
/// its own, before the first header and between two sections, with a header, and the
/// app's new section takes its place on the drop.
fn drop_sections() {
    let outer = gio::ListStore::new::<gio::ListStore>();
    for (letter, n) in [("a", 3), ("b", 3), ("c", 2)] {
        outer.append(&strings(n, &format!("{letter} ")));
    }
    let section = |k: u32| outer.item(k).and_downcast::<gio::ListStore>().unwrap();
    let flat = gtk::FlattenListModel::new(Some(outer.clone()));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(flat.clone()))), Some(factory()));
    let headers = gtk::SignalListItemFactory::new();
    headers.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::builder().height_request(24).build()));
    });
    headers.connect_bind(|_, h| {
        let h = h.downcast_ref::<gtk::ListHeader>().unwrap();
        h.child().and_downcast::<gtk::Label>().unwrap().set_label(&text(&h.item().unwrap())[..1]);
    });
    let bound = track_headers(&headers);
    list.set_header_factory(Some(&headers));
    let s = scene_with(list.clone().upcast(), gio::ListStore::new::<gtk::StringObject>());
    let sections = shown(&s).dynamic_cast::<gtk::SectionModel>().unwrap();
    let item = |p: u32| flat.item(p).unwrap();
    let row = base(&s, &item(0));
    let hotspot = (10.0, 10.0);
    // The pointer holding a row-sized box whose middle is at `y` (the list's coordinates).
    let at_y = |y: f64| {
        let p = s.list.compute_point(&s.animator, &graphene::Point::new((row.x + hotspot.0) as f32, (y - row.h / 2.0 + hotspot.1) as f32)).unwrap();
        (p.x() as f64, p.y() as f64)
    };
    // The box of the header whose section starts with `first` (the list's coordinates).
    let header = |first: &glib::Object| -> Rect {
        let h = bound.borrow().iter().find(|h| h.item().as_ref() == Some(first)).cloned().expect("its header is shown");
        let b = h.child().unwrap().parent().unwrap().compute_bounds(&s.list).unwrap();
        Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
    };
    let settle = || {
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating()
        })
    };
    let check = |at: u32, join: gtk_smth::DropSection, own: (u32, u32), what: &str| {
        assert_eq!(s.animator.drop_position(), Some(at), "{what}: the position");
        assert_eq!(s.animator.drop_section(), Some(join), "{what}: the section");
        assert_eq!(sections.section(at), own, "{what}: the gap's section");
        frames(&s.window, 1);
        assert_headers(&list, &bound, what);
    };
    use gtk_smth::DropSection::{Next, Own, Previous};

    // The default: over the first header, the first section; over b's header, the end of a.
    assert_eq!(s.animator.drop_sections(), gtk_smth::DropSections::Join);
    let stand_in = string("new");
    let (x, y) = at_y(header(&item(0)).y + 2.0);
    assert!(s.animator.begin_drop(&stand_in, x, y, hotspot));
    check(0, Next, (0, 4), "join, the start");
    settle();
    let hb = header(&item(3));
    let (x, y) = at_y(hb.y + hb.h * 0.75);
    s.animator.drop_motion(x, y);
    check(3, Previous, (0, 4), "join, b's header");
    s.animator.cancel_drop();
    settle();

    // Headers: past b's header's middle, the start of b; before it, the end of a.
    s.animator.set_drop_sections(gtk_smth::DropSections::Headers);
    let hb = header(&item(3));
    let (x, y) = at_y(hb.y + hb.h * 0.25);
    assert!(s.animator.begin_drop(&stand_in, x, y, hotspot));
    check(3, Previous, (0, 4), "headers, before b's header's middle");
    settle();
    check(3, Previous, (0, 4), "headers, before b's header's middle, settled");
    let hb = header(&item(3));
    let (x, y) = at_y(hb.y + hb.h * 0.75);
    s.animator.drop_motion(x, y);
    check(3, Next, (3, 7), "headers, past b's header's middle");
    // (The header moves up past the gap; the rows stay.)
    let before = drawn(&s, &item(3));
    settle();
    assert!(near(drawn(&s, &item(3)), before), "b's first row stays");
    check(3, Next, (3, 7), "headers, past b's header's middle, settled");
    let hb = header(&stand_in);
    let (x, y) = at_y(hb.y + hb.h * 0.25);
    s.animator.drop_motion(x, y);
    check(3, Previous, (0, 4), "headers, back before b's header's middle");
    settle();
    // Over the first header: still the first section (there is none before it).
    let (x, y) = at_y(header(&item(0)).y + 2.0);
    s.animator.drop_motion(x, y);
    check(0, Next, (0, 4), "headers, the start");
    settle();
    // Dropped at the start of b: the app puts it first in its b list.
    let hb = header(&item(3));
    let (x, y) = at_y(hb.y + hb.h * 0.75);
    s.animator.drop_motion(x, y);
    settle();
    check(3, Next, (3, 7), "headers, b's start again");
    let gap = in_window(&s, base(&s, &stand_in));
    let took = s.animator.finish_drop_with(|position| {
        assert_eq!((position, s.animator.drop_section()), (3, Some(Next)));
        section(1).insert(0, &string("b new"));
    });
    let dropped = took.expect("an item took the gap");
    settle();
    assert_eq!(sections.section(3), (3, 7), "first in b");
    assert!(near(in_window(&s, base(&s, &dropped)), gap), "it lands in the gap");
    // (Only its own section's header: after an insert GTK 4.22 leaves the later headers'
    // start and end as they were, with or without a drop; see TODO.md, "Let GTK know".)
    assert!(bound.borrow().iter().any(|h| h.item().as_ref() == Some(&dropped) && (h.start(), h.end()) == (3, 7)), "b's header starts with it");

    // Open: before the first header's middle, a section of its own at the start, with a
    // header; the app's new section takes its place on the drop.
    s.animator.set_drop_sections(gtk_smth::DropSections::Open);
    let ha = header(&item(0));
    let (x, y) = at_y(ha.y + ha.h * 0.25);
    assert!(s.animator.begin_drop(&stand_in, x, y, hotspot));
    check(0, Own, (0, 1), "open, the start");
    assert_eq!(sections.section(1), (1, 4), "a after it");
    settle();
    check(0, Own, (0, 1), "open, the start, settled");
    assert!(bound.borrow().iter().any(|h| h.item().as_ref() == Some(&stand_in)), "a header for the gap's section");
    // Past a's header's middle (moved down by the new one): the first section again.
    let ha = header(&item(0));
    let (x, y) = at_y(ha.y + ha.h * 0.75);
    s.animator.drop_motion(x, y);
    check(0, Next, (0, 4), "open, past the first header");
    settle();
    let ha = header(&stand_in);
    let (x, y) = at_y(ha.y + ha.h * 0.25);
    s.animator.drop_motion(x, y);
    check(0, Own, (0, 1), "open, the start again");
    settle();
    let gap = in_window(&s, base(&s, &stand_in));
    let took = s.animator.finish_drop_with(|position| {
        assert_eq!((position, s.animator.drop_section()), (0, Some(Own)));
        let new = gio::ListStore::new::<gtk::StringObject>();
        new.append(&string("n new"));
        outer.insert(0, &new);
    });
    let dropped = took.expect("an item took the gap");
    settle();
    assert_eq!(sections.section(0), (0, 1), "a section of its own");
    assert!(near(in_window(&s, base(&s, &dropped)), gap), "it lands in the gap");
    assert!(bound.borrow().iter().any(|h| h.item().as_ref() == Some(&dropped) && (h.start(), h.end()) == (0, 1)), "its section's header");

    // Between a (1–3) and b (4–7, with the item dropped there): past a's last row, before b's header's middle, a
    // section of its own; over that row's far half, the end of a; past b's header's
    // middle, the start of b.
    let (a_last, b_first) = (item(3), item(4));
    let hb = header(&b_first);
    let (x, y) = at_y(hb.y + 1.0);
    assert!(s.animator.begin_drop(&stand_in, x, y, hotspot));
    check(4, Own, (4, 5), "open, between a and b");
    settle();
    check(4, Own, (4, 5), "open, between a and b, settled");
    let r = base(&s, &a_last);
    let (x, y) = at_y(r.y + r.h * 0.75);
    s.animator.drop_motion(x, y);
    check(4, Previous, (1, 5), "open, over a's last row's far half");
    settle();
    check(4, Previous, (1, 5), "open, over a's last row's far half, settled");
    let hb = header(&b_first);
    let (x, y) = at_y(hb.y + hb.h * 0.75);
    s.animator.drop_motion(x, y);
    check(4, Next, (4, 9), "open, past b's header's middle");
    settle();
    s.animator.cancel_drop();
    settle();
    assert_headers(&list, &bound, "open, cancelled");
    s.window.destroy();
}

fn model_changes_and_scrolling() {
    let s = list_scene();
    let stand_in = string("held");
    open(&s, &stand_in, 6, (10.0, 10.0));
    // Items put in before the gap: it moves with the rows (under the pointer it is
    // looked for again once they are laid out).
    s.store.insert(0, &string("new 1"));
    assert_eq!(s.animator.drop_position(), Some(7), "the gap stays before row 6");
    assert_eq!(shown(&s).item(7).as_ref(), Some(&stand_in));
    // Removed around the gap: it stays, after what's left.
    s.store.splice(5, 4, &[string("new 2")]);
    assert_eq!(s.animator.drop_position(), Some(6));
    assert_eq!(shown(&s).item(6).as_ref(), Some(&stand_in));
    assert_eq!(shown(&s).item(5).map(|o| text(&o)).as_deref(), Some("new 2"));
    // Put in right at the gap: after it.
    s.store.insert(6, &string("new 3"));
    assert_eq!(shown(&s).item(6).as_ref(), Some(&stand_in));
    wait_for("settled", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    // The pointer stays put while the list scrolls under it: the gap goes to the rows
    // under the pointer.
    let vadj = s.list.property::<gtk::Adjustment>("vadjustment");
    let before = s.animator.drop_position().unwrap();
    vadj.set_value(vadj.value() + 200.0);
    wait_for("the gap follows the scrolling", || {
        frames(&s.window, 1);
        s.animator.drop_position().is_some_and(|p| p >= before + 4)
    });
    wait_for("settled", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    assert_empty_row(&s, &stand_in, "after scrolling");
    s.animator.cancel_drop();
    assert_eq!(shown(&s).n_items(), s.store.n_items());
    // A stand-in that is in the model is refused.
    let complaints = gtk_complaints(|| {
        assert!(!s.animator.begin_drop(&s.store.item(3).unwrap(), 10.0, 10.0, (0.0, 0.0)));
    });
    assert!(complaints.iter().any(|c| c.contains("stand-in")), "{complaints:?}");
    s.window.destroy();
}

fn several_items() {
    let s = list_scene();
    let (a, b) = (string("a"), string("b"));
    let row2 = s.store.item(2).unwrap();
    let (y2, h) = (base(&s, &row2).y, base(&s, &row2).h);
    // Held by the second one: its box's centre is in row 2's upper half.
    let (x, y) = held_over(&s, &row2, 0.5, 0.25, (10.0, 4.0));
    assert!(s.animator.begin_drop_many(&[a.clone(), b.clone()], 1, x, y, (10.0, 4.0)));
    assert_eq!(s.animator.drop_position(), Some(2));
    assert_eq!(shown(&s).n_items(), 202);
    follow_glide(&s, std::slice::from_ref(&row2), Some(&a), "two make room");
    assert_empty_row(&s, &b, "the second one");
    assert!((base(&s, &row2).y - (y2 + 2.0 * h)).abs() < 1.0, "room for two");
    let (ga, gb) = (in_window(&s, base(&s, &a)), in_window(&s, base(&s, &b)));
    let (na, nb) = (string("a"), string("b"));
    let took = s.animator.finish_drop_many_with(|p| s.store.splice(p, 0, &[na.clone(), nb.clone()]));
    assert_eq!(took, vec![na.clone(), nb.clone()]);
    frames(&s.window, 1);
    let (sa, _) = s.animator.arrival_rect(&na).unwrap();
    let (sb, _) = s.animator.arrival_rect(&nb).unwrap();
    assert!((sb.y - sa.y - h).abs() < 1.0, "held as they were in the drag");
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0 && !s.animator.is_animating()
    });
    assert!(near(in_window(&s, base(&s, &na)), ga) && near(in_window(&s, base(&s, &nb)), gb), "each in its gap");
    assert_eq!(s.animator.n_ghosts(), 0);
    s.window.destroy();
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    let s = list_scene();
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(&s.window, 3);
        // The gap opens without movement: the rows are at their places at once and
        // crossfade there.
        let row3 = s.store.item(3).unwrap();
        let stand_in = string("reduced");
        let (x, y) = over(&s, &row3, 0.5, 0.2);
        assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
        frames(&s.window, 1);
        assert!(near(drawn(&s, &row3), base(&s, &row3)), "reduced: no movement");
        assert_empty_row(&s, &stand_in, "reduced");
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating() && s.animator.n_ghosts() == 0
        });
        // Dropped: nothing flies; the row fades in in the gap, a picture fades out where
        // it was let go.
        let item = string("reduced in");
        s.animator.finish_drop_with(|p| s.store.insert(p, &item));
        frames(&s.window, 1);
        assert_eq!(s.animator.n_arrivals(), 0, "reduced: nothing flies");
        assert!(row_in_place(&s, &item) && s.animator.row_widget(&item).unwrap().opacity() < 1.0, "reduced: fades in in the gap");
        assert_eq!(s.layer.n_flights(), 1, "reduced: the picture fades out where it was let go");
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating() && s.layer.n_flights() == 0
        });
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let row3 = s.store.item(3).unwrap();
    let stand_in = string("off");
    let (x, y) = over(&s, &row3, 0.5, 0.2);
    assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
    frames(&s.window, 1);
    assert!(!s.animator.is_animating() && s.animator.n_ghosts() == 0, "off: the gap is just there");
    assert_empty_row(&s, &stand_in, "off");
    let item = string("off in");
    s.animator.finish_drop_with(|p| s.store.insert(p, &item));
    frames(&s.window, 1);
    assert!(s.animator.n_arrivals() == 0 && !s.animator.is_animating() && row_in_place(&s, &item), "off: it is just there");
    assert_eq!(s.animator.row_widget(&item).unwrap().opacity(), 1.0);
    settings.set_gtk_enable_animations(true);
    s.window.destroy();
}

/// The `posinset` / `setsize` relation `relation` GTK holds for `row` (probed: GTK's test
/// API only compares), if it is one of `0..=max`.
fn relation(row: &gtk::Widget, relation: gtk::AccessibleRelation, max: i32) -> Option<i32> {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let accessible = row.upcast_ref::<gtk::Accessible>();
    (0..=max).find(|&v| unsafe {
        let message = gtk::ffi::gtk_test_accessible_check_relation(accessible.to_glib_none().0, relation.into_glib(), v as std::ffi::c_int);
        let same = message.is_null();
        glib::ffi::g_free(message as glib::ffi::gpointer);
        same
    })
}

/// Each row's label and what screen readers are told of its place: position in the set
/// and set size, in the order the list view has them.
fn positions(list: &gtk::Widget) -> Vec<(String, Option<i32>, Option<i32>)> {
    let mut out = Vec::new();
    let mut row = list.first_child();
    while let Some(r) = row {
        if let Some(label) = r.first_child().and_downcast::<gtk::Label>()
            && r.is_child_visible()
            && r.opacity() > 0.0
        {
            out.push((label.label().to_string(), relation(&r, gtk::AccessibleRelation::PosInSet, 300), relation(&r, gtk::AccessibleRelation::SetSize, 300)));
        }
        row = r.next_sibling();
    }
    out.sort();
    out
}

/// What screen readers are told of the rows' places (`posinset`, `setsize`) matches a
/// stock list view without the animator after the same changes: an insert, a removal and
/// a drop. Every row gets the new set size; the rows after a change keep their position
/// in the set (GTK sets it only when it binds a row, stock and here alike). While a drop
/// hovers, the rows keep the set size of the app's model.
fn accessible_positions_as_stock() {
    let s = list_scene();
    let stock_store = strings(200, "row ");
    let stock = gtk::ListView::new(Some(gtk::SingleSelection::new(Some(stock_store.clone()))), Some(factory()));
    let scrolled = gtk::ScrolledWindow::builder().child(&stock).hscrollbar_policy(gtk::PolicyType::Never).build();
    let stock_window = gtk::Window::builder().child(&scrolled).default_width(360).default_height(480).build();
    stock_window.present();
    wait_for("shown", || stock.first_child().is_some() && stock.height() > 0);
    let settle = |what: &str| {
        wait_for(what, || {
            frames(&s.window, 1);
            frames(&stock_window, 1);
            !s.animator.is_animating()
        });
    };
    let compare = |what: &str| {
        settle(what);
        let (ours, theirs) = (positions(&s.list), positions(stock.upcast_ref()));
        assert!(!ours.is_empty(), "{what}: rows");
        assert!(ours.iter().all(|r| r.2 == Some(s.store.n_items() as i32)), "{what}: every row has the set size {}: {ours:?}", s.store.n_items());
        assert_eq!(ours, theirs, "{what}: as a stock list view");
    };
    compare("at the start");
    s.store.insert(2, &string("new"));
    stock_store.insert(2, &string("new"));
    compare("an insert");
    s.store.remove(4);
    stock_store.remove(4);
    compare("a removal");

    let stand_in = string("dropped");
    open(&s, &stand_in, 3, (10.0, 10.0));
    let n = s.store.n_items() as i32;
    let hovering = positions(&s.list);
    assert!(hovering.iter().all(|r| r.2 == Some(n)), "hovering: the set size of the app's model ({n}): {hovering:?}");
    s.animator.cancel_drop();
    compare("a cancelled drop");
    let stand_in = string("dropped");
    open(&s, &stand_in, 3, (10.0, 10.0));
    s.animator.finish_drop_with(|p| s.store.insert(p, &stand_in));
    stock_store.insert(3, &string("dropped"));
    compare("a drop");
    stock_window.destroy();
    s.window.destroy();
}

thread_local! {
    /// What the app's factory got that it shouldn't have (a stand-in, a widget not its
    /// own, a bind without an unbind).
    static WRONG: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The list items the app's factory has bound now.
    static APP_BOUND: std::cell::RefCell<std::collections::HashSet<usize>> = std::cell::RefCell::new(std::collections::HashSet::new());
    /// Items the app's factory must not see (the stand-ins).
    static FORBIDDEN: std::cell::RefCell<Vec<glib::Object>> = const { std::cell::RefCell::new(Vec::new()) };
    /// The list items a stand-in factory has bound, and how many of them the app's
    /// factory bound afterwards (a row widget recycled from a stand-in to an item).
    static STAND_IN_ITEMS: std::cell::RefCell<std::collections::HashSet<usize>> = std::cell::RefCell::new(std::collections::HashSet::new());
    static RECYCLED: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    /// What the stand-in factories did, in order.
    static STAND_IN_STEPS: std::cell::RefCell<Vec<&'static str>> = const { std::cell::RefCell::new(Vec::new()) };
}

fn wrong(what: String) {
    WRONG.with_borrow_mut(|w| w.push(what));
}

fn key(o: &glib::Object) -> usize {
    o.as_ptr() as usize
}

/// An app's factory that can only show its own items (strings that aren't stand-ins),
/// and notes what it gets wrong: a stand-in, a widget not its own, a bind without an
/// unbind (or the other way round).
fn strict_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, o| {
        let item = o.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::Label::builder().height_request(40).width_request(80).build()));
    });
    factory.connect_bind(|_, o| {
        let item = o.downcast_ref::<gtk::ListItem>().unwrap();
        let shown = item.item().unwrap();
        if !shown.is::<gtk::StringObject>() || FORBIDDEN.with_borrow(|f| f.contains(&shown)) {
            wrong(format!("the app's bind got a stand-in ({})", shown.type_().name()));
            return;
        }
        if !APP_BOUND.with_borrow_mut(|b| b.insert(key(o))) {
            wrong("bound twice".into());
        }
        if STAND_IN_ITEMS.with_borrow(|s| s.contains(&key(o))) {
            RECYCLED.set(RECYCLED.get() + 1);
        }
        match item.child().and_downcast::<gtk::Label>() {
            Some(label) => label.set_label(&text(&shown)),
            None => wrong("bind: not the app's widget".into()),
        }
        LIST_ITEMS.with_borrow_mut(|v| v.push((shown.downgrade(), item.downgrade())));
    });
    factory.connect_unbind(|_, o| {
        if !APP_BOUND.with_borrow_mut(|b| b.remove(&key(o))) {
            wrong("unbind without a bind".into());
        }
        if !o.downcast_ref::<gtk::ListItem>().unwrap().child().is_some_and(|c| c.is::<gtk::Label>()) {
            wrong("unbind: not the app's widget".into());
        }
    });
    factory.connect_teardown(|_, o| {
        if APP_BOUND.with_borrow(|b| b.contains(&key(o))) {
            wrong("torn down while bound".into());
        }
    });
    factory
}

/// The scene goes (its rows are torn down), and what the strict factories noted.
fn forget_strict(s: Scene) {
    s.window.destroy();
    drop(s);
    for _ in 0..20 {
        glib::MainContext::default().iteration(false);
    }
    FORBIDDEN.with_borrow_mut(|f| f.clear());
    WRONG.with_borrow_mut(|w| w.clear());
    APP_BOUND.with_borrow_mut(|b| b.clear());
    STAND_IN_STEPS.with_borrow_mut(|s| s.clear());
    STAND_IN_ITEMS.with_borrow_mut(|s| s.clear());
    RECYCLED.set(0);
}

/// A stand-in factory: an empty box as tall as a row (named `gap`).
fn gap_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, o| {
        STAND_IN_STEPS.with_borrow_mut(|s| s.push("setup"));
        let item = o.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::Box::builder().name("gap").height_request(40).width_request(80).build()));
    });
    factory.connect_bind(|_, o| {
        STAND_IN_STEPS.with_borrow_mut(|s| s.push("bind"));
        STAND_IN_ITEMS.with_borrow_mut(|s| s.insert(key(o)));
        let item = o.downcast_ref::<gtk::ListItem>().unwrap();
        LIST_ITEMS.with_borrow_mut(|v| v.push((item.item().unwrap().downgrade(), item.downgrade())));
    });
    factory.connect_unbind(|_, _| STAND_IN_STEPS.with_borrow_mut(|s| s.push("unbind")));
    factory.connect_teardown(|_, _| STAND_IN_STEPS.with_borrow_mut(|s| s.push("teardown")));
    factory
}

fn steps(step: &str) -> usize {
    STAND_IN_STEPS.with_borrow(|s| s.iter().filter(|s| **s == step).count())
}

/// Nothing went wrong in the app's factory, and every row drawn shows the app's widget
/// with its own item.
fn assert_app_rows(s: &Scene, what: &str) {
    let wrongs: Vec<String> = WRONG.with_borrow_mut(std::mem::take);
    assert!(wrongs.is_empty(), "{what}: {wrongs:?}");
    let mut row = s.list.first_child();
    let mut n = 0;
    while let Some(r) = row {
        if r.is_child_visible() && r.opacity() > 0.0 && r.can_target() {
            let label = r.first_child().and_downcast::<gtk::Label>().unwrap_or_else(|| panic!("{what}: a row drawn shows the app's widget"));
            assert!(label.label().starts_with("row ") || label.label().starts_with("cell ") || label.label().starts_with("new"), "{what}: a row shows its item: {}", label.label());
            n += 1;
        }
        row = r.next_sibling();
    }
    assert!(n > 0, "{what}: rows");
}

/// Whether GTK holds `state` true for `widget`'s accessible.
fn has_state(widget: &gtk::Widget, state: gtk::AccessibleState) -> bool {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let accessible = widget.upcast_ref::<gtk::Accessible>();
    unsafe {
        let mut value = glib::Value::from(true);
        let message = gtk::ffi::gtk_test_accessible_check_state(accessible.to_glib_none().0, state.into_glib(), &mut value as *mut glib::Value as *mut glib::gobject_ffi::GValue);
        let same = message.is_null();
        glib::ffi::g_free(message as glib::ffi::gpointer);
        same
    }
}

/// The gap's row with a stand-in factory: the stand-in factory's widget, kept empty and
/// hidden from screen readers like any gap.
fn assert_stand_in_row(s: &Scene, stand_in: &glib::Object, what: &str) {
    assert_empty_row(s, stand_in, what);
    let row = s.animator.row_widget(stand_in).unwrap();
    assert!(row.first_child().is_some_and(|c| c.widget_name() == "gap"), "{what}: the gap's row has the stand-in factory's widget");
    assert!(has_state(&row, gtk::AccessibleState::Hidden), "{what}: the gap's row is hidden from screen readers");
}

/// A stand-in factory of the animator's own: the app's factory (which can't show a
/// stand-in) never sees one and gets its `bind` and `unbind` in pairs with its own
/// widget, while the row widgets are recycled between the stand-in and its items
/// (the gap moving, the list scrolling under it); the gap's row is the stand-in
/// factory's, as tall as a row, kept empty and hidden; a drop lands in it; the app
/// putting the stand-in itself in gets its own row; `None` gives the list view the app's
/// factory back.
fn stand_in_factory() {
    // (Long enough that the list view recycles its row widgets as it scrolls.)
    let store = strings(3000, "row ");
    let app = strict_factory();
    let list = gtk::ListView::new(Some(gtk::SingleSelection::new(Some(store.clone()))), Some(app.clone()));
    let s = scene_with(list.upcast(), store);
    let gaps = gap_factory();
    s.animator.set_stand_in_factory(Some(&gaps));
    assert_eq!(s.animator.stand_in_factory().as_ref(), Some(gaps.upcast_ref()));
    assert_ne!(s.list.property::<gtk::ListItemFactory>("factory"), app.clone().upcast::<gtk::ListItemFactory>(), "the list view's factory is the animator's");
    frames(&s.window, 2);
    assert_app_rows(&s, "wrapped");

    // Any object: the app's factory couldn't show this one.
    let stand_in = glib::Object::new::<glib::Object>();
    FORBIDDEN.with_borrow_mut(|f| f.push(stand_in.clone()));
    let row3 = s.store.item(3).unwrap();
    let (y3, h) = (base(&s, &row3).y, base(&s, &row3).h);
    let (x, y) = over(&s, &row3, 0.5, 0.3);
    assert!(s.animator.begin_drop(&stand_in, x, y, (20.0, 20.0)));
    assert_eq!(s.animator.drop_position(), Some(3));
    follow_glide(&s, &[row3.clone(), s.store.item(4).unwrap()], Some(&stand_in), "the gap opens");
    assert_stand_in_row(&s, &stand_in, "opened");
    let gap = base(&s, &stand_in);
    assert!((gap.y - y3).abs() < 1.0 && (gap.h - h).abs() < 1.0, "the gap is a row's size where row 3 was: {gap:?}");
    assert_app_rows(&s, "opened");

    // The gap moves down and back: its row goes to other items and theirs to it.
    for (row, fy) in [(8, 0.8), (1, 0.2), (6, 0.3)] {
        let (x, y) = over(&s, &s.store.item(row).unwrap(), 0.5, fy);
        s.animator.drop_motion(x, y);
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating()
        });
        assert_stand_in_row(&s, &stand_in, "moved");
        assert_app_rows(&s, "moved");
    }
    // The list scrolls under the pointer: rows are recycled while the gap follows.
    let vadj = s.list.property::<gtk::Adjustment>("vadjustment");
    for to in [1500.0, 400.0, 30000.0, 0.0] {
        vadj.set_value(to);
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating()
        });
        if s.animator.row_widget(&stand_in).is_some_and(|w| w.is_child_visible()) {
            assert_stand_in_row(&s, &stand_in, "scrolled");
        }
        assert_app_rows(&s, "scrolled");
    }
    assert!(steps("setup") >= 2, "the gap's row was set up again as it moved: {:?}", STAND_IN_STEPS.with_borrow(|s| s.clone()));
    assert!(RECYCLED.get() > 0, "a row widget went from the stand-in to one of the app's items");

    // Dropped: the item lands in the gap, the app's row for it.
    let (x, y) = over(&s, &s.store.item(2).unwrap(), 0.5, 0.3);
    s.animator.drop_motion(x, y);
    wait_for("settled", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    let new = string("new 1");
    let after = s.store.item(2).unwrap();
    drop_and_follow(&s, &new, &after, 2);
    assert_app_rows(&s, "dropped");
    assert_eq!(steps("setup"), steps("teardown"), "every stand-in row was torn down");
    assert_eq!(steps("bind"), steps("unbind"));

    // The app puts the stand-in itself in (one its factory can show): its row is the
    // app's from then on.
    let kept = string("new kept");
    FORBIDDEN.with_borrow_mut(|f| f.push(kept.clone()));
    open(&s, &kept, 4, (10.0, 10.0));
    assert_stand_in_row(&s, &kept, "a string stand-in");
    s.animator.finish_drop_with(|p| {
        FORBIDDEN.with_borrow_mut(|f| f.retain(|o| o != &kept));
        s.store.insert(p, &kept);
    });
    wait_for("landed", || {
        frames(&s.window, 1);
        s.animator.n_arrivals() == 0 && !s.animator.is_animating()
    });
    let row = s.animator.row_widget(&kept).expect("its row");
    assert_eq!(row.first_child().and_downcast::<gtk::Label>().map(|l| l.label().to_string()).as_deref(), Some("new kept"), "the app's row");
    assert_app_rows(&s, "the stand-in kept");
    assert_eq!(steps("setup"), steps("teardown"));

    // Cancelled: every stand-in row torn down, the app's rows back.
    let other = glib::Object::new::<glib::Object>();
    FORBIDDEN.with_borrow_mut(|f| f.push(other.clone()));
    let (x, y) = over(&s, &s.store.item(6).unwrap(), 0.5, 0.3);
    assert!(s.animator.begin_drop(&other, x, y, (10.0, 10.0)));
    frames(&s.window, 2);
    s.animator.cancel_drop();
    wait_for("closed", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    assert_app_rows(&s, "cancelled");
    assert_eq!(steps("setup"), steps("teardown"));
    let item = list_item_of(&s.store.item(6).unwrap()).unwrap();
    assert!(item.is_focusable() && item.is_selectable() && item.is_activatable(), "list items as they were");

    // `None`: the app's factory is the list view's again, and binds a stand-in as before.
    s.animator.set_stand_in_factory(None::<&gtk::ListItemFactory>);
    assert_eq!(s.list.property::<gtk::ListItemFactory>("factory"), app.clone().upcast::<gtk::ListItemFactory>());
    FORBIDDEN.with_borrow_mut(|f| f.clear());
    let plain = string("row plain");
    let (x, y) = over(&s, &s.store.item(3).unwrap(), 0.5, 0.3);
    assert!(s.animator.begin_drop(&plain, x, y, (10.0, 10.0)));
    frames(&s.window, 2);
    assert!(s.animator.row_widget(&plain).is_some_and(|r| r.first_child().is_some_and(|c| c.is::<gtk::Label>())), "the app's factory binds it");
    s.animator.cancel_drop();
    forget_strict(s);
}

/// A factory the app sets on the list view later is wrapped too; setting the stand-in
/// factory before the list works the same; a grid view.
fn stand_in_factory_grid_and_later() {
    let store = strings(120, "cell ");
    let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory()));
    grid.set_max_columns(3);
    grid.set_min_columns(3);
    let s = scene_with(grid.clone().upcast(), store);
    s.animator.set_stand_in_factory(Some(&gap_factory()));
    // The app's factory changes: the new one is wrapped.
    let app = strict_factory();
    grid.set_factory(Some(&app));
    frames(&s.window, 2);
    assert_ne!(grid.factory(), Some(app.clone().upcast()), "wrapped again");
    assert_app_rows(&s, "the app's new factory");
    let cell4 = s.store.item(4).unwrap();
    let stand_in = glib::Object::new::<glib::Object>();
    FORBIDDEN.with_borrow_mut(|f| f.push(stand_in.clone()));
    let (x, y) = held_over(&s, &cell4, 0.85, 0.5, (5.0, 20.0));
    assert!(s.animator.begin_drop(&stand_in, x, y, (5.0, 20.0)));
    assert_eq!(s.animator.drop_position(), Some(5));
    follow_glide(&s, &[s.store.item(5).unwrap()], Some(&stand_in), "a grid's gap");
    assert_stand_in_row(&s, &stand_in, "a grid");
    assert_app_rows(&s, "a grid");
    let item = string("cell new");
    drop_and_follow(&s, &item, &s.store.item(5).unwrap(), 5);
    assert_app_rows(&s, "a grid's drop");
    // Taken away from the animator: the list view has the app's factory back.
    s.animator.set_list(None::<&gtk::Widget>);
    assert_eq!(grid.factory(), Some(app.clone().upcast()));
    forget_strict(s);
}

/// Sections: a stand-in heading a section (its own with a section sorter, or the first
/// of the list) gets its header from the stand-in header factory, never the app's.
fn stand_in_header_factory() {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for word in ["apple", "avocado", "banana", "blueberry", "cherry", "date"] {
        store.append(&gtk::StringObject::new(word));
    }
    let expr = gtk::PropertyExpression::new(gtk::StringObject::static_type(), gtk::Expression::NONE, "string");
    let by_letter = gtk::CustomSorter::new(|a, b| text(a)[..1].cmp(&text(b)[..1]).into());
    let sorted = gtk::SortListModel::new(Some(store.clone()), Some(gtk::StringSorter::new(Some(expr))));
    sorted.set_section_sorter(Some(&by_letter));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(sorted))), Some(factory()));
    let headers = gtk::SignalListItemFactory::new();
    headers.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::new(None)));
    });
    let bound = track_headers(&headers);
    headers.connect_bind(|_, h| {
        let h = h.downcast_ref::<gtk::ListHeader>().unwrap();
        let item = h.item().unwrap();
        if FORBIDDEN.with_borrow(|f| f.contains(&item)) {
            wrong("the app's header bind got a stand-in".into());
        }
        match h.child().and_downcast::<gtk::Label>() {
            Some(label) => label.set_label(&text(&item)[..1]),
            None => wrong("header bind: not the app's widget".into()),
        }
    });
    list.set_header_factory(Some(&headers));
    // (Rows: the stand-in's row by the stand-in factory too.)
    let s = scene_with(list.clone().upcast(), store);
    s.animator.set_stand_in_factory(Some(&gap_factory()));
    let ours = gtk::SignalListItemFactory::new();
    ours.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::builder().name("new section").build()));
    });
    ours.connect_bind(|_, h| {
        let h = h.downcast_ref::<gtk::ListHeader>().unwrap();
        h.child().and_downcast::<gtk::Label>().unwrap().set_label(&format!("{} (new)", &text(&h.item().unwrap())[..1]));
    });
    s.animator.set_stand_in_header_factory(Some(&ours));
    assert_ne!(list.header_factory(), Some(headers.clone().upcast()));
    let header_label = |text: &str| -> bool {
        let mut row = list.first_child();
        while let Some(r) = row {
            if r.is_child_visible() && r.first_child().and_downcast::<gtk::Label>().is_some_and(|l| l.label() == text && l.widget_name() == "new section") {
                return true;
            }
            row = r.next_sibling();
        }
        false
    };
    let (x, y) = over(&s, &s.store.item(0).unwrap(), 0.5, 0.5);
    // Cancelled, and dropped with the app putting another item in, in another section
    // (nothing is added to the stand-in's section then).
    for (word, at, drop) in [("elderberry", 6, false), ("aardvark", 0, false), ("aardvark", 0, true)] {
        let what = format!("{word}, dropped {drop}");
        let stand_in = string(word);
        FORBIDDEN.with_borrow_mut(|f| f.push(stand_in.clone()));
        assert!(s.animator.begin_drop(&stand_in, x, y, (10.0, 10.0)));
        assert_eq!(s.animator.drop_position(), Some(at));
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating()
        });
        assert!(header_label(&format!("{} (new)", &word[..1])), "{what}: the stand-in header factory's header");
        assert_stand_in_row(&s, &stand_in, &what);
        assert_headers(&list, &bound, &format!("{what}, hovering"));
        if drop {
            s.animator.finish_drop_with(|_| s.store.append(&string("fig")));
        } else {
            s.animator.cancel_drop();
        }
        // (At once: the app's header back in place of the stand-in header factory's.)
        assert_headers(&list, &bound, &format!("{what}, as it leaves"));
        frames(&s.window, 1);
        assert!(!header_label("a (new)") && !header_label("e (new)"), "{what}: the app's headers are back");
        wait_for("closed", || {
            frames(&s.window, 1);
            !s.animator.is_animating()
        });
        assert_headers(&list, &bound, &what);
    }
    let wrongs: Vec<String> = WRONG.with_borrow_mut(std::mem::take);
    assert!(wrongs.is_empty(), "{wrongs:?}");
    assert!(!header_label("a (new)") && !header_label("e (new)"), "the app's headers are back");
    forget_strict(s);
}

/// A stand-in factory from a `.ui` file: a `GtkBuilderListItemFactory` template (whose
/// label follows the item, and which sets the list item's own settings) as the
/// animator's `stand-in-factory`.
fn stand_in_factory_from_ui() {
    // (The template's closure notes its list item; the builder's scope goes to the
    // factory and from it to the template.)
    let scope = gtk::BuilderRustScope::new();
    scope.add_callback("gap_label", |values| {
        let item = values[1].get::<gtk::ListItem>().ok()?;
        let shown = values[2].get::<Option<glib::Object>>().ok()??;
        LIST_ITEMS.with_borrow_mut(|v| v.push((shown.downgrade(), item.downgrade())));
        Some(text(&shown).to_value())
    });
    let builder = gtk::Builder::new();
    builder.set_scope(Some(&scope));
    builder
        .add_from_string(
            r#"<interface>
  <object class="SmthListAnimator" id="animator">
    <property name="stand-in-factory">
      <object class="GtkBuilderListItemFactory">
        <property name="bytes"><![CDATA[<?xml version="1.0" encoding="UTF-8"?>
<interface>
  <template class="GtkListItem">
    <property name="selectable">true</property>
    <property name="accessible-label">the gap</property>
    <property name="child">
      <object class="GtkLabel">
        <property name="name">gap</property>
        <property name="height-request">40</property>
        <binding name="label">
          <closure type="gchararray" function="gap_label">
            <constant>GtkListItem</constant>
            <lookup name="item">GtkListItem</lookup>
          </closure>
        </binding>
      </object>
    </property>
  </template>
</interface>]]></property>
      </object>
    </property>
  </object>
</interface>"#,
        )
        .unwrap();
    let animator: ListAnimator = builder.object("animator").unwrap();
    assert!(animator.stand_in_factory().is_some_and(|f| f.is::<gtk::BuilderListItemFactory>()));
    let store = strings(100, "row ");
    let app = strict_factory();
    let list = gtk::ListView::new(Some(gtk::SingleSelection::new(Some(store.clone()))), Some(app.clone()));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list));
    let layer = TransitionLayer::new();
    layer.set_child(Some(&animator));
    let window = gtk::Window::builder().child(&layer).default_width(360).default_height(480).build();
    window.present();
    wait_for("shown", || list.first_child().is_some() && list.height() > 0);
    frames(&window, 3);
    let s = Scene { window, layer, animator, list: list.upcast(), store };
    let stand_in = string("stand-in from ui");
    FORBIDDEN.with_borrow_mut(|f| f.push(stand_in.clone()));
    open(&s, &stand_in, 3, (10.0, 10.0));
    assert_stand_in_row(&s, &stand_in, "from a .ui template");
    let row = s.animator.row_widget(&stand_in).unwrap();
    assert_eq!(row.first_child().and_downcast::<gtk::Label>().unwrap().label(), "stand-in from ui", "the template's binding follows the item");
    let item = list_item_of(&stand_in).unwrap();
    assert!(!item.is_selectable(), "the gap's list item stays unselectable whatever the template says");
    // Scrolled far and back: the row widgets go between the template's and the app's.
    let vadj = s.list.property::<gtk::Adjustment>("vadjustment");
    for to in [2000.0, 0.0] {
        vadj.set_value(to);
        wait_for("settled", || {
            frames(&s.window, 1);
            !s.animator.is_animating()
        });
        assert_app_rows(&s, "a template's row recycled");
    }
    s.animator.cancel_drop();
    wait_for("closed", || {
        frames(&s.window, 1);
        !s.animator.is_animating()
    });
    assert_app_rows(&s, "closed");
    let mut row = s.list.first_child();
    while let Some(r) = row {
        if let Some(label) = r.first_child().and_downcast::<gtk::Label>()
            && let Some(item) = (0..s.store.n_items()).filter_map(|i| s.store.item(i)).find(|o| text(o) == label.label()).and_then(|o| list_item_of(&o))
        {
            assert!(item.is_selectable() && item.property::<Option<String>>("accessible-label").is_none_or(|l| l.is_empty()), "the app's list items have their settings back");
        }
        row = r.next_sibling();
    }
    forget_strict(s);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    let before = LOGGED.lock().unwrap().len();
    f();
    LOGGED.lock().unwrap().drain(before..).collect()
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the list drop tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
            return glib::LogWriterOutput::Handled;
        }
        glib::log_writer_default(level, fields)
    });
    if !gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        println!("animations are off: skipping the list drop tests");
        return;
    }
    type Test = (&'static str, fn());
    let tests: [Test; 17] = [
        ("gap_opens_follows_and_closes", gap_opens_follows_and_closes),
        ("drop_lands_in_the_gap", drop_lands_in_the_gap),
        ("drop_starts_at_the_pointer", drop_starts_at_the_pointer),
        ("drop_icon", drop_icon),
        ("grid_view", grid_view),
        ("sorted_and_filtered", sorted_and_filtered),
        ("drop_order_pointer", drop_order_pointer),
        ("sections", sections),
        ("drop_sections", drop_sections),
        ("model_changes_and_scrolling", model_changes_and_scrolling),
        ("several_items", several_items),
        ("reduced_motion_and_off", reduced_motion_and_off),
        ("accessible_positions_as_stock", accessible_positions_as_stock),
        ("stand_in_factory", stand_in_factory),
        ("stand_in_factory_grid_and_later", stand_in_factory_grid_and_later),
        ("stand_in_header_factory", stand_in_header_factory),
        ("stand_in_factory_from_ui", stand_in_factory_from_ui),
    ];
    // (One test by its name: `cargo test --test list_drop -- sections`.)
    let only = std::env::args().nth(1);
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        LOGGED.lock().unwrap().clear();
        test();
        // (The refused stand-in's critical is checked where it is asked for. Changing the
        // motion settings reloads the theme, which a theme the test session can't find
        // complains about: not ours.)
        let complaints: Vec<String> = LOGGED.lock().unwrap().drain(..).filter(|c| !c.contains("stand-in for a drop") && !c.contains("Theme parser error")).collect();
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
