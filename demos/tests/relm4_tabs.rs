//! A tab strip driven by a relm4 `FactoryVecDeque`, with a tab dropped in from outside: the
//! strip makes room with a stand-in while the factory keeps changing, and on the drop the
//! factory inserts the tab at the position the drop made, which takes over the stand-in's
//! place without a jump (`TabStripLayout::finish_drop_with`). Own `main`
//! (`harness = false`); skipped without a display; fails on any GTK warning or critical.

use std::cell::Cell;
use std::time::{Duration, Instant};

use gtk::{glib, prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, TabStripLayout};
// relm4's `Position` has a blanket `.position()` that shadows `Iterator::position` here.
use relm4::factory::{DynamicIndex, FactoryComponent, FactorySender, FactoryVecDeque, Position};

static LOGGED: std::sync::Mutex<Vec<String>> = std::sync::Mutex::new(Vec::new());

#[derive(Debug)]
struct Tab(String);

impl Position<ChildLayout, DynamicIndex> for Tab {
    fn position(&self, _: &DynamicIndex) -> ChildLayout {
        ChildLayout::default()
    }
}

impl FactoryComponent for Tab {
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
        gtk::Label::builder().label(&self.0).height_request(30).build()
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

/// Run until `widget`'s frame clock has drawn `n` more frames: a change made before is
/// laid out and drawn then, however long the frames take.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        let done = clock.frame_counter() >= start + n;
        if !done {
            widget.as_ref().queue_draw();
        }
        done
    });
}

/// Run what the main loop has ready (idle callbacks, events) until nothing is left.
fn pending() {
    let context = glib::MainContext::default();
    for _ in 0..10_000 {
        if !context.iteration(false) {
            return;
        }
    }
}

fn titles(container: &AnimatedContainer) -> Vec<String> {
    container.layout_children_items().iter().map(|i| i.child().and_downcast::<gtk::Label>().unwrap().label().to_string()).collect()
}

fn factory_titles(tabs: &FactoryVecDeque<Tab>) -> Vec<String> {
    tabs.iter().map(|t| t.0.clone()).collect()
}

fn rect(container: &AnimatedContainer, title: &str) -> gtk_smth::Rect {
    let n = Iterator::position(&mut titles(container).iter(), |t| t == title).unwrap();
    container.final_rects()[n].unwrap()
}

fn settle(container: &AnimatedContainer) {
    // (A change queues a layout pass: two frames first, nothing animates before them.)
    frames(container, 2);
    wait_for("settling", || !container.is_animating() && container.n_fading() == 0);
}

fn factory_drop() {
    let container = AnimatedContainer::new();
    let strip = TabStripLayout::new();
    container.set_layout(strip.upcast_ref::<AnimatedLayoutManager>());
    container.set_selection_mode(gtk::SelectionMode::Browse);
    container.set_reorderable(true);
    let mut tabs: FactoryVecDeque<Tab> = FactoryVecDeque::builder().launch(container.clone()).detach();
    {
        let mut guard = tabs.guard();
        for k in 0..4 {
            guard.push_back(k.to_string());
        }
    }
    let scrolled = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::External).vscrollbar_policy(gtk::PolicyType::Never).child(&container).build();
    let window = gtk::Window::builder().child(&scrolled).default_width(900).default_height(60).build();
    window.present();
    wait_for("allocation", || container.width() > 0);
    settle(&container);
    assert_eq!(titles(&container), ["0", "1", "2", "3"]);

    // A tab dragged in over the gap between 1 and 2.
    let (r1, r2) = (rect(&container, "1"), rect(&container, "2"));
    let y = r1.y + r1.h / 2.0;
    let hold = (60.0, 15.0);
    let stand_in = gtk::Label::builder().label("in").height_request(30).build();
    let placeholder = strip.begin_drop(&stand_in, r2.x - 3.0, y, hold).expect("room");
    assert_eq!(titles(&container), ["0", "1", "in", "2", "3"]);
    // The factory changes meanwhile (relm4 inserts relative to its own widgets).
    {
        let mut guard = tabs.guard();
        guard.push_front("a".to_string());
        guard.remove(4);
    }
    assert_eq!(titles(&container), ["a", "0", "1", "in", "2"]);
    assert_eq!(factory_titles(&tabs), ["a", "0", "1", "2"]);
    settle(&container);
    // Held 15 px right of its place.
    let slot = container.final_rects()[3].unwrap();
    container.drop_motion(slot.x + hold.0 + 15.0, y);
    frames(&container, 2);
    assert_eq!(titles(&container), ["a", "0", "1", "in", "2"]);
    let before = container.drawn_placement(&placeholder).unwrap().rect;

    // Dropped: the factory inserts the tab where the drop says.
    let asked = Cell::new(None);
    let new = strip.finish_drop_with(|position| {
        asked.set(Some(position));
        tabs.guard().insert(position as usize, "in".to_string());
    });
    assert_eq!(asked.get(), Some(3));
    let new = new.expect("the factory's tab took over");
    assert!(stand_in.parent().is_none(), "the stand-in left");
    assert_eq!(titles(&container), ["a", "0", "1", "in", "2"]);
    assert_eq!(factory_titles(&tabs), ["a", "0", "1", "in", "2"]);
    assert_eq!(container.n_fading(), 0);
    assert_eq!(container.drawn_placement(&new).unwrap().rect.x, before.x, "no jump");
    frames(&container, 1);
    let x = container.drawn_placement(&new).unwrap().rect.x;
    assert!(x <= before.x && x > slot.x + 7.0, "on its way: {x}");
    settle(&container);
    let n = Iterator::position(&mut titles(&container).iter(), |t| t == "in").unwrap();
    assert_eq!(container.drawn_placement(&new).unwrap().rect, container.final_rects()[n].unwrap());
    // relm4 owns it like any other: removing it through the factory takes it away.
    tabs.guard().remove(3);
    assert_eq!(titles(&container), ["a", "0", "1", "2"]);
    settle(&container);
    window.destroy();
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the relm4 tab strip test");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    factory_drop();
    pending();
    let complaints = LOGGED.lock().unwrap().clone();
    assert!(complaints.is_empty(), "complaints: {complaints:?}");
    println!("test factory_drop ... ok");
}
