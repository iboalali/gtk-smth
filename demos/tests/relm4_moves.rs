//! Cards moved between two relm4 factories, each driving an `AnimatedContainer` under a
//! `TransitionLayer`: the factory makes a new widget in the new column, and
//! `AnimatedContainer::arrive_with` starts it where the old one was, so it flies across
//! instead of growing in. Own `main` (`harness = false`); skipped without a display; fails
//! on any GTK warning or critical.

use std::time::{Duration, Instant};

use gtk::{glib, graphene, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, Departure, ListLayout, TransitionLayer};
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque, Position};

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[derive(Debug)]
struct Card(String);

impl Position<ChildLayout, DynamicIndex> for Card {
    fn position(&self, _: &DynamicIndex) -> ChildLayout {
        ChildLayout::default()
    }
}

impl FactoryComponent for Card {
    type Init = String;
    type Input = ();
    type Output = ();
    type CommandOutput = ();
    type Root = gtk::Label;
    type Widgets = ();
    type ParentWidget = AnimatedContainer;
    type Index = DynamicIndex;

    fn init_model(title: String, _: &DynamicIndex, _: FactorySender<Self>) -> Self {
        Self(title)
    }

    fn init_root(&self) -> gtk::Label {
        gtk::Label::builder().label(&self.0).height_request(60).build()
    }

    fn init_widgets(&mut self, _: &DynamicIndex, _: gtk::Label, _: &AnimatedContainerItem, _: FactorySender<Self>) {}
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn column() -> AnimatedContainer {
    let c = AnimatedContainer::new();
    c.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    c
}

fn in_window(c: &AnimatedContainer, w: &gtk::Widget, window: &gtk::Window) -> (f64, f64) {
    let r = c.drawn_placement(w).unwrap().rect;
    let p = c.compute_point(window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    (p.x() as f64, p.y() as f64)
}

fn factory_move() {
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        return;
    }
    let (a, b) = (column(), column());
    let mut left: FactoryVecDeque<Card> = FactoryVecDeque::builder().launch(a.clone()).detach();
    let mut right: FactoryVecDeque<Card> = FactoryVecDeque::builder().launch(b.clone()).detach();
    {
        let mut guard = left.guard();
        for k in 0..3 {
            guard.push_back(format!("card {k}"));
        }
    }
    right.guard().push_back("other".to_string());
    let row = gtk::Box::builder().spacing(200).homogeneous(true).build();
    row.append(&gtk::ScrolledWindow::builder().child(&a).build());
    row.append(&gtk::ScrolledWindow::builder().child(&b).build());
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(800).default_height(400).build();
    window.present();
    wait_for("settled", || a.is_mapped() && b.is_mapped() && !a.is_animating() && !b.is_animating());
    frames(&a, 2);

    // Card 1 to the right column: the old component goes, a new one is made there.
    let old = a.layout_children()[1].clone();
    let from = in_window(&a, &old, &window);
    let departure = Departure::capture(&old).expect("shown");
    let title = left.guard().remove(1).expect("a card").0;
    let item = b.arrive_with(departure, || {
        right.guard().push_front(title);
    });
    let item = item.expect("the factory's new card took it");
    let new = item.child().unwrap();
    assert_ne!(new, old);
    assert_eq!(b.layout_children()[0], new);
    assert!(b.is_flying(&new));
    assert_eq!(a.n_fading(), 0, "no picture left in the old column");
    frames(&b, 1);
    let now = in_window(&b, &new, &window);
    let n = Iterator::position(&mut b.layout_children().iter(), |w| w == &new).unwrap();
    let r = b.final_rects()[n].unwrap();
    let target = b.compute_point(&window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    let far = (target.x() as f64 - from.0).abs();
    assert!(far > 100.0);
    assert!((now.0 - from.0).abs() < far * 0.35, "starts where it was: {now:?} from {from:?}");
    assert_eq!(layer.n_flights(), 1);
    wait_for("landing", || !b.is_animating() && !b.is_flying(&new));
    frames(&b, 2);
    assert_eq!(layer.n_flights(), 0);
    let texts: Vec<String> = right.iter().map(|c| c.0.clone()).collect();
    assert_eq!(texts, ["card 1", "other"]);
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the relm4 move test");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    factory_move();
    let complaints = LOGGED.lock().unwrap().clone();
    assert!(complaints.is_empty(), "complaints: {complaints:?}");
    println!("test factory_move ... ok");
}
