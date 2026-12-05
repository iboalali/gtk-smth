//! Shared elements on a canvas: a box of a widget that draws itself, registered with
//! `TransitionLayer::register_bounds`, as the source and as the target of a flight (to
//! and from a `SharedElement` on another `GtkStack` page), as one content and as a
//! container transform; `element-hidden` while it flies and after; moved on the canvas
//! in the middle of a flight; without a drawing (a place); in a scrolled window (cut
//! off); interrupted; the handle dropped mid-flight; reduced motion and animations off;
//! the boxes' accessible objects (the tree under the canvas, role, label, bounds, the
//! current box after a flight).
//! GTK runs on the main thread, so this test has its own `main` (`harness = false`).
//! Without a display it is skipped; it fails on any GTK warning or critical.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, glib, glib::translate::*, graphene, gsk, prelude::*};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{Rect, SharedBounds, SharedElement, SharedKey, SharedMode, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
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

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

fn settings() -> gtk::Settings {
    gtk::Settings::default().unwrap()
}

const RED: (f32, f32, f32) = (0.9, 0.1, 0.1);

/// A red rounded square of `size`, as a canvas item is drawn.
fn drawing(size: f64) -> gsk::RenderNode {
    let snapshot = gtk::Snapshot::new();
    let shape = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, size as f32, size as f32), 10.0);
    snapshot.push_rounded_clip(&shape);
    snapshot.append_color(&gdk::RGBA::new(RED.0, RED.1, RED.2, 1.0), shape.bounds());
    snapshot.pop();
    snapshot.to_node().expect("a drawing")
}

/// A window with a layer around a stack: a canvas page (a drawing area, 60 px below the
/// top, that draws one red square at `item` unless it is hidden) and a detail page with
/// a large element under the key `box`.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    canvas: gtk::DrawingArea,
    scrolled: gtk::ScrolledWindow,
    hero: SharedElement,
    /// Where the canvas draws its item (canvas coordinates).
    item: Rc<Cell<Rect>>,
    /// The canvas leaves the item out.
    skip: Rc<Cell<bool>>,
    /// What `element-hidden` said, in order.
    told: Rc<RefCell<Vec<(SharedKey, bool)>>>,
}

impl Scene {
    fn new() -> Scene {
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).hexpand(true).vexpand(true).build();
        let item = Rc::new(Cell::new(Rect::new(80.0, 100.0, 64.0, 64.0)));
        let skip = Rc::new(Cell::new(false));
        let canvas = gtk::DrawingArea::builder().content_width(500).content_height(900).build();
        let (i, k) = (item.clone(), skip.clone());
        canvas.set_draw_func(move |_, cr, _, _| {
            cr.set_source_rgb(0.95, 0.95, 0.95);
            let _ = cr.paint();
            if !k.get() {
                let r = i.get();
                cr.set_source_rgb(RED.0 as f64, RED.1 as f64, RED.2 as f64);
                cr.rectangle(r.x, r.y, r.w, r.h);
                let _ = cr.fill();
            }
        });
        let scrolled = gtk::ScrolledWindow::builder().child(&canvas).vexpand(true).build();
        let page = gtk::Box::new(gtk::Orientation::Vertical, 0);
        page.append(&gtk::Label::builder().label("A canvas").height_request(60).build());
        page.append(&scrolled);
        stack.add_named(&page, Some("canvas"));
        let hero = SharedElement::new("box");
        let area = gtk::DrawingArea::builder().content_width(300).content_height(300).build();
        area.set_draw_func(|_, cr, w, h| {
            cr.set_source_rgb(0.1, 0.2, 0.9);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
        });
        hero.set_child(Some(area));
        hero.set_halign(gtk::Align::Center);
        hero.set_valign(gtk::Align::Center);
        stack.add_named(&hero, Some("detail"));
        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(600).default_height(500).build();
        window.present();
        wait_for("shown", || canvas.is_mapped() && canvas.width() > 0);
        frames(&layer, 2);
        let told: Rc<RefCell<Vec<(SharedKey, bool)>>> = Rc::default();
        let (t, k, c) = (told.clone(), skip.clone(), canvas.clone());
        layer.connect_element_hidden(move |_, key, hidden| {
            t.borrow_mut().push((key.clone(), hidden));
            // What a canvas does: leave the item out, and draw again.
            k.set(hidden);
            c.queue_draw();
        });
        Scene { window, layer, stack, canvas, scrolled, hero, item, skip, told }
    }

    /// The canvas's item as one end of `box`.
    fn register(&self, with_drawing: bool) -> SharedBounds {
        let r = self.item.get();
        let node = drawing(r.w);
        self.layer.register_bounds("box", &self.canvas, r, with_drawing.then_some(&node))
    }

    /// Where the item is in the layer, now.
    fn item_rect(&self) -> Rect {
        let r = self.item.get();
        let m = self.canvas.compute_transform(&self.layer).expect("transform");
        let b = m.transform_bounds(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32));
        Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
    }

    fn go(&self, page: &str) {
        self.layer.begin_transition();
        self.stack.set_visible_child_name(page);
        frames(&self.layer, 1);
    }

    fn flight(&self) -> FlightInfo {
        let flights = self.layer.shared_flights();
        assert_eq!(flights.len(), 1, "one flight: {flights:?}");
        flights[0].clone()
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
    }

    fn told(&self) -> Vec<bool> {
        self.told.borrow().iter().map(|(_, hidden)| *hidden).collect()
    }
}

fn the_canvas_as_source_and_target() {
    let s = Scene::new();
    let item = s.register(true);
    assert_eq!(item.key(), SharedKey::name("box"));
    assert_eq!(s.layer.n_shared_elements("box"), 1, "registered and shown");
    let from = s.item_rect();
    assert!(from.y > 100.0, "below the label: {from:?}");
    // To the page: from the item's box, which the canvas leaves out meanwhile.
    s.go("detail");
    let f = s.flight();
    assert!(close(f.source, from, 0.5), "from the item: {f:?} vs {from:?}");
    assert!(close(f.rect, from, 2.0), "starts in its box: {f:?}");
    assert!(item.is_hidden() && s.skip.get(), "the canvas leaves it out");
    assert_eq!(s.told(), [true]);
    s.landed();
    assert!(!item.is_hidden() && !s.skip.get());
    assert_eq!(s.told(), [true, false], "and draws it again when it has landed");
    let hero = bounds(&s.hero, &s.layer);

    // Back: into the item's box, with the page's content (the larger end's).
    s.told.borrow_mut().clear();
    s.go("canvas");
    let f = s.flight();
    assert!(close(f.source, hero, 0.5) && close(f.target.unwrap(), from, 0.5), "into the item: {f:?}");
    assert!(s.skip.get(), "the canvas leaves the item out while it flies in");
    frames(&s.layer, 3);
    let f = s.flight();
    assert!(f.rect.w < hero.w - 2.0 && f.rect.w > from.w + 2.0, "on its way: {f:?}");
    // The item moves on the canvas: the flight follows.
    let moved = Rect::new(200.0, 140.0, 64.0, 64.0);
    s.item.set(moved);
    item.update(moved, Some(&drawing(64.0)));
    frames(&s.layer, 2);
    let to = s.flight().target.unwrap();
    assert!(close(to, s.item_rect(), 0.5), "to where it is now: {to:?} vs {:?}", s.item_rect());
    s.landed();
    assert!(!s.skip.get() && !item.is_hidden());
    assert_eq!(s.told(), [true, false]);
    s.window.destroy();
}

fn a_canvas_box_as_a_container() {
    let s = Scene::new();
    let item = s.register(true);
    item.element().set_mode(SharedMode::Bounds);
    item.element().set_radius(10.0);
    s.hero.set_mode(SharedMode::Bounds);
    s.go("detail");
    let f = s.flight();
    assert!(f.bounds, "a container transform: {f:?}");
    frames(&s.layer, 4);
    assert!(s.flight().openness > 0.0);
    s.landed();
    s.go("canvas");
    assert!(s.flight().bounds);
    s.landed();
    assert!(!s.skip.get());
    s.window.destroy();
}

fn a_box_without_a_drawing_is_a_place() {
    let s = Scene::new();
    let _item = s.register(false);
    s.go("detail");
    // From the box, with the page's content (the box has none of its own).
    let f = s.flight();
    assert!(close(f.source, s.item_rect(), 0.5), "{f:?}");
    s.landed();
    s.go("canvas");
    let f = s.flight();
    assert!(close(f.target.unwrap(), s.item_rect(), 0.5), "{f:?}");
    s.landed();
    s.window.destroy();
}

fn scrolled_cut_off_and_dropped() {
    // The canvas is scrolled so the item is half under the top of its scrolled window:
    // the flight is cut off there on the way in.
    let s = Scene::new();
    let item = s.register(true);
    s.go("detail");
    s.landed();
    s.scrolled.vadjustment().set_value(132.0);
    frames(&s.layer, 2);
    let view = bounds(&s.scrolled, &s.layer);
    s.go("canvas");
    frames(&s.layer, 1);
    let to = s.flight().target.unwrap();
    assert!(to.y < view.y && to.y + to.h > view.y, "half under the edge: {to:?} vs {view:?}");
    wait_for("nearly there", || s.layer.shared_flights().first().is_none_or(|f| f.progress > 0.9));
    if let Some(f) = s.layer.shared_flights().first() {
        let clip = f.clip.expect("cut off");
        assert!((clip.y - view.y).abs() < 20.0, "by the scrolled window: {clip:?} vs {view:?}");
    }
    s.landed();
    s.scrolled.vadjustment().set_value(0.0);
    frames(&s.layer, 2);

    // Taken away in the middle of a flight to it: the flight goes on to where it was
    // going, and nothing is left hidden.
    s.go("detail");
    s.landed();
    s.go("canvas");
    frames(&s.layer, 2);
    drop(item);
    assert_eq!(s.layer.n_shared_elements("box"), 0);
    s.landed();
    assert!(!s.hero.is_hidden_in_place());
    s.window.destroy();
}

fn interrupted() {
    // Back in the middle of the way to the page: it turns around from where it is.
    let s = Scene::new();
    let _item = s.register(true);
    s.go("detail");
    frames(&s.layer, 3);
    let before = s.flight().rect;
    s.go("canvas");
    let f = s.flight();
    assert!(close(f.rect, before, 30.0), "from where it was: {f:?} vs {before:?}");
    s.landed();
    assert!(!s.skip.get());
    assert_eq!(s.told().last(), Some(&false));
    s.window.destroy();
}

fn reduced_motion_and_off() {
    let s = Scene::new();
    let _item = s.register(true);
    let pspec = settings().find_property("gtk-interface-reduced-motion");
    if let Some(pspec) = &pspec {
        // Reduced: nothing flies; both ends fade in place (the canvas leaves the item to
        // the layer while it fades out).
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings().set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        s.go("detail");
        let f = s.flight();
        assert!(f.crossfade && close(f.rect, f.source, 0.5), "in place: {f:?}");
        s.landed();
        assert!(!s.skip.get());
        settings().set_property_from_value("gtk-interface-reduced-motion", &class.to_value(0).unwrap());
        s.stack.set_visible_child_name("canvas");
        frames(&s.layer, 2);
    }
    // Off: nothing at all, and the canvas is never told to leave it out.
    s.told.borrow_mut().clear();
    settings().set_gtk_enable_animations(false);
    s.go("detail");
    assert!(s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    assert!(s.told().is_empty() && !s.skip.get());
    settings().set_gtk_enable_animations(true);
    s.window.destroy();
}

/// What GTK's test API says of `property` on `accessible` against `want` (`None`: as wanted).
fn check_label(accessible: &gtk::Accessible, want: &str) -> Option<String> {
    let want = std::ffi::CString::new(want).unwrap();
    // SAFETY: a label property takes one string; the result is ours to free.
    unsafe {
        let message = gtk::ffi::gtk_test_accessible_check_property(accessible.to_glib_none().0, gtk::ffi::GTK_ACCESSIBLE_PROPERTY_LABEL, want.as_ptr());
        (!message.is_null()).then(|| glib::GString::from_glib_full(message).to_string())
    }
}

/// The accessible children of `accessible`, in order.
fn children(accessible: &gtk::Accessible) -> Vec<gtk::Accessible> {
    let mut out = Vec::new();
    let mut next = accessible.first_accessible_child();
    while let Some(child) = next {
        next = child.next_accessible_sibling();
        out.push(child);
    }
    out
}

/// The boxes of a canvas for assistive technology: one group under the canvas, a child
/// per box in the order they were registered, a role, the label the app gave, its box as
/// its bounds (following it when it moves), the current box after a flight, and all of
/// it gone with the last box.
fn accessible_boxes() {
    let s = Scene::new();
    let item = s.register(true);
    let other = s.layer.register_bounds("other", &s.canvas, Rect::new(300.0, 40.0, 50.0, 30.5), None);
    item.accessible().update_property(&[gtk::accessible::Property::Label("Red square")]);
    other.set_accessible_role(gtk::AccessibleRole::Img);
    assert_eq!(item.accessible_role(), gtk::AccessibleRole::Button, "a button unless told");
    assert_eq!(other.accessible_role(), gtk::AccessibleRole::Img);

    let canvas: gtk::Accessible = s.canvas.clone().upcast();
    let groups = children(&canvas);
    assert_eq!(groups.len(), 1, "one child of the canvas: {groups:?}");
    let group = &groups[0];
    assert_eq!(group.accessible_role(), gtk::AccessibleRole::Group);
    let group_widget = group.downcast_ref::<gtk::Widget>().expect("a widget");
    assert!(!group_widget.is_child_visible() && !group_widget.can_focus() && !group_widget.can_target(), "never shown, focused or hit");
    assert_eq!(group.bounds(), Some((0, 0, s.canvas.width(), s.canvas.height())), "all of the canvas");
    assert_eq!(children(group), [item.accessible(), other.accessible()], "the boxes, in order");
    assert_eq!(item.accessible().accessible_parent().as_ref(), Some(group));
    assert_eq!(item.accessible().accessible_role(), gtk::AccessibleRole::Button);
    assert_eq!(other.accessible().accessible_role(), gtk::AccessibleRole::Img);
    assert_eq!(check_label(&item.accessible(), "Red square"), None);
    assert_eq!(item.accessible().bounds(), Some((80, 100, 64, 64)));
    assert_eq!(other.accessible().bounds(), Some((300, 40, 50, 31)), "whole pixels around it");
    // (The canvas draws nothing more for it.)
    assert!(s.canvas.first_child().is_some_and(|c| c.upcast_ref::<gtk::Accessible>() == group) && s.canvas.first_child() == s.canvas.last_child());

    // It follows the box.
    let moved = Rect::new(120.0, 90.0, 64.0, 64.0);
    s.item.set(moved);
    item.update(moved, Some(&drawing(64.0)));
    assert_eq!(item.accessible().bounds(), Some((120, 90, 64, 64)));

    // The role can change once it is in the tree (its context is made again).
    other.set_accessible_role(gtk::AccessibleRole::Button);
    assert_eq!(other.accessible().accessible_role(), gtk::AccessibleRole::Button);
    assert_eq!(children(group), [item.accessible(), other.accessible()]);

    // A flight from a box makes it the current one; one at a time.
    other.set_current(true);
    assert!(other.is_current() && !item.is_current());
    s.canvas.set_focusable(true);
    s.canvas.grab_focus();
    s.go("detail");
    assert!(item.is_current() && !other.is_current(), "the box it opened from");
    s.landed();
    s.go("canvas");
    s.landed();
    s.canvas.grab_focus();
    assert!(item.is_current(), "still the one the user is on");
    assert!(s.canvas.is_focus(), "the canvas has the focus");

    // Taken away: the box goes, then the group with the last one.
    drop(item);
    assert_eq!(children(group), [other.accessible()]);
    drop(other);
    assert!(s.canvas.first_child().is_none() && children(&canvas).is_empty(), "nothing left under the canvas");
    // And back with a new box.
    let again = s.register(false);
    assert_eq!(children(&children(&canvas)[0]), [again.accessible()]);
    drop(again);
    s.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the shared element canvas tests");
        return;
    }
    if !settings().is_gtk_enable_animations() {
        println!("animations are off: skipping the shared element canvas tests");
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
    let tests: [(&str, fn()); 6] = [
        ("the_canvas_as_source_and_target", the_canvas_as_source_and_target),
        ("a_canvas_box_as_a_container", a_canvas_box_as_a_container),
        ("a_box_without_a_drawing_is_a_place", a_box_without_a_drawing_is_a_place),
        ("scrolled_cut_off_and_dropped", scrolled_cut_off_and_dropped),
        ("interrupted", interrupted),
        ("accessible_boxes", accessible_boxes),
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
