//! Calls into an `AnimatedContainer` from a child's own allocation and drawing, and into
//! a `TransitionLayer`'s transitions from a drawing the layer records (a target as its
//! flight takes off). Each class of call: reads (answered, with the right values) and
//! changes (made right after the layout pass or the drawing, with the same outcome as
//! when they are made outside). Before, every one of these that borrowed the container's
//! slots or the layer's state panicked with a double borrow inside a GTK callback, which
//! aborts the whole binary.
//!
//! ```sh
//! demos/scripts/headless.sh cargo test -p gtk-smth --test reentry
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
    AnimatedContainer, AnimatedContainerItem, AnimatedLayoutManager, ChildLayout, SharedElement, SharedTransition, TabStripLayout, TileLayout,
    TransitionLayer,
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

/// What a probe child runs once, from its own allocation or drawing.
type Probe = Rc<RefCell<Option<Box<dyn FnOnce()>>>>;

/// A container (3 tile columns, in a window) whose first child is a drawing area that runs
/// what is put in `on_allocation` from its own allocation (`resize`) and what is put in
/// `on_drawing` from its drawing, once each; five blocks follow it.
struct Setup {
    window: gtk::Window,
    layout: AnimatedContainer,
    tiles: TileLayout,
    area: gtk::DrawingArea,
    item: AnimatedContainerItem,
    blocks: Vec<gtk::Widget>,
    on_allocation: Probe,
    on_drawing: Probe,
}

impl Setup {
    fn new() -> Setup {
        let layout = AnimatedContainer::new();
        let tiles = layout.layout().downcast::<TileLayout>().unwrap();
        tiles.set_columns(3);
        let area = gtk::DrawingArea::builder().content_width(80).content_height(60).build();
        let item = layout.append(&area, ChildLayout::default()).unwrap();
        let blocks: Vec<gtk::Widget> = (0..5).map(|_| block(80, 60)).collect();
        for b in &blocks {
            layout.append(b, ChildLayout::default());
        }
        let on_allocation: Probe = Rc::default();
        let on_drawing: Probe = Rc::default();
        let a = on_allocation.clone();
        area.connect_resize(move |_, _, _| {
            let job = a.borrow_mut().take();
            if let Some(job) = job {
                job();
            }
        });
        let d = on_drawing.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let job = d.borrow_mut().take();
            if let Some(job) = job {
                job();
            }
            cr.set_source_rgb(0.2, 0.4, 0.8);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        let window = gtk::Window::builder().child(&layout).default_width(600).default_height(400).build();
        window.present();
        wait_for("settled", || layout.width() > 0 && !layout.is_animating());
        Setup { window, layout, tiles, area, item, blocks, on_allocation, on_drawing }
    }

    /// Runs `f` from the probe's next allocation (the tiles get wider: every tile is
    /// allocated again while it moves), and lets the frames that follow go.
    fn in_allocation(&self, f: impl FnOnce() + 'static) {
        let ran = Rc::new(Cell::new(false));
        let r = ran.clone();
        self.on_allocation.replace(Some(Box::new(move || {
            f();
            r.set(true);
        })));
        self.tiles.set_columns(if self.tiles.columns() == 2 { 3 } else { 2 });
        wait_for("the probe's allocation", || ran.get());
        frames(&self.window, 3);
    }

    /// Runs `f` from the probe's next drawing, and lets the frames that follow go.
    fn in_drawing(&self, f: impl FnOnce() + 'static) {
        let ran = Rc::new(Cell::new(false));
        let r = ran.clone();
        self.on_drawing.replace(Some(Box::new(move || {
            f();
            r.set(true);
        })));
        self.area.queue_draw();
        wait_for("the probe's drawing", || ran.get());
        frames(&self.window, 3);
    }

    fn children(&self) -> Vec<gtk::Widget> {
        self.layout.layout_children()
    }
}

/// Every read: answered from a child's allocation and drawing, with what is true then.
fn check_reads(s: &Setup, seen: &Rc<Cell<u32>>) -> impl FnOnce() + 'static {
    let (layout, area, item, last) = (s.layout.clone(), s.area.clone(), s.item.clone(), s.blocks[4].clone());
    let seen = seen.clone();
    move || {
        assert_eq!(layout.item_for(&area), Some(item.clone()));
        assert_eq!(layout.child_at_index(0), Some(item.clone()));
        assert_eq!(layout.child_at_index(5).and_then(|i| i.child()), Some(last.clone()));
        assert_eq!(layout.child_at_index(6), None);
        assert_eq!(item.index(), 0);
        assert_eq!(layout.layout_children().len(), 6);
        assert_eq!(layout.layout_children_items().len(), 6);
        assert_eq!(layout.child_layout(&area), Some(ChildLayout::default()));
        assert_eq!(layout.final_rects().len(), 6);
        assert!(layout.drawn_placement(&area).is_some());
        assert!(layout.position_of(&area).is_some());
        assert!(layout.shown_fraction(&area).is_some());
        let _ = layout.child_at_pos(10.0, 10.0);
        let _ = layout.child_at_slot(10.0, 10.0);
        let _ = (layout.is_flying(&area), layout.is_drawn_from_cache(&area), layout.is_drawn_as_picture(&area));
        let _ = (layout.content_fade_drawn(&area), layout.content_fades_begun(&area), layout.fading_of(&area));
        let _ = (layout.selected_children(), layout.drop_children(), layout.drop_child(), layout.dragged_children());
        let _ = (layout.accessible_position(&area), layout.visible_area(), layout.is_animating(), layout.n_fading());
        assert_eq!(layout.with_layout_children(|c| c.len()), 6);
        seen.set(seen.get() + 1);
    }
}

#[test]
fn reads_from_a_childs_allocation_and_drawing() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let s = Setup::new();
        let seen = Rc::new(Cell::new(0));
        s.in_allocation(check_reads(&s, &seen));
        s.in_drawing(check_reads(&s, &seen));
        assert_eq!(seen.get(), 2);
        s.window.destroy();
    });
}

/// Children added, removed and moved from a child's allocation (or drawing): not while
/// the pass places the children (they would move under it), but right after it, in the
/// order asked, as if asked then.
fn check_child_changes(in_drawing: bool) {
    let s = Setup::new();
    let (a, b) = (block(80, 60), block(80, 60));
    let during = Rc::new(Cell::new(None));
    let given = Rc::new(RefCell::new(None));
    let (layout, area, gone, d, g) = (s.layout.clone(), s.area.clone(), s.blocks[0].clone(), during.clone(), given.clone());
    let (a2, b2) = (a.clone(), b.clone());
    let change = move || {
        // The item is there at once (an arrival set for it goes with it).
        g.replace(layout.append(&a2, ChildLayout::default()));
        layout.insert(&b2, 1, ChildLayout::default());
        layout.remove(&gone);
        layout.move_to(&area, 2);
        // Nothing has changed yet.
        d.set(Some(layout.layout_children().len()));
    };
    if in_drawing {
        s.in_drawing(change);
    } else {
        s.in_allocation(change);
    }
    assert_eq!(during.get(), Some(6), "changed while the children were placed or drawn");
    wait_for("settled", || !s.layout.is_animating());
    let children = s.children();
    // [area, b0..b4] + a → [area, b, b0, ..] → b0 goes → area to 2: [b, b1, area, ..].
    assert_eq!(children.len(), 7);
    assert_eq!(children[0], b);
    assert_eq!(children[1], s.blocks[1]);
    assert_eq!(children[2], s.area.upcast_ref::<gtk::Widget>().clone());
    assert_eq!(children.last(), Some(&a));
    assert!(!children.contains(&s.blocks[0]));
    let given = given.borrow().clone().expect("an item for the child added");
    assert_eq!(given.child(), Some(a.clone()));
    assert_eq!(s.layout.item_for(&a), Some(given));
    s.window.destroy();
}

#[test]
fn child_changes_from_a_childs_allocation() {
    on_gtk(|| {
        if animations() {
            check_child_changes(false);
        }
    });
}

#[test]
fn child_changes_from_a_childs_drawing() {
    on_gtk(|| {
        if animations() {
            check_child_changes(true);
        }
    });
}

/// A child taken out of one container and given to another from inside the first one's
/// layout pass: it moves (after the pass), and the rest of the order holds.
#[test]
fn a_child_moved_to_another_container_from_its_allocation() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let s = Setup::new();
        let other = AnimatedContainer::new();
        let window = gtk::Window::builder().child(&other).default_width(300).default_height(200).build();
        window.present();
        wait_for("shown", || other.width() > 0);
        let (layout, o, w, x) = (s.layout.clone(), other.clone(), s.blocks[1].clone(), s.blocks[2].clone());
        let moved = Rc::new(RefCell::new(None));
        let m = moved.clone();
        s.in_allocation(move || {
            layout.remove(&w);
            // Still in the first container's item until right after the pass: no item yet.
            assert_eq!(o.append(&w, ChildLayout::default()), None);
            m.replace(Some(layout.move_child_to(&x, &o, -1)));
        });
        wait_for("moved", || other.layout_children().len() == 2);
        assert_eq!(other.layout_children(), vec![s.blocks[1].clone(), s.blocks[2].clone()]);
        assert_eq!(s.children().len(), 4);
        assert_eq!(moved.borrow().clone(), Some(None), "move_child_to gives no item while it waits");
        window.destroy();
        s.window.destroy();
    });
}

/// The filter, the sort, a span, the layout's settings and the layout itself changed from
/// a child's allocation: right after the pass.
#[test]
fn layout_changes_from_a_childs_allocation() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let s = Setup::new();
        let (layout, tiles, area, hidden) = (s.layout.clone(), s.tiles.clone(), s.area.clone(), s.blocks[3].clone());
        s.in_allocation(move || {
            layout.set_filter_func(move |i| i.child().as_ref() != Some(&hidden));
            layout.set_child_layout(&area, ChildLayout { columns: 2, ..ChildLayout::default() });
            tiles.set_columns(4);
            layout.invalidate_sort();
            layout.set_reorderable(false);
        });
        wait_for("settled", || !s.layout.is_animating());
        assert!(s.layout.item_for(&s.blocks[3]).unwrap().is_filtered_out());
        assert_eq!(s.layout.child_layout(&s.area).map(|l| l.columns), Some(2));
        assert_eq!(s.tiles.columns(), 4);
        // The layout swapped from inside a pass: right after it.
        let (layout, strip) = (s.layout.clone(), TabStripLayout::new());
        let st = strip.clone();
        s.in_allocation(move || {
            layout.set_layout(st.upcast_ref::<AnimatedLayoutManager>());
            assert_ne!(layout.layout(), *st.upcast_ref::<AnimatedLayoutManager>());
        });
        wait_for("the new layout", || s.layout.layout() == *strip.upcast_ref::<AnimatedLayoutManager>());
        s.window.destroy();
    });
}

/// A bound model changed from a child's allocation: the container follows right after,
/// as the model was then (also when it changes again before that).
#[test]
fn model_changes_from_a_childs_allocation() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let store = gio::ListStore::new::<gtk::StringObject>();
        for n in 0..4 {
            store.append(&gtk::StringObject::new(&n.to_string()));
        }
        let layout = AnimatedContainer::new();
        let probe: Probe = Rc::default();
        let p = probe.clone();
        layout.bind_model(Some(&store), move |object| {
            let text = object.downcast_ref::<gtk::StringObject>().unwrap().string();
            if text == "0" {
                let area = gtk::DrawingArea::builder().content_width(80).content_height(60).build();
                let p = p.clone();
                area.connect_resize(move |_, _, _| {
                    let job = p.borrow_mut().take();
                    if let Some(job) = job {
                        job();
                    }
                });
                area.upcast()
            } else {
                gtk::Label::new(Some(&text)).upcast()
            }
        });
        let window = gtk::Window::builder().child(&layout).default_width(600).default_height(400).build();
        window.present();
        wait_for("settled", || layout.width() > 0 && !layout.is_animating());
        let ran = Rc::new(Cell::new(false));
        let (st, r) = (store.clone(), ran.clone());
        probe.replace(Some(Box::new(move || {
            st.append(&gtk::StringObject::new("4"));
            st.remove(1);
            st.insert(0, &gtk::StringObject::new("5"));
            st.append(&gtk::StringObject::new("6"));
            r.set(true);
        })));
        layout.layout().downcast::<TileLayout>().unwrap().set_columns(2);
        wait_for("the probe's allocation", || ran.get());
        wait_for("settled", || !layout.is_animating() && layout.layout_children().len() == 6);
        let shown: Vec<String> = layout
            .layout_children()
            .iter()
            .map(|w| w.downcast_ref::<gtk::Label>().map_or_else(|| "0".to_string(), |l| l.text().to_string()))
            .collect();
        assert_eq!(shown, ["5", "0", "2", "3", "4", "6"]);
        window.destroy();
    });
}

/// The selection, overlays, scrolling, a drop and scripted input from a child's drawing:
/// no double borrow, and what changes the children waits for the frame.
#[test]
fn other_calls_from_a_childs_drawing() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let s = Setup::new();
        let overlay = gtk::Label::new(Some("over"));
        let stand_in = Rc::new(RefCell::new(None));
        let (layout, area, o, si) = (s.layout.clone(), s.area.clone(), overlay.clone(), stand_in.clone());
        s.in_drawing(move || {
            layout.select_child(&area);
            layout.add_overlay(&o);
            layout.scroll_to(&area);
            si.replace(Some(layout.begin_drop(&block(80, 60), 10.0, 10.0, (5.0, 5.0))));
            layout.drop_motion(20.0, 20.0);
            layout.script_click(5.0, 5.0, 1, gtk::gdk::ModifierType::empty());
            layout.set_pinned(&area, Some((3.0, 3.0)));
            layout.set_pinned(&area, None);
            layout.unselect_all();
            layout.select_all();
        });
        assert_eq!(stand_in.borrow().clone(), Some(None), "begin_drop makes no stand-in while it waits");
        assert_eq!(overlay.parent(), Some(s.layout.clone().upcast()));
        let (layout, o) = (s.layout.clone(), overlay.clone());
        s.in_drawing(move || {
            layout.cancel_drop();
            layout.remove_overlay(&o);
        });
        assert_eq!(overlay.parent(), None);
        wait_for("settled", || !s.layout.is_animating());
        assert!(s.layout.drop_children().is_empty());
        assert_eq!(s.children().len(), 6);
        s.window.destroy();
    });
}

/// A transition between two stack pages, `area` drawn inside the target, which runs what
/// is put in the probe from its next drawing (as the layer records it when the flight
/// takes off).
struct Flight {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    tile: SharedElement,
    hero: SharedElement,
    probe: Probe,
}

impl Flight {
    fn new() -> Flight {
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::Crossfade).transition_duration(150).build();
        let tile = SharedElement::new("photo");
        tile.set_child(Some(&block(120, 90)));
        tile.set_halign(gtk::Align::Start);
        tile.set_valign(gtk::Align::Start);
        stack.add_named(&tile, Some("grid"));
        let probe: Probe = Rc::default();
        let area = gtk::DrawingArea::builder().content_width(200).content_height(300).build();
        let p = probe.clone();
        area.set_draw_func(move |_, cr, w, h| {
            let job = p.borrow_mut().take();
            if let Some(job) = job {
                job();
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
        Flight { window, layer, stack, tile, hero, probe }
    }

    /// Begins a transition to the detail page, runs `f` with it from the target's first
    /// drawing (inside the layer's frame), and waits for it to end: where it ended.
    fn run(&self, f: impl FnOnce(&SharedTransition) + 'static) -> (SharedTransition, bool) {
        let t = self.layer.begin_transition();
        let ended = Rc::new(Cell::new(None));
        let e = ended.clone();
        t.connect_finished(move |_, committed| e.set(Some(committed)));
        let ran = Rc::new(Cell::new(false));
        let (r, tt) = (ran.clone(), t.clone());
        self.probe.replace(Some(Box::new(move || {
            f(&tt);
            r.set(true);
        })));
        self.stack.set_visible_child_name("detail");
        wait_for("the target's drawing", || ran.get());
        wait_for("the end", || ended.get().is_some());
        frames(&self.layer, 2);
        (t, ended.get().unwrap())
    }

    fn back(&self) {
        self.stack.set_visible_child_name("grid");
        wait_for("back", || self.tile.is_mapped());
        frames(&self.layer, 4);
    }
}

/// `finish` back to the sources from a drawing inside the target: made right after the
/// frame, it ends where a `finish` made outside ends (back at the sources), and the
/// reads in between answer.
#[test]
fn transition_finished_from_a_drawing_inside_the_target() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let f = Flight::new();
        let read = Rc::new(Cell::new(false));
        let (layer, r) = (f.layer.clone(), read.clone());
        let (t, committed) = f.run(move |t| {
            t.finish(false, 0.0);
            // Not yet: right after the frame.
            assert!(!t.is_finished());
            let _ = (t.progress(), t.keys(), t.curve(), t.follows_navigation(), t.follows_dialog(), t.layer());
            let _ = (layer.navigation_view(), layer.n_shared_elements("photo"), layer.shared_flights(), layer.shared_ticking());
            let _ = (layer.shared_picture_counts(), layer.n_flights(), layer.postpone_timeout(), layer.fallback());
            r.set(true);
        });
        assert!(read.get());
        assert!(!committed, "finished back at the sources");
        // (A spring ends within its precision of where it goes.)
        assert!(t.progress() < 0.01, "{}", t.progress());
        // The same call outside a drawing ends the same way.
        f.back();
        let t = f.layer.begin_transition();
        let ended = Rc::new(Cell::new(None));
        let e = ended.clone();
        t.connect_finished(move |_, committed| e.set(Some(committed)));
        f.stack.set_visible_child_name("detail");
        frames(&f.layer, 2);
        t.finish(false, 0.0);
        wait_for("the end", || ended.get().is_some());
        assert_eq!(ended.get(), Some(false));
        assert!(t.progress() < 0.01, "{}", t.progress());
        f.window.destroy();
    });
}

/// `skip` and `seek` from a drawing inside the target: made right after the frame.
#[test]
fn transition_skipped_and_sought_from_a_drawing_inside_the_target() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let f = Flight::new();
        let (t, committed) = f.run(|t| t.skip());
        assert!(committed && t.is_finished());
        assert_eq!(t.progress(), 1.0);
        f.back();
        let sought = Rc::new(RefCell::new(None));
        let s = sought.clone();
        let t = f.layer.begin_transition();
        f.probe.replace(Some(Box::new(move || {
            if let Some(t) = s.borrow().as_ref() {
                SharedTransition::seek(t, 0.4);
            }
        })));
        sought.replace(Some(t.clone()));
        f.stack.set_visible_child_name("detail");
        wait_for("sought", || (t.progress() - 0.4).abs() < 1e-9);
        frames(&f.layer, 3);
        assert!((t.progress() - 0.4).abs() < 1e-9, "held where it was sought: {}", t.progress());
        let ended = Rc::new(Cell::new(None));
        let e = ended.clone();
        t.connect_finished(move |_, committed| e.set(Some(committed)));
        t.finish(true, 0.0);
        wait_for("the end", || ended.get().is_some());
        assert_eq!(ended.get(), Some(true));
        f.window.destroy();
    });
}

/// From a drawing inside the target: a transition begun there is over at once (what is
/// shown can't be captured inside the frame), the navigation view set there is followed
/// from right after, and an element's key changed there (and a box registered and dropped)
/// is registered right after.
#[test]
fn layer_calls_from_a_drawing_inside_the_target() {
    on_gtk(|| {
        if !animations() {
            return;
        }
        let f = Flight::new();
        let inner = Rc::new(RefCell::new(None));
        let (layer, hero, i) = (f.layer.clone(), f.hero.clone(), inner.clone());
        let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
        let v = view.clone();
        // (The target's key changes in flight: where it ends doesn't matter here.)
        let _ = f.run(move |_| {
            let t = layer.begin_transition_for(["photo"]);
            let ended = Rc::new(Cell::new(None));
            let e = ended.clone();
            t.connect_finished(move |_, committed| e.set(Some(committed)));
            i.replace(Some((t, ended)));
            layer.set_navigation_view(Some(&v));
            hero.set_shared_key(Some("other"));
            let bounds = layer.register_bounds("box", &v, gtk_smth::Rect::new(0.0, 0.0, 10.0, 10.0), None);
            drop(bounds);
        });
        let (inner_t, inner_ended) = inner.borrow().clone().expect("begun");
        wait_for("the inner one's end", || inner_ended.get().is_some());
        assert!(inner_t.is_finished() && inner_t.keys().is_empty());
        assert_eq!(f.layer.navigation_view(), Some(view.clone().upcast()));
        assert_eq!(f.layer.n_shared_elements("other"), 1);
        assert_eq!(f.layer.n_shared_elements("box"), 0);
        f.layer.clear_navigation_view();
        f.window.destroy();
    });
}
