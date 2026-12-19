//! Bugs found in the sweep for bugs and frame times of 2026-12-18 (see findings.md,
//! "Findings from a sweep for bugs and frame times (2026-12-18)"). Every test here fails
//! on the code of that day and is `#[ignore]`d with the reason, so the suite stays green;
//! a fix takes its test's `#[ignore]` away.
//!
//! Run them in the test session, one at a time (a panic inside a GTK callback aborts the
//! whole binary, which is how some of these bugs show):
//!
//! ```sh
//! demos/scripts/headless.sh cargo test -p gtk-smth --test sweep_bugs -- --ignored --exact <name>
//! ```
//!
//! GTK runs on one thread of its own here (the default test harness runs each test on a
//! thread of its own), and without a display every test passes without doing anything.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Mutex, OnceLock, mpsc};
use std::time::{Duration, Instant};

use gtk::{gio, glib, prelude::*};
use gtk_smth::{
    AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, Departure, ListAnimator, PaneLayout,
    SharedElement, TabGroup, TabStripLayout, TileLayout, TransitionLayer,
};

type Job = Box<dyn FnOnce() + Send>;
type Done = mpsc::Sender<std::thread::Result<()>>;

/// Runs `f` on the GTK thread and passes its panic on.
fn on_gtk(f: impl FnOnce() + Send + 'static) {
    static JOBS: OnceLock<Mutex<mpsc::Sender<(Job, Done)>>> = OnceLock::new();
    let jobs = JOBS.get_or_init(|| {
        let (tx, rx) = mpsc::channel::<(Job, Done)>();
        std::thread::spawn(move || {
            // (No setting of the desktop is read or written.)
            // SAFETY: before GTK or anything else starts a thread that reads the environment.
            unsafe { std::env::set_var("GSETTINGS_BACKEND", "memory") };
            let display = gtk::init().is_ok();
            for (job, done) in rx {
                let result = if display { std::panic::catch_unwind(std::panic::AssertUnwindSafe(job)) } else { Ok(()) };
                let _ = done.send(result);
            }
        });
        Mutex::new(tx)
    });
    let (done, result) = mpsc::channel();
    jobs.lock().unwrap().send((Box::new(f), done)).unwrap();
    if let Err(panic) = result.recv().unwrap() {
        std::panic::resume_unwind(panic);
    }
}

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// Runs the main loop for `ms` without asking for frames.
fn idle_for(ms: u64) {
    let start = Instant::now();
    while start.elapsed() < Duration::from_millis(ms) {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(2));
    }
}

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

fn animations() -> bool {
    gtk::Settings::default().is_some_and(|s| s.is_gtk_enable_animations())
}

fn block(w: i32, h: i32) -> gtk::Widget {
    gtk::Box::builder().width_request(w).height_request(h).build().upcast()
}

/// A container with a `PaneLayout` in a scrolled window `width` wide.
fn panes(width: i32) -> (gtk::Window, AnimatedContainer, PaneLayout, gtk::ScrolledWindow) {
    let layout = AnimatedContainer::new();
    let panes = PaneLayout::new();
    layout.set_layout(panes.upcast_ref::<AnimatedLayoutManager>());
    for _ in 0..3 {
        layout.append(&block(100, 200), ChildLayout::default());
    }
    let scrolled = gtk::ScrolledWindow::builder()
        .vscrollbar_policy(gtk::PolicyType::Never)
        .propagate_natural_height(true)
        .halign(gtk::Align::Start)
        .width_request(width)
        .child(&layout)
        .build();
    let window = gtk::Window::builder().child(&scrolled).default_width(1300).default_height(400).build();
    window.present();
    wait_for("allocation", || layout.width() > 0);
    wait_for("settled", || !layout.is_animating() && layout.n_fading() == 0);
    (window, layout, panes, scrolled)
}

/// A container whose panes snap (`PaneLayout` narrow) keeps its scrolled window alive
/// (`SnapState::held`, a strong reference), and the scrolled window keeps the container:
/// closing the window frees neither, nor any child.
#[test]
fn snapping_panes_are_freed_with_their_window() {
    on_gtk(|| {
        for narrow in [false, true] {
            let (window, layout, panes, scrolled) = panes(1200);
            if narrow {
                scrolled.set_width_request(500);
                wait_for("the row", || panes.narrow() && !layout.is_animating());
            }
            let (weak, child) = (layout.downgrade(), layout.first_child().unwrap().downgrade());
            drop((layout, panes, scrolled));
            window.destroy();
            drop(window);
            idle_for(200);
            assert!(weak.upgrade().is_none() && child.upgrade().is_none(), "narrow {narrow}: the container and its children are freed");
        }
    });
}

/// Unmapped mid-animation without being unrealized (a `GtkStack` page switched away), the
/// container never settles: its tick asks for a frame at the display's rate for good.
#[test]
fn container_unmapped_in_a_stack_stops_ticking() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let layout = AnimatedContainer::new();
        for _ in 0..6 {
            layout.append(&block(80, 60), ChildLayout::default());
        }
        let stack = gtk::Stack::new();
        stack.add_named(&layout, Some("grid"));
        stack.add_named(&gtk::Label::new(Some("other")), Some("other"));
        let window = gtk::Window::builder().child(&stack).default_width(600).default_height(400).build();
        window.present();
        wait_for("settled", || layout.width() > 0 && !layout.is_animating());
        // A removal starts the others moving; the page goes before they arrive.
        layout.remove(&layout.first_child().unwrap());
        frames(&window, 2);
        assert!(layout.is_animating());
        stack.set_visible_child_full("other", gtk::StackTransitionType::None);
        frames(&window, 2);
        assert!(!layout.is_mapped() && layout.is_realized());
        // Nothing on screen changes from now on: the frame clock should go idle.
        let clock = window.frame_clock().unwrap();
        idle_for(300);
        let before = clock.frame_counter();
        idle_for(500);
        let ticked = clock.frame_counter() - before;
        assert!(!layout.is_animating(), "still animating while unmapped");
        assert!(ticked < 5, "{ticked} frames in 0.5 s with nothing shown changing");
        // Shown again: at rest where the removal put them, nothing moves.
        stack.set_visible_child_full("grid", gtk::StackTransitionType::None);
        wait_for("mapped again", || layout.is_mapped());
        frames(&window, 3);
        assert!(!layout.is_animating() && layout.n_fading() == 0);
        let first = layout.first_child().unwrap();
        assert_eq!(layout.drawn_placement(&layout.item_for(&first).unwrap()).map(|p| (p.rect.x, p.rect.y)), Some((0.0, 0.0)), "the first child at the start");
        window.destroy();
    });
}

/// A child's own allocation that asks the container something (here
/// `AnimatedContainerItem::index`, from a drawing area's `resize`) panics with a RefCell
/// double borrow: `layout_and_place` keeps `slots` mutably borrowed while it allocates the
/// children. (The panic is inside a GTK callback, so the process aborts.)
#[test]
fn child_allocation_may_ask_its_index() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let layout = AnimatedContainer::new();
        let tiles = layout.layout().downcast::<TileLayout>().unwrap();
        tiles.set_columns(3);
        let area = gtk::DrawingArea::builder().content_width(80).content_height(60).build();
        let item = layout.append(&area, ChildLayout::default()).unwrap();
        for _ in 0..5 {
            layout.append(&block(80, 60), ChildLayout::default());
        }
        let asked = Rc::new(Cell::new(0));
        let wrong = Rc::new(Cell::new(None));
        let (a, w, i) = (asked.clone(), wrong.clone(), item.downgrade());
        area.connect_resize(move |_, _, _| {
            if let Some(item) = i.upgrade() {
                if item.index() != 0 {
                    w.set(Some(item.index()));
                }
                a.set(a.get() + 1);
            }
        });
        let window = gtk::Window::builder().child(&layout).default_width(600).default_height(400).build();
        window.present();
        wait_for("settled", || layout.width() > 0 && !layout.is_animating());
        // Two columns: every tile gets wider while it moves (exact size mode).
        tiles.set_columns(2);
        frames(&window, 10);
        assert!(asked.get() > 1);
        assert_eq!(wrong.get(), None, "the first child's index");
        window.destroy();
    });
}

/// A model item that is removed and put back in the same main loop turn while it is
/// partly under a pinned tab (covered: `can_target` false) is put back as an item that
/// can't be targeted, and stays so once nothing covers it.
#[test]
#[ignore = "bug: remove_index drops a covered slot without giving back can_target (animated_container.rs:2553, 3711)"]
fn covered_tab_put_back_can_be_targeted_again() {
    on_gtk(|| {
        let store = gio::ListStore::new::<gtk::StringObject>();
        for k in 0..14 {
            store.append(&gtk::StringObject::new(&k.to_string()));
        }
        let container = AnimatedContainer::new();
        let tabs = TabStripLayout::new();
        container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
        container.set_selection_mode(gtk::SelectionMode::Browse);
        container.bind_model(Some(&store), |o| {
            let title = o.downcast_ref::<gtk::StringObject>().unwrap().string();
            gtk::Label::builder().label(title.as_str()).height_request(30).build().upcast()
        });
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&container)
            .build();
        scrolled.child().and_downcast::<gtk::Viewport>().unwrap().set_scroll_to_focus(false);
        let window = gtk::Window::builder().child(&scrolled).default_width(500).default_height(60).build();
        window.present();
        let settle = || {
            frames(&container, 2);
            wait_for("settling", || !container.is_animating() && container.n_fading() == 0);
        };
        wait_for("allocation", || container.width() > 0);
        settle();
        let items = || container.layout_children_items();
        tabs.set_tab_pinned(&items()[0], true);
        tabs.set_tab_pinned(&items()[1], true);
        settle();
        scrolled.hadjustment().set_value(400.0);
        frames(&container, 3);
        let n = items().iter().position(|i| !i.can_target()).expect("a tab under the pinned ones");
        // Out of the model and back, in one turn of the main loop.
        let object = store.item(n as u32).unwrap();
        store.remove(n as u32);
        store.insert(n as u32, &object);
        frames(&container, 3);
        scrolled.hadjustment().set_value(0.0);
        settle();
        frames(&container, 3);
        let stuck: Vec<i32> = items().iter().filter(|i| !i.can_target()).map(AnimatedContainerItem::index).collect();
        assert!(stuck.is_empty(), "nothing is covered any more, yet tabs {stuck:?} can't be targeted");
        window.destroy();
    });
}

/// A `SpringAnimation` whose widget leaves the window mid-flight (unrealized: GTK keeps
/// but no longer runs its tick callback) stays "animating" and never says it settled.
/// libadwaita's `AdwAnimation` skips to its end then.
#[test]
fn spring_animation_settles_when_its_widget_leaves() {
    on_gtk(|| {
        use gtk_smth::spring::SpringAnimation;
        if !animations() {
            return;
        }
        let area = gtk::DrawingArea::builder().width_request(100).height_request(100).build();
        let column = gtk::Box::new(gtk::Orientation::Vertical, 0);
        column.append(&area);
        let window = gtk::Window::builder().child(&column).build();
        window.present();
        wait_for("mapping", || area.is_mapped());
        let anim = SpringAnimation::new(&area, 0.0_f64);
        let settled = Rc::new(Cell::new(false));
        let s = settled.clone();
        anim.connect_settled(move |_| s.set(true));
        anim.animate_to(100.0);
        wait_for("moving", || anim.value() > 5.0);
        column.remove(&area);
        idle_for(1500);
        assert!(!anim.is_animating() && settled.get(), "animating {} settled {}", anim.is_animating(), settled.get());
        assert_eq!(anim.value(), 100.0, "at its target");
        window.destroy();
    });
}

/// A spring sent to a NaN target (a 0/0 somewhere in an app's or a layout's arithmetic)
/// stays NaN through every later retarget, and never settles.
#[test]
fn spring_recovers_from_a_nan_target() {
    use gtk_smth::spring::{Spring, SpringParams};
    let p = SpringParams::default();
    let mut s = Spring::at_rest(0.0);
    s.retarget(p, 0.0, f64::NAN);
    s.retarget(p, 0.1, 5.0);
    assert!(s.value(10.0).is_finite() && s.is_settled(10.0), "value {} settled {}", s.value(10.0), s.is_settled(10.0));
    assert!((s.value(10.0) - 5.0).abs() < 0.1);
    // Made at rest on a NaN: rests on the next target.
    let mut s = Spring::at_rest(f64::NAN);
    assert!(s.retarget(p, 0.0, 5.0));
    assert_eq!(s.value(1.0), 5.0);
}

/// A precision of 0 (or less) is taken as given, and the spring never settles: its
/// animation would tick at the display's rate for good.
#[test]
fn spring_with_precision_zero_settles() {
    use gtk_smth::spring::SpringValue;
    let mut v = SpringValue::new(0.0_f64).with_precision(0.0);
    v.animate_to(0.0, 1.0);
    assert!(v.is_settled(1000.0), "not settled after 1000 s");
    // Taken as the type's own, so it settles as soon as a default one does.
    assert_eq!(v.precision(), SpringValue::new(0.0_f64).precision());
    v.set_precision(-1.0);
    assert!(v.precision() > 0.0);
    v.set_precision(f64::NAN);
    assert!(v.precision() > 0.0);
}

/// `SharedTransition::progress` from the drawing of a widget inside a flight's target,
/// drawn for the first time as the flight takes off: the layer records the target while it
/// holds its state mutably borrowed, so this panics (inside a GTK callback: the process
/// aborts).
#[test]
fn progress_from_a_drawing_inside_the_target() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(150).build();
        let tile = SharedElement::new("photo");
        tile.set_child(Some(&block(120, 90)));
        tile.set_halign(gtk::Align::Start);
        tile.set_valign(gtk::Align::Start);
        stack.add_named(&tile, Some("grid"));
        let current: Rc<RefCell<Option<gtk_smth::SharedTransition>>> = Rc::default();
        let read = Rc::new(Cell::new(0));
        let area = gtk::DrawingArea::builder().content_width(200).content_height(300).build();
        let (c, r) = (current.clone(), read.clone());
        area.set_draw_func(move |_, cr, w, h| {
            if let Some(t) = c.borrow().as_ref() {
                let _ = t.progress();
                r.set(r.get() + 1);
            }
            cr.set_source_rgb(0.9, 0.1, 0.1);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        let hero = SharedElement::new("photo");
        hero.set_child(Some(area.upcast_ref::<gtk::Widget>()));
        hero.set_valign(gtk::Align::Start);
        stack.add_named(&hero, Some("detail"));
        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(600).default_height(500).build();
        window.present();
        wait_for("shown", || tile.is_mapped() && tile.width() > 0);
        frames(&layer, 2);
        current.replace(Some(layer.begin_transition()));
        stack.set_visible_child_name("detail");
        frames(&layer, 10);
        assert!(read.get() > 0, "drawn during the flight");
        window.destroy();
    });
}

/// `SharedBounds::key` panics once its element's key was taken away through the public
/// `element()`.
#[test]
fn bounds_key_without_a_key() {
    on_gtk(|| {
        let layer = TransitionLayer::new();
        let canvas = gtk::DrawingArea::builder().content_width(200).content_height(200).build();
        layer.set_child(Some(&canvas));
        let window = gtk::Window::builder().child(&layer).build();
        window.present();
        wait_for("mapping", || canvas.is_mapped());
        let bounds = layer.register_bounds("box", &canvas, gtk_smth::Rect { x: 10.0, y: 10.0, w: 40.0, h: 40.0 }, None);
        bounds.element().set_shared_key(None::<&str>);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| bounds.key()));
        assert!(result.is_ok(), "key() panicked");
        assert_eq!(result.unwrap(), gtk_smth::SharedKey::from("box"), "the key it was registered with");
        window.destroy();
    });
}

/// At reduced motion, a captured departure arriving in a row that is out of view leaves its
/// picture (fading out where it was, drawn by the layer) at full opacity: nothing starts the
/// animator's tick for a leaving arrival, and its clock doesn't move without one.
#[test]
#[ignore = "bug: a leaving arrival doesn't start the ListAnimator's tick (list_animator.rs:2519, 2728-2754, 3324)"]
fn reduced_motion_picture_of_a_row_out_of_view_fades_out() {
    on_gtk(|| {
        let settings = gtk::Settings::default().unwrap();
        let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") else { return };
        if !settings.is_gtk_enable_animations() {
            return;
        }
        let store = gio::ListStore::new::<gtk::StringObject>();
        for k in 0..200 {
            store.append(&gtk::StringObject::new(&format!("row {k}")));
        }
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(|_, item| {
            item.downcast_ref::<gtk::ListItem>().unwrap().set_child(Some(&gtk::Label::builder().height_request(40).build()));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let text = item.item().and_downcast::<gtk::StringObject>().unwrap().string();
            item.child().and_downcast::<gtk::Label>().unwrap().set_label(&text);
        });
        let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory));
        let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).hexpand(true).build();
        let animator = ListAnimator::new();
        animator.set_child(Some(&scrolled));
        animator.set_list(Some(&list));
        let host = gtk::Box::builder().spacing(40).build();
        host.append(&animator);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&host));
        let window = gtk::Window::builder().child(&layer).default_width(700).default_height(400).build();
        window.present();
        wait_for("shown", || list.first_child().is_some() && list.height() > 0);
        frames(&window, 3);
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(&window, 3);
        let plain = gtk::Label::new(Some("plain"));
        host.append(&plain);
        wait_for("mapped", || plain.is_mapped());
        frames(&window, 2);
        let new = gtk::StringObject::new("plain");
        Departure::capture(&plain).unwrap().expect(&new);
        host.remove(&plain);
        // Far down the list: its row isn't built, nothing else animates.
        store.insert(150, &new);
        frames(&window, 2);
        let shown = layer.n_flights();
        idle_for(1500);
        let left = layer.n_flights();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
        assert!(shown == 1 && left == 0, "the picture is still there after 1.5 s ({shown} then {left} flights)");
        window.destroy();
    });
}

/// A group collapsed for its header's drag stays collapsed for good when the header goes
/// (removed or hidden) during the drag: `leave_drag` ends the drag without the tab strip's
/// drag end, which opens the group again.
#[test]
#[ignore = "bug: AnimatedContainer::leave_drag skips drag_end_hook, so TabStripLayout::expand_after_drag never runs (tab_strip.rs:1539, animated_container.rs:2632)"]
fn group_opens_again_when_its_header_goes_mid_drag() {
    on_gtk(|| {
        let container = AnimatedContainer::new();
        let tabs = TabStripLayout::new();
        container.set_layout(tabs.upcast_ref::<AnimatedLayoutManager>());
        container.set_selection_mode(gtk::SelectionMode::Browse);
        container.set_reorderable(true);
        for k in 0..5 {
            container.append(&gtk::Label::builder().label(k.to_string()).height_request(30).build(), ChildLayout::default());
        }
        let scrolled = gtk::ScrolledWindow::builder()
            .hscrollbar_policy(gtk::PolicyType::External)
            .vscrollbar_policy(gtk::PolicyType::Never)
            .child(&container)
            .build();
        let window = gtk::Window::builder().child(&scrolled).default_width(1200).default_height(60).build();
        window.present();
        wait_for("allocation", || container.width() > 0);
        let settle = || {
            frames(&container, 2);
            wait_for("settling", || !container.is_animating() && container.n_fading() == 0);
        };
        settle();
        let group = TabGroup::new("Work", &gtk::gdk::RGBA::new(0.2, 0.5, 0.9, 1.0));
        let header = gtk::Label::builder().label("Work").height_request(30).build();
        container.insert(&header, 1, ChildLayout::default());
        tabs.set_group_header(&header, Some(&group));
        let items = container.layout_children_items();
        tabs.set_tab_group(&items[2], Some(&group));
        tabs.set_tab_group(&items[3], Some(&group));
        settle();
        let item = container.item_for(&header).unwrap();
        let r = container.drawn_placement(&item).unwrap().rect;
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        assert!(container.script_drag_begin((x, y)));
        for step in 1..=4 {
            container.script_drag_to((x + step as f64 * 10.0, y));
            frames(&container, 1);
        }
        idle_for(50);
        assert!(group.collapsed(), "collapsed for the drag");
        container.remove(&header);
        settle();
        container.script_drag_end(false);
        settle();
        assert!(!group.collapsed(), "the group's tabs stay hidden with no header left to open them");
        window.destroy();
    });
}
