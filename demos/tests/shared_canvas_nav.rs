//! A box of a canvas (`TransitionLayer::register_bounds`) on a real `AdwNavigationView`
//! the layer follows: a push opens it into the page's element and a pop closes the page
//! into it, in step with the page in every frame (as a plain flight and as a container
//! transform, left to right and right to left); the canvas leaves the box out while the
//! layer draws it (checked on the pixels) and gets `element-hidden` for it; a box that
//! moved while the page was open, or moves on the way back, is followed; a push turned
//! around ends at the box; a box taken away while the page is open is flown to nowhere;
//! reduced motion and animations off fly nothing. GTK runs on the main thread, so this
//! test has its own `main` (`harness = false`). Without a display it is skipped; it
//! fails on any GTK warning or critical.
//!
//! A swipe needs a real pointer: `demos/scripts/drive-springs.py` does that in the
//! headless session, on the springs demo.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, glib, graphene, gsk};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{Rect, SharedBounds, SharedElement, SharedMode, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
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

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

/// What the layer draws now, as pixels (premultiplied BGRA) in its own coordinates.
fn pixels(layer: &TransitionLayer) -> impl Fn(f64, f64) -> [u8; 4] {
    let parent = layer.parent().expect("in a window");
    let window = layer.root().and_downcast::<gtk::Window>().expect("a window");
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("something drawn");
    let bounds = layer.compute_bounds(&parent).expect("bounds");
    let texture = window.renderer().expect("a renderer").render_texture(node, Some(&bounds));
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0; width * height * 4];
    texture.download(&mut data, width * 4);
    move |x: f64, y: f64| {
        let n = ((y as usize).min(height - 1) * width + (x as usize).min(width - 1)) * 4;
        [data[n], data[n + 1], data[n + 2], data[n + 3]]
    }
}

/// How far `page` is slid from its resting place in `view`.
fn slide(page: &impl IsA<gtk::Widget>, view: &impl IsA<gtk::Widget>) -> f64 {
    page.as_ref().compute_point(view.as_ref(), &graphene::Point::zero()).map_or(0.0, |p| p.x() as f64)
}

/// The red of the box (BGRA, opaque).
const RED: [u8; 4] = [0, 0, 255, 255];

fn red_square(side: f64) -> gsk::RenderNode {
    let snapshot = gtk::Snapshot::new();
    let shape = gsk::RoundedRect::from_rect(graphene::Rect::new(0.0, 0.0, side as f32, side as f32), 8.0);
    snapshot.push_rounded_clip(&shape);
    snapshot.append_color(&gdk::RGBA::RED, shape.bounds());
    snapshot.pop();
    snapshot.to_node().expect("drawn")
}

/// A window with a layer around a navigation view: a root page that is a canvas
/// (a drawing area on white) with one red box drawn by itself, registered as `item`, and
/// a detail page with a large hero, an element with the key `item`.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    view: adw::NavigationView,
    detail: adw::NavigationPage,
    canvas: gtk::DrawingArea,
    /// Where the box is on the canvas (canvas coordinates).
    at: Rc<Cell<Rect>>,
    handle: Rc<RefCell<Option<SharedBounds>>>,
    /// Whether the canvas's last draw drew the box.
    drawn: Rc<Cell<bool>>,
    /// What `element-hidden` said, in order.
    told: Rc<RefCell<Vec<bool>>>,
    hero: SharedElement,
    hero_rect: Rect,
    finished: Rc<Cell<(u32, u32)>>,
}

impl Scene {
    fn new(mode: SharedMode) -> Scene {
        let at = Rc::new(Cell::new(Rect::new(40.0, 60.0, 64.0, 64.0)));
        let drawn = Rc::new(Cell::new(false));
        let canvas = gtk::DrawingArea::builder().hexpand(true).vexpand(true).build();
        let root = adw::NavigationPage::builder().title("Canvas").tag("canvas").child(&canvas).build();

        let hero = SharedElement::new("item");
        let content = gtk::Box::builder().height_request(300).hexpand(true).css_classes(["card"]).build();
        hero.set_child(Some(content));
        hero.set_valign(gtk::Align::End);
        hero.set_margin_start(200);
        hero.set_margin_bottom(20);
        hero.set_mode(mode);
        let detail = adw::NavigationPage::builder().title("Item").tag("detail").child(&hero).build();

        let view = adw::NavigationView::new();
        view.add(&root);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&view));
        layer.set_navigation_view(Some(&view));
        let handle = layer.register_bounds("item", &canvas, at.get(), Some(&red_square(64.0)));
        handle.element().set_mode(mode);
        handle.element().set_radius(8.0);
        let handle = Rc::new(RefCell::new(Some(handle)));

        let window = gtk::Window::builder().child(&layer).default_width(700).default_height(500).build();
        let told: Rc<RefCell<Vec<bool>>> = Rc::default();
        let s = Scene { window, layer, view, detail, canvas, at, handle, drawn, told, hero, hero_rect: Rect::default(), finished: Rc::default() };
        s.hook();
        s.window.present();
        wait_for("shown", || s.canvas.is_mapped() && s.canvas.width() > 0);
        frames(&s.layer, 2);
        assert!(s.drawn.get(), "the canvas draws the box");
        // The hero's resting place: measured once on its page, without an animation.
        s.view.set_animate_transitions(false);
        s.view.push(&s.detail);
        frames(&s.layer, 2);
        let hero_rect = bounds(&s.hero, &s.layer);
        s.view.pop();
        frames(&s.layer, 2);
        s.view.set_animate_transitions(true);
        assert!(s.layer.shared_flights().is_empty() && s.told.borrow().is_empty(), "a view that doesn't animate flies nothing");
        Scene { hero_rect, ..s }
    }

    fn hook(&self) {
        let (at, drawn, handle) = (self.at.clone(), self.drawn.clone(), self.handle.clone());
        let hidden = move || handle.borrow().as_ref().is_some_and(SharedBounds::is_hidden);
        self.canvas.set_draw_func(move |_, cr, w, h| {
            cr.set_source_rgb(1.0, 1.0, 1.0);
            cr.rectangle(0.0, 0.0, w as f64, h as f64);
            let _ = cr.fill();
            drawn.set(!hidden());
            if drawn.get() {
                let r = at.get();
                cr.set_source_rgb(1.0, 0.0, 0.0);
                cr.rectangle(r.x, r.y, r.w, r.h);
                let _ = cr.fill();
            }
        });
        let (told, canvas) = (self.told.clone(), self.canvas.clone());
        self.layer.connect_element_hidden(move |_, key, hidden| {
            assert_eq!(key.as_name(), Some("item"));
            told.borrow_mut().push(hidden);
            canvas.queue_draw();
        });
        let f = self.finished.clone();
        self.layer.connect_transition_finished(move |_, _, committed| {
            let (yes, no) = f.get();
            f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        });
    }

    /// Where the box is now (layer coordinates).
    fn box_rect(&self) -> Rect {
        let r = self.at.get();
        let p = self.canvas.compute_point(&self.layer, &graphene::Point::new(r.x as f32, r.y as f32)).expect("on the canvas");
        Rect::new(p.x() as f64, p.y() as f64, r.w, r.h)
    }

    /// Move the box on the canvas, and tell the layer.
    fn move_box(&self, to: Rect) {
        self.at.set(to);
        if let Some(handle) = self.handle.borrow().as_ref() {
            handle.update(to, Some(&red_square(to.w)));
        }
        self.canvas.queue_draw();
    }

    fn is_hidden(&self) -> bool {
        self.handle.borrow().as_ref().is_some_and(SharedBounds::is_hidden)
    }

    /// How much of the detail page the view shows.
    fn shown(&self) -> f64 {
        (1.0 - slide(&self.detail, &self.view).abs() / self.view.width() as f64).clamp(0.0, 1.0)
    }

    fn sliding(&self) -> bool {
        self.detail.is_mapped() && self.view.find_page("canvas").is_some_and(|p| p.is_mapped())
    }

    fn flight(&self) -> Option<FlightInfo> {
        self.layer.shared_flights().into_iter().find(|f| f.key.as_name() == Some("item"))
    }

    /// Draw frame after frame while the view is between its pages, giving each frame's
    /// flight and how much of the detail page was in.
    fn each_frame(&self, mut each: impl FnMut(FlightInfo, f64)) -> usize {
        let mut n = 0;
        loop {
            frames(&self.layer, 1);
            if !self.sliding() {
                return n;
            }
            let flight = self.flight().unwrap_or_else(|| panic!("frame {n}: the box flies while the pages slide"));
            each(flight, self.shown());
            n += 1;
            assert!(n < 600, "the view never finished");
        }
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
        assert!(!self.is_hidden() && !self.hero.is_in_flight() && !self.hero.is_hidden_in_place());
        if self.canvas.is_mapped() {
            assert!(self.drawn.get(), "the canvas draws the box again");
        }
    }
}

/// The box's end of a frame's flight: open, its source; closing, its target.
fn the_box_end(f: &FlightInfo, opening: bool) -> Rect {
    if opening { f.source } else { f.target.expect("a target") }
}

fn push_and_pop_follow_the_page() {
    for (mode, rtl) in [(SharedMode::Element, false), (SharedMode::Bounds, false), (SharedMode::Element, true), (SharedMode::Bounds, true)] {
        if rtl {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
        let s = Scene::new(mode);
        let from = s.box_rect();
        let look = s.hero.container();
        for opening in [true, false] {
            if opening {
                s.view.push(&s.detail);
            } else {
                s.view.pop();
            }
            let mut seen = Vec::new();
            let mut offsets = Vec::new();
            let n = s.each_frame(|f, shown| {
                // In step with the page, from the box's place (the page's slide taken
                // out of the hero's place) to the hero's, drawn by the layer and left
                // out by the canvas.
                assert_eq!(f.stage, "flying");
                let progress = if opening { shown } else { 1.0 - shown };
                assert!((f.progress - progress).abs() < 1e-9, "{mode:?} rtl {rtl}: progress {} with {shown} of the page in", f.progress);
                let want = if mode == SharedMode::Bounds { look.bounds(from, s.hero_rect, shown) } else { lerp(from, s.hero_rect, shown) };
                assert!(f.bounds == (mode == SharedMode::Bounds) && close(f.rect, want, 0.01), "{mode:?} rtl {rtl}: {:?}, not {want:?}, at {shown}", f.rect);
                assert!(close(the_box_end(&f, opening), from, 0.01), "{f:?}");
                assert!(s.is_hidden() && !s.drawn.get() && s.hero.is_hidden_in_place());
                seen.push(shown);
                offsets.push(slide(&s.detail, &s.view));
            });
            let ordered = if opening { seen.windows(2).all(|w| w[1] >= w[0]) } else { seen.windows(2).all(|w| w[1] <= w[0]) };
            assert!(n >= 5 && ordered, "{mode:?} rtl {rtl}: {seen:?}");
            if rtl {
                assert!(offsets.iter().all(|&o| o <= 0.0), "the page comes in from the other edge: {offsets:?}");
            }
            s.landed();
        }
        wait_for("told", || s.finished.get() == (2, 0));
        assert_eq!(*s.told.borrow(), [true, false, true, false], "element-hidden for each way");
        s.window.destroy();
        gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
    }
}

fn the_canvas_leaves_it_out() {
    let s = Scene::new(SharedMode::Element);
    let (cx, cy) = (s.box_rect().x + 32.0, s.box_rect().y + 32.0);
    assert_eq!(pixels(&s.layer)(cx, cy), RED, "the canvas draws the box");
    s.view.push(&s.detail);
    let mut checked = 0;
    s.each_frame(|f, _| {
        // Where the box was, once the flight has left it: the canvas's white.
        let away = cx < f.rect.x || cx > f.rect.x + f.rect.w || cy < f.rect.y || cy > f.rect.y + f.rect.h;
        if away && checked < 2 {
            let px = pixels(&s.layer)(cx, cy);
            assert!(px != RED && px[0] > 200, "the box is drawn on the canvas while it flies: {px:?}");
            checked += 1;
        }
    });
    assert!(checked > 0, "the flight never left the box's place");
    s.landed();
    s.view.pop();
    s.each_frame(|_, _| {});
    s.landed();
    assert_eq!(pixels(&s.layer)(cx, cy), RED, "drawn by the canvas again after landing");
    s.window.destroy();
}

fn the_box_moved_while_the_page_was_open() {
    for mode in [SharedMode::Element, SharedMode::Bounds] {
        let s = Scene::new(mode);
        s.view.push(&s.detail);
        s.each_frame(|_, _| {});
        s.landed();
        // Moved and larger while the page is open: the page closes into it there.
        s.move_box(Rect::new(420.0, 80.0, 96.0, 96.0));
        frames(&s.layer, 2);
        s.view.pop();
        let mut moved = false;
        s.each_frame(|f, shown| {
            assert!(close(f.target.unwrap(), s.box_rect(), 0.01), "{mode:?}: to {:?}, the box {:?}", f.target, s.box_rect());
            // And it moves again on the way back: the flight follows it.
            if !moved && shown < 0.6 {
                s.move_box(Rect::new(300.0, 200.0, 80.0, 80.0));
                moved = true;
            }
        });
        assert!(moved);
        s.landed();
        assert!(close(s.box_rect(), Rect::new(300.0, 200.0, 80.0, 80.0), 0.01));
        s.window.destroy();
    }
}

fn turned_around_it_ends_at_the_box() {
    for mode in [SharedMode::Element, SharedMode::Bounds] {
        let s = Scene::new(mode);
        let from = s.box_rect();
        s.view.push(&s.detail);
        let mut popped = false;
        let mut widths = Vec::new();
        s.each_frame(|f, shown| {
            widths.push(f.rect.w);
            if !popped && shown > 0.4 {
                s.view.pop();
                popped = true;
            }
        });
        assert!(popped);
        let largest = widths.iter().cloned().fold(0.0, f64::max);
        assert!(largest < s.hero_rect.w - 5.0, "{mode:?}: it never got to the page: {widths:?}");
        assert!((widths.last().unwrap() - from.w).abs() < 0.1 * (s.hero_rect.w - from.w), "{mode:?}: back near the box at the end: {widths:?}");
        s.landed();
        wait_for("told", || s.finished.get() == (0, 1));
        assert_eq!(*s.told.borrow(), [true, false]);
        assert_eq!(s.view.visible_page().and_then(|p| p.tag()).as_deref(), Some("canvas"));
        s.window.destroy();
    }
}

fn taken_away_while_the_page_is_open() {
    let s = Scene::new(SharedMode::Element);
    s.view.push(&s.detail);
    s.each_frame(|_, _| {});
    s.landed();
    // The canvas drops the item (and its handle) while the page is open: the page goes
    // back without a box to close into; nothing is left hidden.
    assert_eq!(s.layer.n_shared_elements("item"), 1, "the hero (the canvas isn't shown)");
    s.handle.borrow_mut().take();
    s.at.set(Rect::new(-100.0, -100.0, 1.0, 1.0));
    s.view.pop();
    loop {
        frames(&s.layer, 1);
        if !s.sliding() {
            break;
        }
        assert!(s.flight().is_none_or(|f| !f.to_place || f.lost), "it flies to a box that isn't there: {:?}", s.flight());
    }
    wait_for("landed", || s.layer.shared_flights().is_empty());
    assert!(!s.hero.is_in_flight() && !s.hero.is_hidden_in_place());
    frames(&s.layer, 2);
    assert_eq!(s.layer.n_shared_elements("item"), 0, "the box is gone from the canvas");
    s.window.destroy();
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let before = settings.property_value("gtk-interface-reduced-motion");
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        let s = Scene::new(SharedMode::Bounds);
        // libadwaita crossfades its pages: nothing flies, the canvas draws the box.
        s.view.push(&s.detail);
        let mut both = 0;
        loop {
            frames(&s.layer, 1);
            if !s.sliding() {
                break;
            }
            both += 1;
            assert!(s.layer.shared_flights().is_empty() && !s.is_hidden() && s.drawn.get());
        }
        assert!(both >= 1, "both pages are shown while they crossfade");
        frames(&s.layer, 2);
        assert!(s.told.borrow().is_empty());
        s.window.destroy();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let s = Scene::new(SharedMode::Bounds);
    s.view.push(&s.detail);
    frames(&s.layer, 3);
    assert!(s.layer.shared_flights().is_empty() && s.told.borrow().is_empty());
    assert!(s.hero.is_mapped() && !s.hero.is_hidden_in_place());
    s.view.pop();
    frames(&s.layer, 3);
    assert!(s.layer.shared_flights().is_empty() && s.told.borrow().is_empty() && s.drawn.get());
    s.window.destroy();
    settings.set_gtk_enable_animations(true);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the canvas navigation tests");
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
        ("push_and_pop_follow_the_page", push_and_pop_follow_the_page),
        ("the_canvas_leaves_it_out", the_canvas_leaves_it_out),
        ("the_box_moved_while_the_page_was_open", the_box_moved_while_the_page_was_open),
        ("turned_around_it_ends_at_the_box", turned_around_it_ends_at_the_box),
        ("taken_away_while_the_page_is_open", taken_away_while_the_page_is_open),
        // Last: it changes the motion settings, which reloads the theme (a theme the
        // test session can't find complains then).
        ("reduced_motion_and_off", reduced_motion_and_off),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        if name == "reduced_motion_and_off" {
            complaints.retain(|c| !c.contains("Theme parser error"));
        }
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
