//! Items flying into and out of a stock `GtkListView` / `GtkGridView` run by a
//! `ListAnimator`: between a list and a bound `AnimatedContainer` both ways, between two
//! lists, sent on mid-flight, to a row that isn't built or that scrolls away mid-flight,
//! the opt-outs (`accept-arrivals`, `Departure::forget`), `arrive_with` and a drop
//! (`Departure::expect`), reduced motion and animations off. Checked in every frame: the
//! flight is drawn once (by the layer, the row put aside, no picture left where it was),
//! never missing, and lands in its row's box. Needs a display (skipped without one) and
//! fails on any GTK warning or critical. Own `main` (`harness = false`).

use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, graphene, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, Departure, ListAnimator, ListLayout, Rect, TransitionLayer};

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

fn animations() -> bool {
    gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations())
}

fn strings(n: usize, prefix: &str) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for i in 0..n {
        store.append(&gtk::StringObject::new(&format!("{prefix}{i}")));
    }
    store
}

fn text(item: &glib::Object) -> String {
    item.downcast_ref::<gtk::StringObject>().unwrap().string().to_string()
}

/// A label per row, 40 px tall.
fn factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::Label::builder().height_request(40).build()));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let label = item.child().and_downcast::<gtk::Label>().unwrap();
        label.set_label(&text(&item.item().unwrap()));
    });
    factory
}

struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    /// The list on the left, its items.
    left: ListAnimator,
    left_items: gio::ListStore,
    /// A bound `AnimatedContainer` column in the middle.
    column: AnimatedContainer,
    cards: gio::ListStore,
    /// A grid view on the right.
    right: ListAnimator,
    right_items: gio::ListStore,
}

fn animated(list: &impl IsA<gtk::Widget>) -> ListAnimator {
    let scrolled = gtk::ScrolledWindow::builder().child(list).hscrollbar_policy(gtk::PolicyType::Never).hexpand(true).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(list));
    animator
}

fn scene() -> Scene {
    let left_items = strings(200, "left ");
    let left = animated(&gtk::ListView::new(Some(gtk::SingleSelection::new(Some(left_items.clone()))), Some(factory())));
    let cards = strings(4, "card ");
    let column = AnimatedContainer::new();
    column.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    column.bind_model(Some(&cards), |o| gtk::Label::builder().label(text(o)).height_request(60).build().upcast());
    let right_items = strings(300, "right ");
    let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(right_items.clone()))), Some(factory()));
    grid.set_max_columns(2);
    let right = animated(&grid);
    let row = gtk::Box::builder().spacing(60).homogeneous(true).build();
    row.append(&left);
    row.append(&gtk::ScrolledWindow::builder().child(&column).hexpand(true).build());
    row.append(&right);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(960).default_height(480).build();
    window.present();
    let lists = [left.list().unwrap(), right.list().unwrap()];
    wait_for("shown", || column.is_mapped() && lists.iter().all(|l| l.first_child().is_some() && l.height() > 0));
    frames(&window, 3);
    wait_for("idle", || !left.is_animating() && !right.is_animating() && !column.is_animating());
    Scene { window, layer, left, left_items, column, cards, right, right_items }
}

/// A box in `widget`'s coordinates, in the window.
fn in_window(widget: &gtk::Widget, r: Rect, window: &gtk::Window) -> Rect {
    let p = widget.compute_point(window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    Rect::new(p.x() as f64, p.y() as f64, r.w, r.h)
}

fn dist(a: Rect, b: Rect) -> f64 {
    ((a.x - b.x).powi(2) + (a.y - b.y).powi(2)).sqrt()
}

/// Where the row of `item` is drawn (moving or not), in the window.
fn row_in_window(a: &ListAnimator, item: &glib::Object, window: &gtk::Window) -> Option<Rect> {
    let (drawn, _) = a.row_rects(item)?;
    Some(in_window(&a.list().unwrap(), drawn, window))
}

fn arrival_in_window(a: &ListAnimator, item: &glib::Object, window: &gtk::Window) -> Option<(Rect, bool)> {
    let (r, to_row) = a.arrival_rect(item)?;
    Some((in_window(&a.list().unwrap(), r, window), to_row))
}

fn card_in_window(c: &AnimatedContainer, w: &gtk::Widget, window: &gtk::Window) -> Rect {
    in_window(c.upcast_ref(), c.drawn_placement(w).expect("a child").rect, window)
}

fn card_widget(c: &AnimatedContainer, name: &str) -> gtk::Widget {
    c.layout_children().into_iter().find(|w| w.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == name)).expect("the card")
}

/// Whether the list view draws `item`'s row at its place (not put aside for a flight).
fn row_in_place(a: &ListAnimator, item: &glib::Object) -> bool {
    let list = a.list().unwrap();
    a.row_widget(item).and_then(|w| w.compute_point(&list, &graphene::Point::new(0.0, 0.0))).is_some_and(|p| p.x() > -1000.0)
}

/// Follow `item` flying into `a` frame by frame until it lands: it starts near `from`,
/// is drawn once in every frame (the layer has the flight, the list view's row is put
/// aside), and ends in its row's box. Returns the number of frames.
fn follow_arrival(s: &Scene, a: &ListAnimator, item: &glib::Object, from: Rect) -> usize {
    let mut n = 0;
    let mut last: Option<Rect> = None;
    let first = arrival_in_window(a, item, &s.window).expect("flying in").0;
    assert!(dist(first, from) < 2.0, "starts where it left: {first:?}, left {from:?}");
    assert_eq!(s.layer.n_flights(), 1, "drawn by the layer from the first frame");
    loop {
        frames(&s.window, 1);
        n += 1;
        assert!(n < 200, "landed");
        match arrival_in_window(a, item, &s.window) {
            Some((r, to_row)) => {
                assert_eq!(s.layer.n_flights(), 1, "frame {n}: drawn by the layer");
                if to_row {
                    assert!(!row_in_place(a, item), "frame {n}: the row isn't also drawn at its place");
                }
                last = Some(r);
            }
            None => {
                // Landed: the row is drawn in its place, by the list view, and nothing in
                // flight.
                frames(&s.window, 1);
                assert_eq!(s.layer.n_flights(), 0, "landed: no flight left");
                assert!(row_in_place(a, item), "the row is back in its place");
                let row = row_in_window(a, item, &s.window).expect("its row");
                let last = last.expect("drawn in flight at least once");
                assert!(dist(last, row) < 2.0 && (last.w - row.w).abs() < 2.0 && (last.h - row.h).abs() < 2.0, "lands in its row's box: {last:?} → {row:?}");
                assert_eq!(a.row_widget(item).unwrap().opacity(), 1.0);
                return n;
            }
        }
    }
}

fn container_to_list(s: &Scene) {
    // A card from the column into the list at 2: it flies from the card to the new row;
    // the list's rows below make room, the column closes the gap; no picture is left in
    // the column.
    let card = s.cards.item(1).unwrap();
    let widget = card_widget(&s.column, &text(&card));
    let from = card_in_window(&s.column, &widget, &s.window);
    let below = s.left_items.item(2).unwrap();
    let below_before = row_in_window(&s.left, &below, &s.window).unwrap();
    s.cards.remove(1);
    s.left_items.insert(2, &card);
    assert_eq!(s.column.n_fading(), 0, "no picture left in the column");
    frames(&s.window, 1);
    assert_eq!(s.left.n_arrivals(), 1);
    let (r, to_row) = arrival_in_window(&s.left, &card, &s.window).unwrap();
    assert!(to_row, "its row is laid out");
    assert!(dist(r, from) < 60.0, "drawn near the card in the first frame: {r:?} vs {from:?}");
    // The row below glides down to make room (from where it was).
    let (drawn, base) = s.left.row_rects(&below).unwrap();
    assert!(base.y - drawn.y > 10.0, "the row below glides: {drawn:?} → {base:?}");
    let below_now = row_in_window(&s.left, &below, &s.window).unwrap();
    assert!((below_now.y - below_before.y).abs() < 30.0);
    // Outside the list's scrolled window: above both.
    let list_box = s.left.compute_bounds(&s.layer).unwrap();
    let flight = s.layer.flight_bounds()[0];
    assert!(flight.x() + flight.width() > list_box.x() + list_box.width() + 10.0, "drawn outside the list: {flight:?} vs {list_box:?}");
    follow_arrival(s, &s.left, &card, r);
    wait_for("settled", || !s.left.is_animating() && !s.column.is_animating());
}

fn list_to_container(s: &Scene) {
    // A list item into the column: the column's new widget flies from the row; the list
    // leaves no picture; its rows close the gap.
    let item = s.left_items.item(4).unwrap();
    let from = row_in_window(&s.left, &item, &s.window).unwrap();
    let below = s.left_items.item(5).unwrap();
    s.left_items.remove(4);
    s.cards.insert(0, &item);
    let widget = card_widget(&s.column, &text(&item));
    assert!(s.column.is_flying(&widget), "matched by the item");
    frames(&s.window, 1);
    assert_eq!(s.left.n_ghosts(), 0, "no picture left in the list");
    let at = card_in_window(&s.column, &widget, &s.window);
    assert!(dist(at, from) < 60.0, "starts at the row: {at:?} vs {from:?}");
    assert_eq!(s.layer.n_flights(), 1);
    let (drawn, base) = s.left.row_rects(&below).unwrap();
    assert!(drawn.y - base.y > 10.0, "the list closes the gap: {drawn:?} → {base:?}");
    wait_for("landed", || !s.column.is_flying(&widget) && !s.column.is_animating() && !s.left.is_animating());
    frames(&s.window, 2);
    assert_eq!(s.layer.n_flights(), 0);
}

fn list_to_container_shown_later(s: &Scene) {
    // Into the column while it is hidden, shown in the same turn: it flies from the row
    // when the column shows, and the list leaves no picture. Sent back before it lands,
    // it flies back from where it is drawn.
    let item = s.left_items.item(4).unwrap();
    let from = row_in_window(&s.left, &item, &s.window).unwrap();
    s.column.set_visible(false);
    s.left_items.remove(4);
    s.cards.insert(0, &item);
    s.column.set_visible(true);
    let widget = card_widget(&s.column, &text(&item));
    frames(&s.window, 1);
    assert!(s.column.is_flying(&widget), "flies when the column shows");
    assert_eq!(s.left.n_ghosts(), 0, "no picture left in the list");
    let at = card_in_window(&s.column, &widget, &s.window);
    assert!(dist(at, from) < 60.0, "starts at the row: {at:?} vs {from:?}");

    frames(&s.window, 2);
    let mid = card_in_window(&s.column, &widget, &s.window);
    let n = s.cards.find(&item).unwrap();
    s.cards.remove(n);
    s.left_items.insert(4, &item);
    assert_eq!(s.column.n_fading(), 0, "no picture left in the column");
    frames(&s.window, 1);
    let (r, _) = arrival_in_window(&s.left, &item, &s.window).expect("flies back");
    assert!(dist(r, mid) < 40.0, "from where it was drawn: {r:?} vs {mid:?}");
    follow_arrival(s, &s.left, &item, r);
    wait_for("settled", || !s.left.is_animating() && !s.column.is_animating());
}

fn list_to_list(s: &Scene) {
    // From the list into the grid: both glide, one flight, no picture left.
    let item = s.left_items.item(1).unwrap();
    let from = row_in_window(&s.left, &item, &s.window).unwrap();
    s.left_items.remove(1);
    s.right_items.insert(3, &item);
    frames(&s.window, 1);
    assert_eq!(s.left.n_ghosts(), 0, "no picture left in the list");
    let (r, to_row) = arrival_in_window(&s.right, &item, &s.window).expect("flying into the grid");
    assert!(to_row);
    assert!(dist(r, from) < 60.0, "starts at the row it left: {r:?} vs {from:?}");
    follow_arrival(s, &s.right, &item, r);
    // And back, with the column's widths: a grid cell into a list row.
    let from = row_in_window(&s.right, &item, &s.window).unwrap();
    let n = s.right_items.find(&item).unwrap();
    s.right_items.remove(n);
    s.left_items.insert(0, &item);
    frames(&s.window, 1);
    let (r, _) = arrival_in_window(&s.left, &item, &s.window).expect("flying back");
    assert!(dist(r, from) < 60.0);
    assert!(r.w < from.w * 1.5 + 1.0, "the box starts at the cell's size and grows: {r:?} vs {from:?}");
    follow_arrival(s, &s.left, &item, r);
    wait_for("settled", || !s.left.is_animating() && !s.right.is_animating());
}

fn sent_on_mid_flight(s: &Scene) {
    // Into the list, then on into the grid before it lands: it carries on from where it
    // is drawn, not from its row.
    let card = s.cards.item(0).unwrap();
    s.cards.remove(0);
    s.left_items.insert(1, &card);
    frames(&s.window, 4);
    let (mid, _) = arrival_in_window(&s.left, &card, &s.window).unwrap();
    s.left_items.remove(1);
    s.right_items.insert(0, &card);
    assert_eq!(s.left.n_arrivals(), 0, "it left the list's flight");
    frames(&s.window, 1);
    let (r, _) = arrival_in_window(&s.right, &card, &s.window).expect("flying on");
    assert!(dist(r, mid) < 40.0, "carries on from where it was drawn: {r:?} vs {mid:?}");
    assert_eq!(s.left.n_ghosts(), 0);
    follow_arrival(s, &s.right, &card, r);
    // And from the grid's flight into the column.
    let item = s.right_items.item(0).unwrap();
    s.right_items.remove(0);
    s.left_items.insert(0, &item);
    frames(&s.window, 4);
    let (mid, _) = arrival_in_window(&s.left, &item, &s.window).unwrap();
    s.left_items.remove(0);
    s.cards.insert(0, &item);
    let widget = card_widget(&s.column, &text(&item));
    assert!(s.column.is_flying(&widget));
    frames(&s.window, 1);
    let at = card_in_window(&s.column, &widget, &s.window);
    assert!(dist(at, mid) < 40.0, "carries on from where it was drawn: {at:?} vs {mid:?}");
    wait_for("settled", || !s.column.is_animating() && !s.left.is_animating() && !s.right.is_animating());
    frames(&s.window, 2);
}

fn off_screen_and_recycled(s: &Scene) {
    // Into a place far down the list: no row is built there. It flies to where the row
    // is, over the list's bottom edge, and is gone; scrolled there later, the row is
    // just there.
    let card = s.cards.item(0).unwrap();
    let widget = card_widget(&s.column, &text(&card));
    let from = card_in_window(&s.column, &widget, &s.window);
    s.cards.remove(0);
    s.left_items.insert(150, &card);
    frames(&s.window, 1);
    let (r, to_row) = arrival_in_window(&s.left, &card, &s.window).expect("flying to the edge");
    assert!(!to_row, "no row there");
    assert!(dist(r, from) < 60.0);
    let list = s.left.list().unwrap();
    let bottom = in_window(&list, Rect::new(0.0, list.height() as f64, 1.0, 1.0), &s.window).y;
    let mut last = r;
    while let Some((r, to_row)) = arrival_in_window(&s.left, &card, &s.window) {
        assert!(!to_row);
        assert_eq!(s.layer.n_flights(), 1, "drawn (its picture) by the layer");
        last = r;
        frames(&s.window, 1);
    }
    assert!((last.y - bottom).abs() < 3.0, "ends just below the list's edge: {last:?}, edge at {bottom}");
    frames(&s.window, 1);
    assert_eq!(s.layer.n_flights(), 0);
    let lv = list.downcast_ref::<gtk::ListView>().unwrap();
    lv.scroll_to(150, gtk::ListScrollFlags::NONE, None);
    wait_for("its row", || s.left.row_widget(&card).is_some_and(|w| w.is_mapped()));
    frames(&s.window, 2);
    assert!(row_in_place(&s.left, &card) && s.left.n_arrivals() == 0);
    lv.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    frames(&s.window, 3);

    // Into a row that scrolls away mid-flight (its widget is recycled): it heads over
    // the edge to where the row went, drawn from its row's last drawing; the widget
    // showing another item now is drawn in place.
    let card = s.cards.item(0).unwrap();
    s.cards.remove(0);
    s.left_items.insert(3, &card);
    frames(&s.window, 3);
    assert!(arrival_in_window(&s.left, &card, &s.window).is_some_and(|(_, to_row)| to_row));
    let row = s.left.row_widget(&card).unwrap();
    lv.scroll_to(120, gtk::ListScrollFlags::NONE, None);
    frames(&s.window, 2);
    let (_, to_row) = arrival_in_window(&s.left, &card, &s.window).expect("still flying");
    assert!(!to_row, "its row went: heading for the edge");
    assert_eq!(s.layer.n_flights(), 1, "still drawn");
    // (Shown again: the list view hides rows well out of view and lays them out when it
    // shows them.)
    if row.is_child_visible()
        && let Some(item) = s.left_items.iter::<glib::Object>().flatten().find(|i| s.left.row_widget(i).as_ref() == Some(&row))
    {
        assert!(row_in_place(&s.left, &item), "the recycled widget shows another item, in place");
    }
    // Over the top edge: its row is above the view now.
    let mut last = None;
    while let Some((r, _)) = s.left.arrival_rect(&card) {
        assert_eq!(s.layer.n_flights(), 1, "drawn in every frame");
        last = Some(r);
        frames(&s.window, 1);
    }
    let last = last.expect("drawn");
    // (At the edge, not where the row now is, thousands of pixels further up.)
    assert!(last.y + last.h < 3.0 && last.y + last.h > -10.0, "ends just above the list's top edge: {last:?}");
    frames(&s.window, 1);
    assert_eq!(s.layer.n_flights(), 0);
    lv.scroll_to(0, gtk::ListScrollFlags::NONE, None);
    frames(&s.window, 3);
    wait_for("settled", || !s.left.is_animating() && !s.column.is_animating());
}

fn opt_outs_and_explicit(s: &Scene) {
    // `accept-arrivals` off: the card grows in as a new row and its picture fades out
    // in the column.
    s.left.set_accept_arrivals(false);
    let card = s.cards.item(0).unwrap();
    s.cards.remove(0);
    s.left_items.insert(1, &card);
    assert_eq!(s.column.n_fading(), 1, "the column keeps its picture");
    frames(&s.window, 1);
    assert_eq!(s.left.n_arrivals(), 0);
    assert!(s.left.row_widget(&card).unwrap().opacity() < 1.0, "grows in");
    wait_for("settled", || !s.left.is_animating() && s.column.n_fading() == 0);

    // An explicit departure still flies: `arrive_with`, with a new object for the same
    // thing (as relm4's TypedListView makes).
    let item = s.left_items.item(1).unwrap();
    let from = row_in_window(&s.left, &item, &s.window).unwrap();
    let departure = s.left.departure(&item).expect("its row is drawn");
    s.left_items.remove(1);
    let copy = gtk::StringObject::new(&text(&item));
    let took = s.right.arrive_with(departure, || s.right_items.insert(0, &copy));
    assert_eq!(took.as_ref(), Some(copy.upcast_ref()));
    frames(&s.window, 1);
    assert_eq!(s.left.n_ghosts(), 0, "the list's picture went with it");
    let (r, _) = arrival_in_window(&s.right, copy.upcast_ref(), &s.window).expect("flies");
    assert!(dist(r, from) < 60.0);
    follow_arrival(s, &s.right, copy.upcast_ref(), r);
    s.left.set_accept_arrivals(true);

    // `Departure::forget` opts one move out.
    let card = s.cards.item(0).unwrap();
    s.cards.remove(0);
    assert!(Departure::forget(&card));
    s.left_items.insert(1, &card);
    frames(&s.window, 1);
    assert_eq!(s.left.n_arrivals(), 0);
    assert_eq!(s.column.n_fading(), 1);
    wait_for("settled", || !s.left.is_animating() && s.column.n_fading() == 0);

    // A drop: the app knows where the dragged thing was let go (a box in the list's
    // coordinates) and expects the item there.
    let list = s.left.list().unwrap();
    let dropped = gtk::StringObject::new("dropped");
    let at = Rect::new(20.0, 200.0, 120.0, 40.0);
    Departure::from_bounds(&list, at, None).unwrap().expect(&dropped);
    s.left_items.insert(0, &dropped);
    frames(&s.window, 1);
    let (r, _) = arrival_in_window(&s.left, dropped.upcast_ref(), &s.window).expect("flies from the drop");
    assert!(dist(r, in_window(&list, at, &s.window)) < 30.0, "{r:?}");
    follow_arrival(s, &s.left, dropped.upcast_ref(), r);
    wait_for("settled", || !s.left.is_animating());
}

fn without_a_layer() {
    // No TransitionLayer: the flight is drawn by the animator, on top of the list; it
    // still lands and the row is never drawn twice.
    let items = strings(50, "row ");
    let animator = animated(&gtk::ListView::new(Some(gtk::NoSelection::new(Some(items.clone()))), Some(factory())));
    let cards = strings(3, "card ");
    let column = AnimatedContainer::new();
    column.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    column.bind_model(Some(&cards), |o| gtk::Label::builder().label(text(o)).height_request(60).build().upcast());
    let row = gtk::Box::builder().spacing(60).homogeneous(true).build();
    row.append(&animator);
    row.append(&column);
    let window = gtk::Window::builder().child(&row).default_width(700).default_height(400).build();
    window.present();
    let list = animator.list().unwrap();
    wait_for("shown", || list.first_child().is_some() && column.is_mapped());
    frames(&window, 3);
    let card = cards.item(2).unwrap();
    cards.remove(2);
    items.insert(1, &card);
    frames(&window, 1);
    assert_eq!(animator.n_arrivals(), 1);
    while animator.n_arrivals() > 0 {
        assert!(!row_in_place(&animator, &card));
        frames(&window, 1);
    }
    frames(&window, 1);
    assert!(row_in_place(&animator, &card));
    window.destroy();
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let s = scene();
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(&s.window, 3);
        // Into the list: nothing flies; the column's picture fades out where it was, the
        // row fades in at its place.
        let card = s.cards.item(0).unwrap();
        s.cards.remove(0);
        s.left_items.insert(1, &card);
        assert_eq!(s.column.n_fading(), 1, "reduced: the old place fades out");
        frames(&s.window, 1);
        assert_eq!(s.left.n_arrivals(), 0, "reduced: nothing flies");
        let row = s.left.row_widget(&card).unwrap();
        assert!(row.opacity() < 1.0 && row_in_place(&s.left, &card), "reduced: fades in at its place");
        wait_for("settled", || !s.left.is_animating() && s.column.n_fading() == 0);
        // Out of the list: the list's picture fades out, the card fades in.
        let item = s.left_items.item(1).unwrap();
        s.left_items.remove(1);
        s.cards.insert(0, &item);
        frames(&s.window, 1);
        // (The rows below that moved up crossfade too.)
        assert!(s.left.n_ghosts() >= 1, "reduced: the list's picture fades out");
        let widget = card_widget(&s.column, &text(&item));
        assert!(!s.column.is_flying(&widget));
        wait_for("settled", || !s.left.is_animating() && !s.column.is_animating() && s.left.n_ghosts() == 0);
        // From a plain widget (a captured departure with its picture): the picture fades
        // out where it was, above the list, while the row fades in.
        let host = s.layer.child().unwrap().downcast::<gtk::Box>().unwrap();
        let plain = gtk::Label::new(Some("plain"));
        host.append(&plain);
        wait_for("mapped", || plain.is_mapped());
        frames(&s.window, 2);
        let new = gtk::StringObject::new("plain");
        Departure::capture(&plain).unwrap().expect(&new);
        host.remove(&plain);
        s.left_items.insert(0, &new);
        frames(&s.window, 1);
        assert_eq!(s.layer.n_flights(), 1, "reduced: the picture fades out above the list");
        assert_eq!(s.left.n_arrivals(), 0);
        wait_for("settled", || !s.left.is_animating() && s.layer.n_flights() == 0);
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let card = s.cards.item(0).unwrap();
    s.cards.remove(0);
    s.left_items.insert(0, &card);
    assert_eq!(s.column.n_fading(), 0);
    frames(&s.window, 1);
    assert!(s.left.n_arrivals() == 0 && !s.left.is_animating() && row_in_place(&s.left, &card), "off: it is just there");
    let item = s.left_items.item(0).unwrap();
    s.left_items.remove(0);
    s.cards.insert(0, &item);
    frames(&s.window, 1);
    assert_eq!(s.left.n_ghosts(), 0);
    assert!(!s.column.is_animating(), "off: it is just there");
    settings.set_gtk_enable_animations(true);
    s.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the list move tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    if !animations() {
        println!("animations are off: skipping the list move tests");
        return;
    }
    type Test = (&'static str, fn(&Scene));
    let tests: [Test; 7] = [
        ("container_to_list", container_to_list),
        ("list_to_container", list_to_container),
        ("list_to_container_shown_later", list_to_container_shown_later),
        ("list_to_list", list_to_list),
        ("sent_on_mid_flight", sent_on_mid_flight),
        ("off_screen_and_recycled", off_screen_and_recycled),
        ("opt_outs_and_explicit", opt_outs_and_explicit),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(|| {
            let s = scene();
            test(&s);
            s.window.destroy();
        });
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    let complaints = gtk_complaints(without_a_layer);
    assert!(complaints.is_empty(), "without_a_layer: GTK complained: {complaints:?}");
    println!("test without_a_layer ... ok");
    // Changes the motion settings, which reloads the theme (a theme the test session
    // can't find complains then).
    let mut complaints = gtk_complaints(reduced_motion_and_off);
    complaints.retain(|c| !c.contains("Theme parser error"));
    assert!(complaints.is_empty(), "reduced_motion_and_off: GTK complained: {complaints:?}");
    println!("test reduced_motion_and_off ... ok");
}
