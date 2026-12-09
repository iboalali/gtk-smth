//! `ListAnimator` on relm4's `TypedListView`: the animator wraps the typed view's list view
//! model, and relm4's own operations (insert, remove, filters, which swap the selection
//! model's model) animate; a row moved from one `TypedListView` to another (and into a
//! `TypedGridView`) flies there (relm4 wraps the value anew, so the departure is handed
//! over with `departure` and `arrive_with`), and a drop opens a gap in one (`begin_drop`
//! with a stand-in relm4's factory can bind, or any object with a stand-in factory of
//! the animator's own) that the dropped value flies into. Own
//! `main` (`harness = false`); skipped without a display; fails on any GTK warning or
//! critical.

use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use gtk_smth::{ListAnimator, ListAnimatorModel, TransitionLayer};
use relm4::typed_view::grid::{RelmGridItem, TypedGridView};
use relm4::typed_view::list::{RelmListItem, TypedListView};

#[derive(Debug)]
struct Row(u32);

impl RelmListItem for Row {
    type Root = gtk::Box;
    type Widgets = gtk::Label;

    fn setup(_: &gtk::ListItem) -> (gtk::Box, gtk::Label) {
        let row = gtk::Box::builder().height_request(40).build();
        let label = gtk::Label::new(None);
        row.append(&label);
        (row, label)
    }

    fn bind(&mut self, label: &mut gtk::Label, _: &mut gtk::Box) {
        label.set_label(&format!("Row {}", self.0));
    }
}

impl RelmGridItem for Row {
    type Root = gtk::Box;
    type Widgets = gtk::Label;

    fn setup(_: &gtk::ListItem) -> (gtk::Box, gtk::Label) {
        let cell = gtk::Box::builder().height_request(40).width_request(100).build();
        let label = gtk::Label::new(None);
        cell.append(&label);
        (cell, label)
    }

    fn bind(&mut self, label: &mut gtk::Label, _: &mut gtk::Box) {
        label.set_label(&format!("Cell {}", self.0));
    }
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn next_frame(widget: &impl IsA<gtk::Widget>) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("a frame", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() > start + 1
    });
}

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

fn typed_list_view_animates() {
    let mut typed: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    typed.extend_from_iter((0..300).map(Row));
    let scrolled = gtk::ScrolledWindow::builder().child(&typed.view).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&typed.view));
    let window = gtk::Window::builder().child(&animator).default_width(300).default_height(400).build();
    window.present();
    wait_for("rows", || typed.view.first_child().is_some() && typed.view.height() > 0);
    wait_for("idle", || !animator.is_animating());
    let model = animator.animator_model().unwrap();
    assert!(typed.view.model().is_some_and(|m| m.is::<ListAnimatorModel>()));
    assert_eq!(model.model().unwrap(), typed.selection_model.clone().upcast::<gio::ListModel>());

    // relm4's remove: a picture fades, the rows below move up.
    let fifth = model.item(5).unwrap();
    typed.remove(2);
    next_frame(&window);
    assert_eq!(animator.n_ghosts(), 1);
    let (drawn, base) = animator.row_rects(&fifth).unwrap();
    assert!(drawn.y > base.y + 20.0, "{drawn:?} → {base:?}");
    wait_for("settled", || !animator.is_animating() && animator.n_ghosts() == 0);

    // relm4's insert: grows in.
    typed.insert(1, Row(1000));
    next_frame(&window);
    let new = model.item(1).unwrap();
    assert!(animator.row_widget(&new).unwrap().opacity() < 1.0);
    wait_for("settled", || !animator.is_animating() && animator.n_ghosts() == 0);

    // A filter: relm4 gives the selection model a new model; the wrapper stays and the
    // filtered rows fade.
    typed.add_filter(|r| r.0 % 2 == 0);
    next_frame(&window);
    assert!(typed.view.model().is_some_and(|m| m.is::<ListAnimatorModel>()), "the wrapper survives the new model");
    assert!(animator.n_ghosts() > 3, "odd rows fade: {}", animator.n_ghosts());
    wait_for("settled", || !animator.is_animating() && animator.n_ghosts() == 0);

    // The selection is relm4's.
    typed.selection_model.set_selected(3);
    assert!(model.is_selected(3));
    window.destroy();
}

fn animated(view: &impl IsA<gtk::Widget>) -> ListAnimator {
    let scrolled = gtk::ScrolledWindow::builder().child(view).hexpand(true).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(view));
    animator
}

/// A row from one `TypedListView` to another and on into a `TypedGridView`: it flies,
/// drawn by the layer, and the list it left keeps no picture of it.
fn moves_between_typed_views() {
    let mut left: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    left.extend_from_iter((0..50).map(Row));
    let mut right: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    right.extend_from_iter((100..150).map(Row));
    let mut grid: TypedGridView<Row, gtk::NoSelection> = TypedGridView::new();
    grid.extend_from_iter((200..260).map(Row));
    let (a, b, c) = (animated(&left.view), animated(&right.view), animated(&grid.view));
    let row = gtk::Box::builder().spacing(80).homogeneous(true).build();
    row.append(&a);
    row.append(&b);
    row.append(&c);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(900).default_height(400).build();
    window.present();
    wait_for("rows", || [&left.view.clone().upcast::<gtk::Widget>(), &right.view.clone().upcast(), &grid.view.clone().upcast()].iter().all(|v| v.first_child().is_some() && v.height() > 0));
    next_frame(&window);
    wait_for("idle", || !a.is_animating() && !b.is_animating() && !c.is_animating());

    // relm4 makes a new object for the value: the departure is the left animator's.
    let item = a.animator_model().unwrap().item(3).unwrap();
    let from = a.row_rects(&item).unwrap().0;
    let departure = a.departure(&item).expect("its row is drawn");
    left.remove(3);
    let took = b.arrive_with(departure, || right.insert(1, Row(3)));
    let new = took.expect("the new object took it");
    next_frame(&window);
    assert_eq!(a.n_ghosts(), 0, "no picture left in the list it left");
    let (r, to_row) = b.arrival_rect(&new).expect("flying in");
    assert!(to_row);
    let (p, q) = (left.view.compute_point(&window, &gtk::graphene::Point::new(from.x as f32, from.y as f32)).unwrap(), right.view.compute_point(&window, &gtk::graphene::Point::new(r.x as f32, r.y as f32)).unwrap());
    assert!((p.x() - q.x()).abs() < 60.0 && (p.y() - q.y()).abs() < 60.0, "starts at the row it left: {p:?} vs {q:?}");
    assert_eq!(layer.n_flights(), 1);
    wait_for("landed", || b.n_arrivals() == 0 && !a.is_animating() && !b.is_animating());
    next_frame(&window);
    assert_eq!(layer.n_flights(), 0);

    // On into the grid.
    let departure = b.departure(&new).expect("its row is drawn");
    right.remove(1);
    let new = c.arrive_with(departure, || grid.insert(0, Row(3))).expect("taken");
    next_frame(&window);
    assert_eq!(b.n_ghosts(), 0);
    assert!(c.arrival_rect(&new).is_some_and(|(_, to_row)| to_row), "into the grid's cell");
    wait_for("landed", || c.n_arrivals() == 0 && !b.is_animating() && !c.is_animating());
    window.destroy();
}

/// A drop over a `TypedListView` (and a `TypedGridView`): the gap's stand-in is a
/// `glib::BoxedAnyObject` like relm4's own items, so relm4's factory binds it; the typed
/// view's store never holds it; the value relm4 wraps anew on the drop flies into the gap;
/// a filter of the typed view that refuses the value opens no gap.
fn drop_into_typed_views() {
    let mut typed: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    typed.extend_from_iter((0..50).map(Row));
    let mut grid: TypedGridView<Row, gtk::NoSelection> = TypedGridView::new();
    grid.extend_from_iter((200..260).map(Row));
    let (a, c) = (animated(&typed.view), animated(&grid.view));
    let row = gtk::Box::builder().spacing(40).homogeneous(true).build();
    row.append(&a);
    row.append(&c);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(700).default_height(400).build();
    window.present();
    wait_for("rows", || typed.view.first_child().is_some() && grid.view.first_child().is_some() && typed.view.height() > 0);
    next_frame(&window);
    wait_for("idle", || !a.is_animating() && !c.is_animating());

    // Over the upper half of the fourth row.
    let fourth = a.animator_model().unwrap().item(3).unwrap();
    let (_, base) = a.row_rects(&fourth).unwrap();
    let held = |x: f64, y: f64| {
        let p = typed.view.compute_point(&a, &gtk::graphene::Point::new(x as f32, y as f32)).unwrap();
        (p.x() as f64, p.y() as f64)
    };
    let (x, y) = held(base.x + 20.0, base.y + 4.0);
    let stand_in = glib::BoxedAnyObject::new(Row(999));
    assert!(a.begin_drop(&stand_in, x, y, (20.0, base.h * 0.75)));
    assert_eq!(a.drop_position(), Some(3));
    assert_eq!(typed.len(), 50, "relm4's store doesn't hold the stand-in");
    wait_for("opened", || {
        next_frame(&window);
        !a.is_animating()
    });
    let gap = a.row_widget(&stand_in).expect("the gap's row");
    assert_eq!(gap.opacity(), 0.0, "the gap is drawn empty");
    let gap_box = a.row_rects(&stand_in).unwrap().1;
    let took = a.finish_drop_with(|position| typed.insert(position, Row(999))).expect("relm4's new item takes the gap");
    assert_eq!(typed.len(), 51);
    assert_eq!(typed.get(3).map(|r| r.borrow().0), Some(999));
    next_frame(&window);
    assert!(a.arrival_rect(&took).is_some_and(|(_, to_row)| to_row), "it flies into its row");
    assert_eq!(layer.n_flights(), 1);
    wait_for("landed", || a.n_arrivals() == 0 && !a.is_animating());
    let landed = a.row_rects(&took).unwrap().1;
    assert!((landed.y - gap_box.y).abs() < 1.0, "in the gap: {landed:?} vs {gap_box:?}");

    // A filter that refuses the value: nowhere to open a gap.
    typed.add_filter(|r: &Row| r.0 < 500);
    typed.set_filter_status(0, true);
    wait_for("filtered", || {
        next_frame(&window);
        !a.is_animating()
    });
    let refused = glib::BoxedAnyObject::new(Row(777));
    assert!(a.begin_drop(&refused, x, y, (20.0, 10.0)));
    assert_eq!(a.drop_position(), None, "the filter keeps it out");
    a.cancel_drop();

    // A grid view: the cell's near half.
    let cell = c.animator_model().unwrap().item(1).unwrap();
    let (_, b) = c.row_rects(&cell).unwrap();
    let p = grid.view.compute_point(&c, &gtk::graphene::Point::new((b.x + 4.0) as f32, (b.y + b.h / 2.0) as f32)).unwrap();
    let stand_in = glib::BoxedAnyObject::new(Row(998));
    assert!(c.begin_drop(&stand_in, p.x() as f64, p.y() as f64, (b.w / 2.0, b.h / 2.0)));
    assert_eq!(c.drop_position(), Some(1));
    wait_for("opened", || {
        next_frame(&window);
        !c.is_animating()
    });
    c.cancel_drop();
    wait_for("closed", || {
        next_frame(&window);
        !c.is_animating()
    });
    assert_eq!(grid.len(), 60);
    window.destroy();
}

/// A stand-in factory of the animator's own (`set_stand_in_factory`): the stand-in is a
/// plain object relm4's factory couldn't bind (its `bind` takes every item for a
/// `glib::BoxedAnyObject` of its type and would panic), in a `TypedListView` and a
/// `TypedGridView`; the gap is the stand-in factory's row, kept empty, and the value
/// relm4 wraps on the drop flies into it.
fn stand_in_factory_on_typed_views() {
    let mut typed: TypedListView<Row, gtk::SingleSelection> = TypedListView::new();
    typed.extend_from_iter((0..300).map(Row));
    let mut grid: TypedGridView<Row, gtk::NoSelection> = TypedGridView::new();
    grid.extend_from_iter((200..260).map(Row));
    let (a, c) = (animated(&typed.view), animated(&grid.view));
    let gap = |w: i32| {
        let f = gtk::SignalListItemFactory::new();
        f.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            item.set_child(Some(&gtk::Box::builder().name("gap").height_request(40).width_request(w).build()));
        });
        f
    };
    a.set_stand_in_factory(Some(&gap(0)));
    c.set_stand_in_factory(Some(&gap(100)));
    let row = gtk::Box::builder().spacing(40).homogeneous(true).build();
    row.append(&a);
    row.append(&c);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(700).default_height(400).build();
    window.present();
    wait_for("rows", || typed.view.first_child().is_some() && grid.view.first_child().is_some() && typed.view.height() > 0);
    next_frame(&window);
    wait_for("idle", || !a.is_animating() && !c.is_animating());

    let fourth = a.animator_model().unwrap().item(3).unwrap();
    let (_, base) = a.row_rects(&fourth).unwrap();
    let p = typed.view.compute_point(&a, &gtk::graphene::Point::new((base.x + 20.0) as f32, (base.y + 4.0) as f32)).unwrap();
    let stand_in = glib::Object::new::<glib::Object>();
    assert!(a.begin_drop(&stand_in, p.x() as f64, p.y() as f64, (20.0, base.h * 0.75)));
    assert_eq!(a.drop_position(), Some(3));
    wait_for("opened", || {
        next_frame(&window);
        !a.is_animating()
    });
    let gap_row = a.row_widget(&stand_in).expect("the gap's row");
    assert_eq!(gap_row.opacity(), 0.0, "the gap is drawn empty");
    assert!(gap_row.first_child().is_some_and(|c| c.widget_name() == "gap"), "the stand-in factory's row");
    let gap_box = a.row_rects(&stand_in).unwrap().1;
    assert!((gap_box.h - base.h).abs() < 1.0, "a row's size: {gap_box:?} vs {base:?}");
    // Scrolled far and back while it hovers: relm4's rows are recycled around the gap.
    let vadj = typed.view.vadjustment().unwrap();
    for to in [4000.0, 0.0] {
        vadj.set_value(to);
        wait_for("scrolled", || {
            next_frame(&window);
            !a.is_animating()
        });
    }
    let (_, base) = a.row_rects(&a.animator_model().unwrap().item(3).unwrap()).unwrap();
    let p = typed.view.compute_point(&a, &gtk::graphene::Point::new((base.x + 20.0) as f32, (base.y + 4.0) as f32)).unwrap();
    a.drop_motion(p.x() as f64, p.y() as f64);
    wait_for("settled", || {
        next_frame(&window);
        !a.is_animating()
    });
    let at = a.drop_position().expect("a gap");
    let took = a.finish_drop_with(|position| typed.insert(position, Row(999))).expect("relm4's new item takes the gap");
    assert_eq!(typed.get(at).map(|r| r.borrow().0), Some(999));
    next_frame(&window);
    assert!(a.arrival_rect(&took).is_some_and(|(_, to_row)| to_row), "it flies into its row");
    wait_for("landed", || a.n_arrivals() == 0 && !a.is_animating());

    // A grid view.
    let cell = c.animator_model().unwrap().item(1).unwrap();
    let (_, b) = c.row_rects(&cell).unwrap();
    let p = grid.view.compute_point(&c, &gtk::graphene::Point::new((b.x + 4.0) as f32, (b.y + b.h / 2.0) as f32)).unwrap();
    let stand_in = glib::Object::new::<glib::Object>();
    assert!(c.begin_drop(&stand_in, p.x() as f64, p.y() as f64, (b.w / 2.0, b.h / 2.0)));
    assert_eq!(c.drop_position(), Some(1));
    wait_for("opened", || {
        next_frame(&window);
        !c.is_animating()
    });
    assert!(c.row_widget(&stand_in).is_some_and(|r| r.opacity() == 0.0 && r.first_child().is_some_and(|w| w.widget_name() == "gap")));
    c.finish_drop_with(|position| grid.insert(position, Row(998)));
    wait_for("landed", || c.n_arrivals() == 0 && !c.is_animating());
    assert_eq!(grid.get(1).map(|r| r.borrow().0), Some(998));
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the relm4 list test");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    typed_list_view_animates();
    let complaints = LOGGED.lock().unwrap().clone();
    assert!(complaints.is_empty(), "complaints: {complaints:?}");
    println!("test typed_list_view_animates ... ok");
    if gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations()) {
        moves_between_typed_views();
        let complaints = LOGGED.lock().unwrap().clone();
        assert!(complaints.is_empty(), "complaints: {complaints:?}");
        println!("test moves_between_typed_views ... ok");
        drop_into_typed_views();
        let complaints = LOGGED.lock().unwrap().clone();
        assert!(complaints.is_empty(), "complaints: {complaints:?}");
        println!("test drop_into_typed_views ... ok");
        stand_in_factory_on_typed_views();
        let complaints = LOGGED.lock().unwrap().clone();
        assert!(complaints.is_empty(), "complaints: {complaints:?}");
        println!("test stand_in_factory_on_typed_views ... ok");
    }
}
