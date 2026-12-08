//! `ListAnimator` on real `GtkListView`s and `GtkGridView`s: rows glide after model
//! changes, new items grow in, removed ones leave pictures that fade, rows coming from out
//! of view slide in, the selection and sections pass through, scrolling keeps the offsets,
//! grid reflow, reduced motion. Needs a display (skipped without one) and fails on any GTK
//! warning or critical. Own `main` (`harness = false`): GTK runs on the main thread.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gio, glib, graphene, prelude::*};
use gtk_smth::{ListAnimator, ListAnimatorModel};

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn iterate(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
    }
}

/// Run until the next frame has been laid out.
fn next_frame(widget: &impl IsA<gtk::Widget>) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    widget.queue_draw();
    wait_for("a frame", || clock.frame_counter() > start + 1);
}

fn strings(n: usize, prefix: &str) -> Vec<glib::Object> {
    (0..n).map(|i| gtk::StringObject::new(&format!("{prefix}{i}")).upcast()).collect()
}

fn store_of(items: &[glib::Object]) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    store.extend_from_slice(items);
    store
}

/// A label per row, 40 px tall.
fn label_factory() -> gtk::SignalListItemFactory {
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let label = gtk::Label::builder().height_request(40).width_request(80).build();
        item.set_child(Some(&label));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let text = item.item().and_downcast::<gtk::StringObject>().unwrap().string();
        item.child().and_downcast::<gtk::Label>().unwrap().set_label(&text);
    });
    factory
}

struct Fixture {
    window: gtk::Window,
    animator: ListAnimator,
    list: gtk::Widget,
}

fn window_with(list: &impl IsA<gtk::Widget>, width: i32, height: i32) -> Fixture {
    let list = list.as_ref().clone();
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list));
    let window = gtk::Window::builder().child(&animator).default_width(width).default_height(height).build();
    window.present();
    wait_for("rows", || list.first_child().is_some() && list.height() > 0);
    iterate(50);
    assert!(!animator.is_animating(), "nothing animates when the window opens");
    Fixture { window, animator, list }
}

fn list_window(items: &[glib::Object]) -> (Fixture, gio::ListStore, gtk::MultiSelection) {
    let store = store_of(items);
    let selection = gtk::MultiSelection::new(Some(store.clone()));
    let list = gtk::ListView::new(Some(selection.clone()), Some(label_factory()));
    (window_with(&list, 300, 400), store, selection)
}

/// Where the row widget showing `item` is drawn: its content origin in list coordinates.
fn drawn_origin(f: &Fixture, item: &glib::Object) -> Option<(f64, f64)> {
    let widget = f.animator.row_widget(item)?;
    let p = widget.compute_point(&f.list, &graphene::Point::new(0.0, 0.0))?;
    Some((p.x() as f64, p.y() as f64))
}

fn settle(f: &Fixture) {
    wait_for("animations to settle", || !f.animator.is_animating() && f.animator.n_ghosts() == 0);
    iterate(30);
}

fn removal_and_insertion_animate() {
    let items = strings(200, "item ");
    let (f, store, _) = list_window(&items);
    assert!(f.list.property::<Option<gtk::SelectionModel>>("model").is_some_and(|m| m.is::<ListAnimatorModel>()), "the list shows the animator's model");
    let (_, base5) = f.animator.row_rects(&items[5]).expect("row 5 bound");
    let before5 = drawn_origin(&f, &items[5]).unwrap();

    // Remove item 2: rows below move up by one row, item 2 leaves a fading picture.
    store.remove(2);
    next_frame(&f.window);
    assert!(f.animator.is_animating());
    assert_eq!(f.animator.n_ghosts(), 1, "a picture of the removed row");
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    assert!((base.y - (base5.y - base5.h)).abs() < 0.5, "the list view put it one row up: {base:?} vs {base5:?}");
    assert!(drawn.y > base.y + 20.0, "still drawn near its old place: {drawn:?}");
    // The row widget really is drawn there.
    let origin = drawn_origin(&f, &items[5]).unwrap();
    assert!((origin.1 - before5.1).abs() < 20.0, "widget drawn at {origin:?}, was {before5:?}");
    settle(&f);
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    assert_eq!(drawn, base);
    let row = f.animator.row_widget(&items[5]).unwrap();
    assert_eq!(row.opacity(), 1.0);
    assert!((drawn_origin(&f, &items[5]).unwrap().1 - (before5.1 - base5.h)).abs() < 0.5);

    // Insert at 1: a new row grows in, the ones below move down.
    let new = gtk::StringObject::new("new");
    store.insert(1, &new);
    next_frame(&f.window);
    let row = f.animator.row_widget(&new).expect("new row bound");
    assert!(row.opacity() < 1.0, "fading in: {}", row.opacity());
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    assert!(drawn.y < base.y - 20.0, "item 5 starts above its new place");
    settle(&f);
    assert_eq!(row.opacity(), 1.0);
    f.window.destroy();
}

fn moves_keep_their_row() {
    let items = strings(100, "item ");
    let (f, store, selection) = list_window(&items);
    selection.select_item(3, true);
    // A GListStore move: remove and insert in one main loop turn.
    let item = items[3].clone();
    let start = drawn_origin(&f, &item).unwrap();
    store.remove(3);
    store.insert(7, &item);
    next_frame(&f.window);
    assert_eq!(f.animator.n_ghosts(), 0, "a move is not a removal");
    let (drawn, base) = f.animator.row_rects(&item).unwrap();
    assert!(base.y > drawn.y + 100.0, "moves down from where it was: {drawn:?} → {base:?}");
    let origin = drawn_origin(&f, &item).unwrap();
    assert!((origin.1 - start.1).abs() < 30.0);
    let row = f.animator.row_widget(&item).unwrap();
    assert_eq!(row.opacity(), 1.0, "a moved row doesn't fade");
    settle(&f);

    // A splice that reverses the first six (a sort): every one of them moves.
    let mut first: Vec<glib::Object> = (0..6).map(|i| store.item(i).unwrap()).collect();
    first.reverse();
    let top = first[5].clone();
    store.splice(0, 6, &first);
    next_frame(&f.window);
    let (drawn, base) = f.animator.row_rects(&top).unwrap();
    assert!(base.y > drawn.y + 150.0, "the first item moves to the sixth place: {drawn:?} → {base:?}");
    settle(&f);
    f.window.destroy();
}

fn selection_passes_through() {
    let items = strings(50, "item ");
    let (f, store, selection) = list_window(&items);
    let model = f.animator.animator_model().unwrap();
    assert_eq!(model.model().unwrap(), selection.clone().upcast::<gio::ListModel>());
    let changes = std::rc::Rc::new(std::cell::Cell::new(0));
    let c = changes.clone();
    model.connect_selection_changed(move |_, _, _| c.set(c.get() + 1));
    // Through the wrapper (as the list view does on a click)…
    assert!(model.select_item(4, false));
    assert!(selection.is_selected(4));
    // …and from the app.
    selection.select_item(6, false);
    assert!(model.is_selected(6) && model.is_selected(4));
    assert_eq!(changes.get(), 2, "selection-changed comes through");
    assert_eq!(model.selection().size(), 2);
    // The list view's row knows (`:selected`).
    next_frame(&f.window);
    assert!(f.animator.row_widget(&items[6]).unwrap().state_flags().contains(gtk::StateFlags::SELECTED));
    // Items and changes pass through.
    store.remove(0);
    assert_eq!(model.n_items(), 49);
    assert_eq!(model.item(0), Some(items[1].clone()));
    settle(&f);

    // Without the animator the list view gets its model back.
    f.animator.set_list(None::<&gtk::Widget>);
    assert_eq!(f.list.property::<gtk::SelectionModel>("model"), selection.upcast::<gtk::SelectionModel>());
    f.window.destroy();
}

fn arrivals_from_out_of_view() {
    let items = strings(200, "item ");
    let (f, store, _) = list_window(&items);
    // The view shows ten rows; GTK binds a few more past the edge.
    let height = f.list.height() as f64;
    // Move item 150 (far away) to the top: it slides in from below the view, not from
    // thousands of pixels away.
    let far = items[150].clone();
    store.remove(150);
    store.insert(0, &far);
    next_frame(&f.window);
    let (drawn, base) = f.animator.row_rects(&far).expect("bound now");
    // (A frame or two into its way: time starts with the frame that first shows it.)
    assert!(drawn.y >= height - 40.0 && drawn.y <= height + 1.0, "starts just below the view: {drawn:?} (view {height})");
    assert!(base.y < 1.0);
    settle(&f);

    // Replace every row in view (a shuffle): the new ones arrive from out of view.
    let mut all: Vec<glib::Object> = (0..store.n_items()).filter_map(|i| store.item(i)).collect();
    all.reverse();
    store.splice(0, store.n_items(), &all);
    next_frame(&f.window);
    let first = store.item(0).unwrap();
    let (drawn, base) = f.animator.row_rects(&first).expect("bound");
    assert!(drawn.y > base.y + 100.0, "comes in from below: {drawn:?} → {base:?}");
    assert!(f.animator.n_ghosts() > 5, "the rows that left: {}", f.animator.n_ghosts());
    settle(&f);

    // Move item 0 (on screen) far down: it slides out as a picture, no fade.
    let near = store.item(0).unwrap();
    store.remove(0);
    store.insert(180, &near);
    next_frame(&f.window);
    assert_eq!(f.animator.n_ghosts(), 1);
    settle(&f);
    f.window.destroy();
}

fn scrolling_keeps_the_offsets() {
    let items = strings(200, "item ");
    let (f, store, _) = list_window(&items);
    f.animator.set_time_scale(0.1);
    store.remove(0);
    next_frame(&f.window);
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    let offset = drawn.y - base.y;
    assert!(offset > 20.0);
    // Scroll while it moves: the list view lays its rows out again; the offsets stay.
    let adj = f.list.property::<gtk::Adjustment>("vadjustment");
    adj.set_value(adj.value() + 30.0);
    next_frame(&f.window);
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    assert!((drawn.y - base.y - offset).abs() < 10.0, "offset {offset} → {}", drawn.y - base.y);
    let origin = drawn_origin(&f, &items[5]).unwrap();
    let row = f.animator.row_widget(&items[5]).unwrap();
    #[allow(deprecated)]
    let inset = origin.1 - row.allocation().y() as f64;
    let _ = inset;
    assert!(origin.1 > base.y + 10.0, "the widget is drawn with the offset after scrolling: {origin:?} base {base:?}");
    f.animator.set_time_scale(1.0);
    settle(&f);
    f.window.destroy();
}

fn rows_created_mid_flight() {
    let items = strings(200, "item ");
    let (f, store, _) = list_window(&items);
    f.animator.set_time_scale(0.05);
    // Insert 5 rows after the third: everything below moves down by five rows. (At the
    // very top GTK would keep the first row where it is and put the new ones above.)
    for i in 0..5 {
        store.insert(3 + i, &gtk::StringObject::new(&format!("new {i}")));
    }
    next_frame(&f.window);
    assert!(f.animator.is_animating());
    // Scroll far down mid-flight: newly bound rows start mid-way too.
    let adj = f.list.property::<gtk::Adjustment>("vadjustment");
    adj.set_value(2000.0);
    iterate(100);
    let item = (40..120).map(|i| items[i].clone()).find(|it| f.animator.row_widget(it).is_some()).expect("rows near 2000 px");
    let (drawn, base) = f.animator.row_rects(&item).unwrap();
    assert!(drawn.y < base.y - 50.0, "a row bound mid-flight starts from where the change found it: {drawn:?} {base:?}");
    f.animator.set_time_scale(1.0);
    settle(&f);
    f.window.destroy();
}

fn filter_and_sort_models() {
    let items = strings(300, "");
    let store = store_of(&items);
    let filter = gtk::CustomFilter::new(|_| true);
    let filtered = gtk::FilterListModel::new(Some(store.clone()), Some(filter.clone()));
    let sorter = gtk::CustomSorter::new(|_, _| gtk::Ordering::Equal);
    let sorted = gtk::SortListModel::new(Some(filtered), Some(sorter.clone()));
    let selection = gtk::SingleSelection::new(Some(sorted));
    let list = gtk::ListView::new(Some(selection), Some(label_factory()));
    let f = window_with(&list, 300, 400);
    // Keep the even ones: odd rows fade out, even ones close up.
    filter.set_filter_func(|o| o.downcast_ref::<gtk::StringObject>().unwrap().string().parse::<u32>().unwrap() % 2 == 0);
    next_frame(&f.window);
    assert!(f.animator.n_ghosts() > 3, "pictures of the filtered rows: {}", f.animator.n_ghosts());
    let (drawn, base) = f.animator.row_rects(&items[6]).unwrap();
    assert!(drawn.y > base.y + 50.0);
    settle(&f);
    // Sort backwards: the first rows come from the far end.
    sorter.set_sort_func(|a, b| {
        let n = |o: &glib::Object| o.downcast_ref::<gtk::StringObject>().unwrap().string().parse::<u32>().unwrap();
        n(b).cmp(&n(a)).into()
    });
    next_frame(&f.window);
    assert!(f.animator.is_animating());
    settle(&f);
    f.window.destroy();
}

fn sections_and_headers() {
    let items = strings(120, "");
    let store = store_of(&items);
    let section = gtk::CustomSorter::new(|a, b| {
        let n = |o: &glib::Object| o.downcast_ref::<gtk::StringObject>().unwrap().string().parse::<u32>().unwrap() / 10;
        n(a).cmp(&n(b)).into()
    });
    let sorted = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
    sorted.set_section_sorter(Some(&section));
    let selection = gtk::NoSelection::new(Some(sorted));
    let list = gtk::ListView::new(Some(selection), Some(label_factory()));
    let headers = gtk::SignalListItemFactory::new();
    headers.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::new(Some("header"))));
    });
    list.set_header_factory(Some(&headers));
    let f = window_with(&list, 300, 400);
    let model = f.animator.animator_model().unwrap();
    assert_eq!(model.section(3), (0, 10), "sections pass through");
    store.remove(2);
    next_frame(&f.window);
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    assert!(drawn.y > base.y + 20.0);
    settle(&f);
    f.window.destroy();
}

/// Sections turned on while the list is shown, over rows in no particular order, then a
/// header factory. The animator answers the new factory by having the list view bind its
/// rows again; done from inside the factory's notification, that made the list view loop
/// forever. The rows are still known (and glide) afterwards.
fn header_factory_set_later() {
    // A fixed shuffle: neighbours are rarely in the same section of ten.
    let mut order: Vec<u32> = (0..500).collect();
    let mut seed = 7_u32;
    for i in (1..order.len()).rev() {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12345);
        order.swap(i, (seed >> 8) as usize % (i + 1));
    }
    let items: Vec<glib::Object> = order.iter().map(|i| gtk::StringObject::new(&i.to_string()).upcast()).collect();
    let store = store_of(&items);
    let sorted = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
    let list = gtk::ListView::new(Some(gtk::MultiSelection::new(Some(sorted.clone()))), Some(label_factory()));
    let f = window_with(&list, 300, 400);
    let section = gtk::CustomSorter::new(|a, b| {
        let n = |o: &glib::Object| o.downcast_ref::<gtk::StringObject>().unwrap().string().parse::<u32>().unwrap() / 10;
        n(a).cmp(&n(b)).into()
    });
    sorted.set_section_sorter(Some(&section));
    settle(&f);
    let headers = gtk::SignalListItemFactory::new();
    headers.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::new(Some("header"))));
    });
    // (A hang can't fail an assertion: a watchdog fails the test instead.)
    let returned = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let watched = returned.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(10));
        if !watched.load(std::sync::atomic::Ordering::SeqCst) {
            eprintln!("header_factory_set_later: set_header_factory did not return in 10 s");
            std::process::exit(1);
        }
    });
    list.set_header_factory(Some(&headers));
    returned.store(true, std::sync::atomic::Ordering::SeqCst);
    let model = f.animator.animator_model().unwrap();
    assert_eq!(model.section(3), (0, 10), "sorted into sections of ten");
    // The rows at the top are known to the animator and glide when one above them goes.
    list.downcast_ref::<gtk::ListView>().unwrap().scroll_to(0, gtk::ListScrollFlags::NONE, None);
    let fifth = model.item(5).unwrap();
    wait_for("row 5 known", || f.animator.row_rects(&fifth).is_some());
    settle(&f);
    store.remove(store.find(&model.item(2).unwrap()).unwrap());
    next_frame(&f.window);
    assert!(f.animator.is_animating(), "the rows below glide up");
    let (drawn, base) = f.animator.row_rects(&fifth).unwrap();
    assert!(drawn.y > base.y + 20.0, "row 5 still drawn near its old place: {drawn:?} vs {base:?}");
    settle(&f);
    f.window.destroy();
}

/// Headers bound before the animator watched the list are known to it as well: they
/// glide like the rows.
fn headers_bound_before() {
    let items = strings(120, "");
    let store = store_of(&items);
    let section = gtk::CustomSorter::new(|a, b| {
        let n = |o: &glib::Object| o.downcast_ref::<gtk::StringObject>().unwrap().string().parse::<u32>().unwrap() / 10;
        n(a).cmp(&n(b)).into()
    });
    let sorted = gtk::SortListModel::new(Some(store.clone()), None::<gtk::Sorter>);
    sorted.set_section_sorter(Some(&section));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(sorted))), Some(label_factory()));
    let headers = gtk::SignalListItemFactory::new();
    headers.connect_setup(|_, h| {
        h.downcast_ref::<gtk::ListHeader>().unwrap().set_child(Some(&gtk::Label::builder().label("header").height_request(30).build()));
    });
    list.set_header_factory(Some(&headers));
    let f = window_with(&list, 300, 800);
    // Watched again, with every row and header bound already.
    f.animator.set_list(None::<&gtk::Widget>);
    f.animator.set_list(Some(&list));
    iterate(50);
    // Where the header rows are drawn.
    let tops = || -> Vec<f64> {
        let mut found = Vec::new();
        let mut row = list.first_child();
        while let Some(r) = row {
            row = r.next_sibling();
            if r.is_child_visible() && r.first_child().and_downcast::<gtk::Label>().is_some_and(|l| l.label() == "header") {
                found.push(r.compute_point(&list, &graphene::Point::new(0.0, 0.0)).unwrap().y() as f64);
            }
        }
        found.sort_by(f64::total_cmp);
        found
    };
    let before = tops();
    // (The second section's header, below the first ten rows.)
    let second = *before.iter().find(|y| **y > 100.0).expect("a second header shown");
    f.animator.set_time_scale(0.1);
    store.remove(2);
    next_frame(&f.window);
    next_frame(&f.window);
    let after = tops();
    assert!(after.iter().any(|y| (y - second).abs() < 10.0), "the second header glides from where it was ({second}): {after:?}");
    f.animator.set_time_scale(1.0);
    settle(&f);
    f.window.destroy();
}

fn grid_view_moves_and_reflows() {
    let items = strings(300, "");
    let store = store_of(&items);
    let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(label_factory()));
    grid.set_max_columns(10);
    let f = window_with(&grid, 400, 400);
    let cols = |f: &Fixture| {
        let mut xs: Vec<i32> = (0..30).filter_map(|i| f.animator.row_rects(&items[i])).map(|(_, b)| b.x as i32).collect();
        xs.sort();
        xs.dedup();
        xs.len()
    };
    let before = cols(&f);
    assert!(before > 1, "a grid: {before} columns");
    // Remove the first: every cell moves one back, the first of a line to the end of the
    // line above.
    f.animator.set_time_scale(0.2);
    store.remove(0);
    next_frame(&f.window);
    let wrap = before; // item `before` was first on line 2, now last on line 1.
    let (drawn, base) = f.animator.row_rects(&items[wrap]).unwrap();
    assert!(drawn.x < base.x - 50.0 && drawn.y > base.y + 10.0, "wraps up a line: {drawn:?} → {base:?}");
    f.animator.set_time_scale(1.0);
    settle(&f);
    // Narrower: fewer columns; the cells move to their new places.
    f.window.set_default_size(200, 400);
    wait_for("fewer columns", || cols(&f) < before);
    assert!(f.animator.is_animating(), "a column change animates");
    settle(&f);
    f.window.destroy();
}

fn reduced_motion_crossfades() {
    let settings = gtk::Settings::default().unwrap();
    let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") else {
        println!("  (no gtk-interface-reduced-motion before GTK 4.20: skipped)");
        return;
    };
    let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
    let old = settings.property_value("gtk-interface-reduced-motion");
    let items = strings(100, "item ");
    let (f, store, _) = list_window(&items);
    settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
    // The settings change reloads the theme, which may resize the rows: let that pass.
    iterate(100);
    settle(&f);
    // Rows drawn below the one that goes.
    let rows = (3..100).filter(|&i| f.animator.row_rects(&items[i]).is_some()).count();
    store.remove(2);
    next_frame(&f.window);
    let (drawn, base) = f.animator.row_rects(&items[5]).unwrap();
    assert_eq!(drawn, base, "no movement at reduced motion");
    // The removed row fades out; every row that moved up crossfades: a picture of it
    // fades out where it was, the row fades in at its new place.
    let ghosts = f.animator.n_ghosts();
    assert_eq!(ghosts, 1 + rows, "the removed row and the {rows} below it");
    let row = f.animator.row_widget(&items[5]).unwrap();
    assert!(row.opacity() < 1.0, "the moved row fades in: {}", row.opacity());
    settle(&f);
    assert_eq!(f.animator.n_ghosts(), 0);
    assert_eq!(row.opacity(), 1.0);
    f.window.destroy();
    // A grid view that gets another column count from a resize alone switches at once:
    // no movement, no pictures (a model change still crossfades, above).
    let items = strings(300, "");
    let store = store_of(&items);
    let grid = gtk::GridView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(label_factory()));
    grid.set_max_columns(10);
    let g = window_with(&grid, 400, 400);
    let columns = |g: &Fixture| {
        let mut xs: Vec<i32> = (0..30).filter_map(|i| g.animator.row_rects(&items[i])).map(|(_, b)| b.x as i32).collect();
        xs.sort();
        xs.dedup();
        xs.len()
    };
    settle(&g);
    let before = columns(&g);
    g.window.set_default_size(200, 400);
    wait_for("fewer columns", || columns(&g) < before);
    assert!(!g.animator.is_animating(), "a resize alone doesn't animate at reduced motion");
    assert_eq!(g.animator.n_ghosts(), 0, "and leaves no pictures");
    let (drawn, base) = g.animator.row_rects(&items[before]).unwrap();
    assert_eq!(drawn, base);
    g.window.destroy();
    let (f, store, _) = list_window(&items);
    // Animations off: nothing.
    settings.set_property_from_value("gtk-interface-reduced-motion", &old);
    settings.set_gtk_enable_animations(false);
    store.remove(2);
    next_frame(&f.window);
    assert_eq!(f.animator.n_ghosts(), 0);
    assert!(!f.animator.is_animating());
    settings.set_gtk_enable_animations(true);
    f.window.destroy();
}

fn focus_follows_a_moved_row() {
    let items = strings(100, "item ");
    let (f, store, _) = list_window(&items);
    let row = f.animator.row_widget(&items[2]).unwrap();
    assert!(row.grab_focus(), "rows take focus");
    let before = f.animator.row_rects(&items[2]).map(|(r, _)| (r.x, r.y)).unwrap();
    // A move in one change (a splice): GTK keeps the row widget, so focus stays on it.
    let mut first: Vec<glib::Object> = (0..6).map(|i| store.item(i).unwrap()).collect();
    first.swap(2, 5);
    store.splice(0, 6, &first);
    next_frame(&f.window);
    let focused = gtk::prelude::GtkWindowExt::focus(&f.window).expect("something has focus");
    let now = f.animator.row_widget(&items[2]).unwrap();
    assert!(focused == now || focused.is_ancestor(&now), "focus stays on the moved item's row");
    // GTK keeps the focused item where it is on screen and scrolls the rest by the
    // distance it moved: the focused row stays, the others glide past it.
    let (drawn, base) = f.animator.row_rects(&items[2]).unwrap();
    assert!((drawn.y - base.y).abs() < 0.5 && (base.y - before.1).abs() < 0.5, "the focused row stays put: {drawn:?} {base:?}");
    let (drawn, base) = f.animator.row_rects(&items[3]).unwrap();
    assert!(drawn.y > base.y + 50.0, "a row the view scrolled away glides: {drawn:?} → {base:?}");
    // Keyboard navigation goes by the list view's order, not by where rows are drawn.
    settle(&f);
    f.window.destroy();
}

/// The same moves on a stock list view, to see what GTK itself says.
fn stock_reference() {
    let items = strings(200, "item ");
    let store = store_of(&items);
    let list = gtk::ListView::new(Some(gtk::MultiSelection::new(Some(store.clone()))), Some(label_factory()));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).build();
    let window = gtk::Window::builder().child(&scrolled).default_width(300).default_height(400).build();
    window.present();
    wait_for("rows", || list.first_child().is_some() && list.height() > 0);
    iterate(50);
    let far = items[150].clone();
    store.remove(150);
    store.insert(0, &far);
    iterate(50);
    let mut all: Vec<glib::Object> = (0..store.n_items()).filter_map(|i| store.item(i)).collect();
    all.reverse();
    store.splice(0, store.n_items(), &all);
    iterate(50);
    window.destroy();
}

/// A list window with a drawing area as its title bar that sleeps once in its next draw
/// when armed: a slow frame in the list's window.
fn list_window_with_slow_frame(items: &[glib::Object]) -> (Fixture, gio::ListStore, gtk::DrawingArea, Rc<Cell<u64>>) {
    let store = store_of(items);
    let list = gtk::ListView::new(Some(gtk::MultiSelection::new(Some(store.clone()))), Some(label_factory()));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list));
    let area = gtk::DrawingArea::builder().height_request(10).build();
    let armed = Rc::new(Cell::new(0_u64));
    let a = armed.clone();
    area.set_draw_func(move |_, _, _, _| {
        let ms = a.replace(0);
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    });
    let window = gtk::Window::builder().child(&animator).titlebar(&area).default_width(300).default_height(400).build();
    window.present();
    let list = list.upcast::<gtk::Widget>();
    wait_for("rows", || list.first_child().is_some() && list.height() > 0);
    iterate(50);
    (Fixture { window, animator, list }, store, area, armed)
}

fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn slow_frame_does_not_jump() {
    let items = strings(100, "item ");
    let (f, store, area, armed) = list_window_with_slow_frame(&items);
    for guard in [true, false] {
        gtk_smth::__private::set_frame_pacing_guard(guard);
        store.remove(0);
        wait_for("moving", || f.animator.is_animating());
        frames(&f.window, 3);
        // Another change mid-flight, in a frame that takes 300 ms.
        let before = f.animator.animation_time();
        store.remove(0);
        armed.set(300);
        area.queue_draw();
        frames(&f.window, 3);
        let elapsed = f.animator.animation_time() - before;
        if guard {
            assert!(elapsed < 0.1, "three frames, not the slow one: {elapsed}");
        } else {
            assert!(elapsed > 0.28, "without the guard: {elapsed}");
        }
        settle(&f);
    }
    gtk_smth::__private::set_frame_pacing_guard(true);
    f.window.destroy();
}

fn timed_curve() {
    use gtk_smth::motion::EasingPreset;
    use gtk_smth::timed::{Easing, TimedParams};
    let items = strings(100, "item ");
    let (f, store, _) = list_window(&items);
    let linear = TimedParams::new(0.4, Easing::LINEAR);
    f.animator.set_timed(Some(linear));
    assert_eq!(f.animator.timed(), Some(linear));
    assert_eq!(f.animator.property::<u32>("timed-duration"), 400);
    assert_eq!(f.animator.property::<EasingPreset>("timed-easing"), EasingPreset::Linear);
    f.animator.set_property("timed-easing", EasingPreset::Emphasized);
    assert_eq!(f.animator.timed().unwrap().easing(), Easing::EMPHASIZED);
    f.animator.set_timed(Some(linear));
    let (_, base_before) = f.animator.row_rects(&items[5]).unwrap();
    store.remove(2);
    let samples = Rc::new(RefCell::new(Vec::new()));
    let start = f.animator.animation_time();
    wait_for("settling", || {
        if let Some((drawn, base)) = f.animator.row_rects(&items[5]) {
            samples.borrow_mut().push((f.animator.animation_time() - start, drawn.y, base.y));
        }
        !f.animator.is_animating() && f.animator.animation_time() > start
    });
    let mut checked = 0;
    for (t, drawn, base) in samples.borrow().iter().copied() {
        if t > 0.0 && t < 0.4 {
            // From its old place to its new one, linearly over 0.4 s.
            let expected = base_before.y + (base - base_before.y) * t / 0.4;
            assert!((drawn - expected).abs() < 1.5, "at {t:.3}: {drawn:.1}, linear gives {expected:.1}");
            checked += 1;
        }
        // (A frame after the end, late on a busy machine, is later than 0.42 s: at rest.)
        assert!(t <= 0.42 || (drawn - base).abs() < 0.5, "still moving at {t}: {drawn:.1}, at rest {base:.1}");
    }
    assert!(checked >= 5, "{checked} frames checked");
    f.animator.set_timed(None);
    assert_eq!(f.animator.timed(), None);
    f.window.destroy();
}

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

/// How many handlers `adj`'s `value-changed` has.
fn value_changed_handlers(adj: &gtk::Adjustment) -> u32 {
    use glib::translate::{IntoGlib, ToGlibPtr};
    let id = glib::subclass::signal::SignalId::lookup("value-changed", gtk::Adjustment::static_type()).unwrap();
    let instance: *mut glib::gobject_ffi::GObject = adj.upcast_ref::<glib::Object>().to_glib_none().0;
    // SAFETY: the adjustment is alive; every handler blocked is unblocked again.
    unsafe {
        let n = glib::gobject_ffi::g_signal_handlers_block_matched(instance, glib::gobject_ffi::G_SIGNAL_MATCH_ID, id.into_glib(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        glib::gobject_ffi::g_signal_handlers_unblock_matched(instance, glib::gobject_ffi::G_SIGNAL_MATCH_ID, id.into_glib(), 0, std::ptr::null_mut(), std::ptr::null_mut(), std::ptr::null_mut());
        n
    }
}

/// The animator's scroll handlers go with the list, the list's adjustment and the
/// animator, and another animator on the same list gets its own.
fn adjustment_handlers_go_with_the_list() {
    let store = store_of(&strings(20, "item "));
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store))), Some(label_factory()));
    let adj = gtk::Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0);
    list.set_vadjustment(Some(&adj));
    let own = value_changed_handlers(&adj);
    let first = ListAnimator::new();
    first.set_list(Some(&list));
    assert_eq!(value_changed_handlers(&adj), own + 1, "the animator watches the scrolling");
    first.set_list(None::<&gtk::Widget>);
    assert_eq!(value_changed_handlers(&adj), own, "and stops when the list is taken away");
    let second = ListAnimator::new();
    second.set_list(Some(&list));
    assert_eq!(value_changed_handlers(&adj), own + 1, "another animator on the same list watches it");
    // A new adjustment: the old one is left alone.
    let other = gtk::Adjustment::new(0.0, 0.0, 100.0, 1.0, 10.0, 10.0);
    list.set_vadjustment(Some(&other));
    let other_own = value_changed_handlers(&other) - 1;
    assert_eq!(value_changed_handlers(&adj), 0, "nothing left on the old adjustment");
    drop(second);
    drop(first);
    assert_eq!(value_changed_handlers(&other), other_own, "nothing left after the animator is gone");
}

/// A `<child>` in a `.ui` file is the animator's child, as with `set_child`.
fn from_a_ui_file() {
    gtk_smth::init();
    let builder = gtk::Builder::from_string(
        r#"<interface>
  <object class="SmthListAnimator" id="animator">
    <child>
      <object class="GtkScrolledWindow" id="scroll">
        <child>
          <object class="GtkListView" id="list"/>
        </child>
      </object>
    </child>
    <property name="list">list</property>
  </object>
</interface>"#,
    );
    let animator: ListAnimator = builder.object("animator").unwrap();
    let scroll: gtk::Widget = builder.object("scroll").unwrap();
    assert_eq!(animator.child().as_ref(), Some(&scroll), "the child is the animator's");
    assert_eq!(scroll.parent().as_ref(), Some(animator.upcast_ref::<gtk::Widget>()));
    // Replaced and taken away as any child.
    animator.set_child(None::<&gtk::Widget>);
    assert!(scroll.parent().is_none(), "unparented when replaced");
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the list animator tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let tests: &[(&str, fn())] = &[
        ("stock_reference", stock_reference),
        ("removal_and_insertion_animate", removal_and_insertion_animate),
        ("moves_keep_their_row", moves_keep_their_row),
        ("selection_passes_through", selection_passes_through),
        ("arrivals_from_out_of_view", arrivals_from_out_of_view),
        ("scrolling_keeps_the_offsets", scrolling_keeps_the_offsets),
        ("rows_created_mid_flight", rows_created_mid_flight),
        ("filter_and_sort_models", filter_and_sort_models),
        ("sections_and_headers", sections_and_headers),
        ("grid_view_moves_and_reflows", grid_view_moves_and_reflows),
        ("focus_follows_a_moved_row", focus_follows_a_moved_row),
        ("reduced_motion_crossfades", reduced_motion_crossfades),
        ("slow_frame_does_not_jump", slow_frame_does_not_jump),
        ("timed_curve", timed_curve),
        ("from_a_ui_file", from_a_ui_file),
        ("adjustment_handlers_go_with_the_list", adjustment_handlers_go_with_the_list),
        ("headers_bound_before", headers_bound_before),
        ("header_factory_set_later", header_factory_set_later),
    ];
    let only = std::env::args().nth(1);
    for (name, test) in tests {
        if only.as_deref().is_some_and(|o| !name.contains(o)) {
            continue;
        }
        let before = LOGGED.lock().unwrap().len();
        test();
        let mut complaints: Vec<String> = LOGGED.lock().unwrap()[before..].to_vec();
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "{name}: complaints: {complaints:?}");
        println!("test {name} ... ok");
    }
}
