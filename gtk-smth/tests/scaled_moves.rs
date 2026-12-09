//! A child sent with its speed from one place to another that is drawn at another scale
//! (each place in a zoom of its own: an `AnimatedContainer` or a `ListAnimator`'s list
//! view, drawn larger or smaller than the window's pixels): the speed is carried in the
//! window's units and taken into the receiver's, so on screen the child goes on at the
//! pace it had. Container to container, container to list, list to container, list to
//! list, sent on mid-flight, a resize (width speed), right to left and scrolled; the
//! departure's speed is the window's too. Each speed is judged on the place's own
//! animation clock. GTK runs on the main thread, so this test has its own `main` (`harness =
//! false`). Without a display it is skipped.

use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, Departure, ListAnimator, ListLayout, Rect, TileLayout, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

mod zoom {
    use super::*;

    /// A bin that lays its child out at its size divided by `scale` and draws it
    /// `scale` times larger: a zoomed view.
    pub struct Zoom {
        pub scale: Cell<f64>,
    }

    impl Default for Zoom {
        fn default() -> Self {
            Zoom { scale: Cell::new(1.0) }
        }
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Zoom {
        const NAME: &'static str = "TestScaledMovesZoom";
        type Type = super::Zoom;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Zoom {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Zoom {
        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            let s = self.scale.get();
            let Some(child) = self.obj().first_child() else { return (0, 0, -1, -1) };
            let for_size = if for_size >= 0 { (for_size as f64 / s).floor() as i32 } else { -1 };
            let (min, nat, _, _) = child.measure(orientation, for_size);
            ((min as f64 * s).ceil() as i32, (nat as f64 * s).ceil() as i32, -1, -1)
        }

        fn size_allocate(&self, width: i32, height: i32, _baseline: i32) {
            let s = self.scale.get();
            if let Some(child) = self.obj().first_child() {
                let transform = gsk::Transform::new().scale(s as f32, s as f32);
                child.allocate((width as f64 / s).floor() as i32, (height as f64 / s).floor() as i32, -1, Some(transform));
            }
        }
    }
}

glib::wrapper! {
    pub struct Zoom(ObjectSubclass<zoom::Zoom>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Zoom {
    fn new(scale: f64, child: &impl IsA<gtk::Widget>) -> Self {
        let this: Self = glib::Object::builder().property("hexpand", true).property("vexpand", true).build();
        this.imp().scale.set(scale);
        child.set_parent(&this);
        this
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(8), "timed out waiting for {what}");
    }
}

/// Run until `widget`'s frame clock has drawn `n` more frames.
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

fn text(item: &glib::Object) -> String {
    item.downcast_ref::<gtk::StringObject>().unwrap().string().to_string()
}

fn strings(n: usize, prefix: &str) -> gio::ListStore {
    let store = gio::ListStore::new::<gtk::StringObject>();
    for i in 0..n {
        store.append(&gtk::StringObject::new(&format!("{prefix}{i}")));
    }
    store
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

/// The bounds of `r` (in `widget`'s coordinates) in the window.
fn to_window(widget: &gtk::Widget, r: Rect, window: &gtk::Window) -> Rect {
    let m = widget.compute_transform(window).expect("in the window");
    let b = m.transform_bounds(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

fn sides(r: Rect) -> [f64; 4] {
    [r.x, r.y, r.w, r.h]
}

fn largest(s: [f64; 4]) -> f64 {
    s.into_iter().map(f64::abs).fold(0.0, f64::max)
}

/// The receivers' curve: long and linear, so in the first frames a child flying in moves
/// at the pace of its curve (the distance over the duration) plus the speed it carried.
const SLOW: f64 = 3.0;

/// One place a child can be in: a bound `AnimatedContainer` or a `ListAnimator`'s list
/// view, each with its model, in a zoom.
#[derive(Clone)]
enum Place {
    Container(AnimatedContainer, gio::ListStore, gtk::ScrolledWindow),
    List(ListAnimator, gio::ListStore),
}

impl Place {
    fn container(n: usize, prefix: &str, rtl: bool) -> Place {
        let store = strings(n, prefix);
        let c = AnimatedContainer::new();
        c.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
        c.bind_model(Some(&store), |o| gtk::Label::builder().label(text(o)).height_request(60).build().upcast());
        if rtl {
            c.set_direction(gtk::TextDirection::Rtl);
        }
        let scrolled = gtk::ScrolledWindow::builder().child(&c).hscrollbar_policy(gtk::PolicyType::Never).build();
        Place::Container(c, store, scrolled)
    }

    fn list(n: usize, prefix: &str, rtl: bool) -> Place {
        let store = strings(n, prefix);
        let view = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory()));
        if rtl {
            view.set_direction(gtk::TextDirection::Rtl);
        }
        let scrolled = gtk::ScrolledWindow::builder().child(&view).hscrollbar_policy(gtk::PolicyType::Never).build();
        let animator = ListAnimator::new();
        animator.set_child(Some(&scrolled));
        animator.set_list(Some(&view));
        Place::List(animator, store)
    }

    fn outer(&self) -> gtk::Widget {
        match self {
            Place::Container(_, _, s) => s.clone().upcast(),
            Place::List(a, _) => a.clone().upcast(),
        }
    }

    /// The widget its boxes are in.
    fn coords(&self) -> gtk::Widget {
        match self {
            Place::Container(c, _, _) => c.clone().upcast(),
            Place::List(a, _) => a.list().unwrap(),
        }
    }

    fn store(&self) -> &gio::ListStore {
        match self {
            Place::Container(_, s, _) | Place::List(_, s) => s,
        }
    }

    fn set_timed(&self, duration: f64) {
        let t = Some(TimedParams::new(duration, Easing::LINEAR));
        match self {
            Place::Container(c, _, _) => c.set_timed(t),
            Place::List(a, _) => a.set_timed(t),
        }
    }

    fn is_animating(&self) -> bool {
        match self {
            Place::Container(c, _, _) => c.is_animating(),
            Place::List(a, _) => a.is_animating(),
        }
    }

    fn widget_of(c: &AnimatedContainer, item: &glib::Object) -> Option<gtk::Widget> {
        let name = text(item);
        c.layout_children().into_iter().find(|w| w.downcast_ref::<gtk::Label>().is_some_and(|l| l.label() == name))
    }

    /// Where `item` is drawn (its coordinates): moving, flying in or at rest.
    fn drawn(&self, item: &glib::Object) -> Option<Rect> {
        match self {
            Place::Container(c, _, _) => Some(c.drawn_placement(&Self::widget_of(c, item)?)?.rect),
            Place::List(a, _) => a.arrival_rect(item).map(|r| r.0).or_else(|| a.row_rects(item).map(|r| r.0)),
        }
    }

    /// Where `item` goes (its coordinates).
    fn target(&self, item: &glib::Object) -> Option<Rect> {
        match self {
            Place::Container(c, _, _) => {
                let w = Self::widget_of(c, item)?;
                let n = c.layout_children().iter().position(|x| x == &w)?;
                c.final_rects()[n]
            }
            Place::List(a, _) => a.row_rects(item).map(|r| r.1),
        }
    }

    fn departure(&self, item: &glib::Object) -> Option<Departure> {
        match self {
            Place::Container(c, _, _) => Departure::capture(&Self::widget_of(c, item)?),
            Place::List(a, _) => a.departure(item),
        }
    }

    /// The first item drawn whole in view, by its position.
    fn first_in_view(&self) -> u32 {
        let store = self.store();
        let view = match self {
            Place::Container(_, _, s) => s.vadjustment().value(),
            Place::List(..) => 0.0,
        };
        (0..store.n_items())
            .find(|&i| {
                let item = store.item(i).unwrap();
                match self {
                    Place::Container(c, _, _) => Self::widget_of(c, &item).and_then(|w| c.drawn_placement(&w)).is_some_and(|p| p.rect.y >= view + 2.0),
                    Place::List(a, _) => a.row_rects(&item).is_some_and(|r| r.1.y >= 2.0),
                }
            })
            .expect("an item in view")
    }

    /// Its animation clock's time (s): what its curves run on (a late frame counts no
    /// longer than a refresh interval there).
    fn time(&self) -> f64 {
        match self {
            Place::Container(c, _, _) => c.animation_time(),
            Place::List(a, _) => a.animation_time(),
        }
    }

    fn scroll(&self, by: f64) {
        match self {
            Place::Container(_, _, s) => s.vadjustment().set_value(by),
            Place::List(a, _) => a.child().and_downcast::<gtk::ScrolledWindow>().unwrap().vadjustment().set_value(by),
        }
    }
}

struct Scene {
    window: gtk::Window,
    places: Vec<Place>,
    scales: Vec<f64>,
}

impl Scene {
    /// Places side by side in a window with a transition layer, each in a zoom of its
    /// `scale`: `container` true for an `AnimatedContainer`, false for a list.
    fn new(places_in: &[(bool, f64)], rtl: bool, scrolled: bool) -> Scene {
        let places = places_in;
        let row = gtk::Box::builder().spacing(30).homogeneous(true).build();
        let places: Vec<Place> = places
            .iter()
            .enumerate()
            .map(|(k, &(container, scale))| {
                let place = if container { Place::container(14, &format!("c{k}-"), rtl) } else { Place::list(40, &format!("l{k}-"), rtl) };
                row.append(&Zoom::new(scale, &place.outer()));
                place
            })
            .collect();
        let layer = TransitionLayer::new();
        layer.set_child(Some(&row));
        let window = gtk::Window::builder().child(&layer).default_width(1100).default_height(700).build();
        window.present();
        wait_for("shown", || places.iter().all(|p| p.coords().is_mapped() && p.coords().height() > 0));
        frames(&window, 3);
        if scrolled {
            for p in &places {
                p.scroll(130.0);
            }
            frames(&window, 3);
        }
        let s = Scene { window, places, scales: places_in.iter().map(|p| p.1).collect() };
        s.settle();
        s
    }

    fn settle(&self) {
        wait_for("settled", || {
            frames(&self.window, 1);
            !self.places.iter().any(Place::is_animating)
        });
        frames(&self.window, 2);
    }

    /// Where `item` is drawn in `place`, in the window, and when on its clock (s).
    fn sample(&self, place: &Place, item: &glib::Object) -> (Rect, f64) {
        let r = place.drawn(item).expect("drawn");
        (to_window(&place.coords(), r, &self.window), place.time())
    }

    /// How fast `item` moves in `place` on screen now (px/s of the window), from three
    /// frames (the pace of the last one, plus half its change since the one before).
    fn pace(&self, place: &Place, item: &glib::Object) -> [f64; 4] {
        let mut seen = Vec::new();
        for n in 0..3 {
            if n > 0 {
                frames(&self.window, 1);
            }
            seen.push(self.sample(place, item));
        }
        let speed = |a: &(Rect, f64), b: &(Rect, f64)| {
            let dt = b.1 - a.1;
            let (a, b) = (sides(a.0), sides(b.0));
            [(b[0] - a[0]) / dt, (b[1] - a[1]) / dt, (b[2] - a[2]) / dt, (b[3] - a[3]) / dt]
        };
        let (p1, p2) = (speed(&seen[0], &seen[1]), speed(&seen[1], &seen[2]));
        std::array::from_fn(|i| p2[i] + (p2[i] - p1[i]) / 2.0)
    }

    /// `item`, moving in `from` at `pace` (window px/s), was just sent to `to` (drawn at
    /// `scale`): its first steps there go at the pace of the curve plus that speed in
    /// `to`'s units.
    fn check_arrival(&self, to: &Place, item: &glib::Object, scale: f64, pace: [f64; 4], what: &str) {
        let mut tries = 0;
        let first = loop {
            frames(&self.window, 1);
            if let Some(r) = to.drawn(item) {
                break (r, to.time());
            }
            tries += 1;
            assert!(tries < 3, "{what}: drawn in its new place");
        };
        frames(&self.window, 1);
        let second = (to.drawn(item).expect("drawn"), to.time());
        let target = to.target(item).expect("a place to go");
        let dt = second.1 - first.1;
        // (The carried speed fades over the curve: (1 − τ)(1 − 3τ) at τ, here mid-step.)
        let tau = (dt / 2.0) / SLOW;
        let fading = (1.0 - tau) * (1.0 - 3.0 * tau);
        let (a, b, t) = (sides(first.0), sides(second.0), sides(target));
        let speed: [f64; 4] = std::array::from_fn(|i| (b[i] - a[i]) / dt);
        let expected: [f64; 4] = std::array::from_fn(|i| (t[i] - a[i]) / SLOW + pace[i] / scale * fading);
        let carried = largest(pace) / scale;
        for side in 0..4 {
            assert!(
                (speed[side] - expected[side]).abs() <= 0.12 * carried + 12.0,
                "{what}: side {side} goes on at {:.0} px/s, expected {:.0} (pace on screen {pace:?}, here at scale {scale}: {speed:?} vs {expected:?})",
                speed[side],
                expected[side]
            );
        }
    }

    /// The departure of `item` from `place` carries its speed in the window's units.
    fn check_departure(&self, place: &Place, item: &glib::Object, pace: [f64; 4], what: &str) {
        let d = place.departure(item).expect("a departure");
        let v = d.velocity();
        for side in 0..4 {
            assert!(
                (v[side] - pace[side]).abs() <= 0.1 * largest(pace) + 10.0,
                "{what}: the departure's speed is the window's (side {side}): {v:?} vs {pace:?}"
            );
        }
    }

    /// Set the item after the first one in view of place `from` moving (the one in view
    /// before it goes), send it to place `to` after a few frames, and check its speed
    /// on screen goes on.
    fn send(&self, from: usize, to: usize, what: &str) {
        let (src, dst) = (&self.places[from], &self.places[to]);
        let scale = self.scales[to];
        dst.set_timed(SLOW);
        src.set_timed(0.3);
        let gone = src.first_in_view();
        let item = src.store().item(gone + 1).unwrap();
        src.store().remove(gone);
        frames(&self.window, 2);
        let pace = self.pace(src, &item);
        assert!(largest(pace) > 60.0, "{what}: it moves ({pace:?})");
        self.check_departure(src, &item, pace, what);
        let at = dst.first_in_view() + 1;
        let n = src.store().find(&item).expect("in the model");
        src.store().remove(n);
        dst.store().insert(at, &item);
        self.check_arrival(dst, &item, scale, pace, what);
        self.settle();
    }
}

/// Container to container, both ways, drawn larger and smaller than the window.
fn container_to_container() {
    for (a, b) in [(1.0, 2.0), (2.0, 0.5), (0.6, 1.0)] {
        let s = Scene::new(&[(true, a), (true, b)], false, false);
        s.send(0, 1, &format!("container at {a} to container at {b}"));
        s.window.destroy();
    }
}

/// Between a container and a list view, each way, and from list to list.
fn with_lists() {
    let s = Scene::new(&[(true, 1.0), (false, 2.0), (false, 0.7), (true, 1.6)], false, false);
    s.send(0, 1, "container at 1 to list at 2");
    s.send(1, 3, "list at 2 to container at 1.6");
    s.send(1, 2, "list at 2 to list at 0.7");
    s.send(2, 0, "list at 0.7 to container at 1");
    s.window.destroy();
}

/// Right to left, and every place scrolled down.
fn rtl_and_scrolled() {
    let s = Scene::new(&[(true, 1.0), (true, 2.0), (false, 0.6)], true, false);
    s.send(0, 1, "right to left, container to container");
    s.send(1, 2, "right to left, container to list");
    s.send(2, 0, "right to left, list to container");
    s.window.destroy();
    let s = Scene::new(&[(true, 2.0), (true, 0.8), (false, 1.5)], false, true);
    s.send(0, 1, "scrolled, container to container");
    s.send(1, 2, "scrolled, container to list");
    s.send(2, 0, "scrolled, list to container");
    s.window.destroy();
}

/// Sent on while it still flies in from the place before (its speed then is the
/// flight's), from a container and from a list.
fn mid_flight() {
    let s = Scene::new(&[(true, 1.0), (true, 2.0), (false, 0.6), (true, 0.8)], false, false);
    for (from, via, to) in [(0, 1, 3), (0, 2, 1)] {
        let (src, mid, dst) = (&s.places[from], &s.places[via], &s.places[to]);
        let what = format!("place {from} to {via}, on to {to} mid-flight");
        mid.set_timed(1.5);
        dst.set_timed(SLOW);
        let item = src.store().item(src.first_in_view() + 1).unwrap();
        let n = src.store().find(&item).unwrap();
        src.store().remove(n);
        mid.store().insert(mid.first_in_view() + 1, &item);
        frames(&s.window, 3);
        let pace = s.pace(mid, &item);
        assert!(largest(pace) > 60.0, "{what}: it flies ({pace:?})");
        s.check_departure(mid, &item, pace, &what);
        let n = mid.store().find(&item).unwrap();
        mid.store().remove(n);
        dst.store().insert(dst.first_in_view() + 1, &item);
        s.check_arrival(dst, &item, s.scales[to], pace, &what);
        s.settle();
    }
    s.window.destroy();
}

/// A child growing (a column span) sent on: its width's speed is carried too, also
/// right to left (where its left edge moves with its width).
fn resize() {
    for rtl in [false, true] {
        let row = gtk::Box::builder().spacing(30).homogeneous(true).build();
        let (a, b) = (AnimatedContainer::new(), AnimatedContainer::new());
        let cards: Vec<gtk::Widget> = (0..4).map(|k| gtk::Label::builder().label(format!("card{k}")).height_request(50).build().upcast()).collect();
        for c in &cards {
            a.append(c, ChildLayout::default());
        }
        b.append(&gtk::Label::builder().label("b").height_request(50).build(), ChildLayout::default());
        for c in [&a, &b] {
            c.layout().downcast::<TileLayout>().unwrap().set_columns(2);
            if rtl {
                c.set_direction(gtk::TextDirection::Rtl);
            }
        }
        row.append(&Zoom::new(1.5, &a));
        row.append(&Zoom::new(0.7, &b));
        let layer = TransitionLayer::new();
        layer.set_child(Some(&row));
        let window = gtk::Window::builder().child(&layer).default_width(1000).default_height(600).build();
        window.present();
        wait_for("shown", || a.is_mapped() && b.is_mapped() && a.width() > 0);
        wait_for("settled", || {
            frames(&window, 1);
            !a.is_animating() && !b.is_animating()
        });
        let what = format!("a resize, right to left {rtl}");
        a.set_timed(Some(TimedParams::new(0.5, Easing::LINEAR)));
        b.set_timed(Some(TimedParams::new(SLOW, Easing::LINEAR)));
        let w = cards[2].clone();
        a.item_for(&w).unwrap().set_column_span(2);
        frames(&window, 2);
        let sample = |c: &AnimatedContainer| (to_window(c.upcast_ref(), c.drawn_placement(&w).unwrap().rect, &window), c.animation_time());
        let mut seen = vec![sample(&a)];
        for _ in 0..2 {
            frames(&window, 1);
            seen.push(sample(&a));
        }
        let speed = |x: &(Rect, f64), y: &(Rect, f64)| -> [f64; 4] {
            let dt = y.1 - x.1;
            let (x, y) = (sides(x.0), sides(y.0));
            std::array::from_fn(|i| (y[i] - x[i]) / dt)
        };
        let (p1, p2) = (speed(&seen[0], &seen[1]), speed(&seen[1], &seen[2]));
        let pace: [f64; 4] = std::array::from_fn(|i| p2[i] + (p2[i] - p1[i]) / 2.0);
        assert!(pace[2] > 60.0, "{what}: it grows ({pace:?})");
        let v = Departure::capture(&w).unwrap().velocity();
        for side in 0..4 {
            assert!((v[side] - pace[side]).abs() <= 0.1 * largest(pace) + 10.0, "{what}: the departure's speed is the window's: {v:?} vs {pace:?}");
        }
        a.move_child_to(&w, &b, 0).unwrap();
        frames(&window, 1);
        let first = (b.drawn_placement(&w).unwrap().rect, b.animation_time());
        frames(&window, 1);
        let second = (b.drawn_placement(&w).unwrap().rect, b.animation_time());
        let n = b.layout_children().iter().position(|x| x == &w).unwrap();
        let target = b.final_rects()[n].unwrap();
        let dt = second.1 - first.1;
        let tau = (dt / 2.0) / SLOW;
        let fading = (1.0 - tau) * (1.0 - 3.0 * tau);
        let (x, y, t) = (sides(first.0), sides(second.0), sides(target));
        let got: [f64; 4] = std::array::from_fn(|i| (y[i] - x[i]) / dt);
        let expected: [f64; 4] = std::array::from_fn(|i| (t[i] - x[i]) / SLOW + pace[i] / 0.7 * fading);
        for side in 0..4 {
            assert!(
                (got[side] - expected[side]).abs() <= 0.12 * largest(pace) / 0.7 + 12.0,
                "{what}: side {side} goes on at {:.0} px/s, expected {:.0} ({got:?} vs {expected:?}, pace {pace:?})",
                got[side],
                expected[side]
            );
        }
        wait_for("settled", || {
            frames(&window, 1);
            !a.is_animating() && !b.is_animating()
        });
        window.destroy();
    }
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the scaled move tests");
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
        println!("animations off: skipping the scaled move tests");
        return;
    }
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 5] = [
        ("container_to_container", container_to_container),
        ("with_lists", with_lists),
        ("rtl_and_scrolled", rtl_and_scrolled),
        ("mid_flight", mid_flight),
        ("resize", resize),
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
