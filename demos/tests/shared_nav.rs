//! Shared element transitions that follow a real `AdwNavigationView`
//! (`TransitionLayer:navigation-view`): the progress is the page's in every frame (push,
//! pop, right to left), a transition the view turns around ends at its source, a
//! postponed target is waited for and caught up with, the view going on to another page
//! mid-flight, `ride-page`, a container transform (`Bounds` mode) that opens with a
//! push, closes with a pop and is turned around in between, and takes the place of the
//! slide when it is the whole page (checked on the pixels), reduced motion and
//! animations off, keys of the app's own transitions, a collapsed
//! `AdwNavigationSplitView`, the self-check, and what the follower assumes about
//! libadwaita. GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped; it fails on any GTK warning or
//! critical.
//!
//! A swipe needs a real pointer: `demos/scripts/drive-gallery.py` does that in a
//! headless shell.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{glib, graphene};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{Rect, SharedElement, SharedMode, SharedTransition, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// A frame clock's last frame drawn: (counter, time).
type LastFrame = Rc<Cell<(i64, i64)>>;

thread_local! {
    /// Each frame clock watched, with its last frame drawn.
    static DRAWN: RefCell<Vec<(gtk::gdk::FrameClock, LastFrame)>> = const { RefCell::new(Vec::new()) };
}

/// Keep the time of each frame `widget`'s frame clock draws, as its animations saw it
/// (`frame_time()` in the frame: the clock's smoothed time. The timings' frame time is
/// when the frame began, and `frame_time()` read after the frame, late on a busy
/// machine, is an updated time; neither is what the animations were at).
fn watch_frames(widget: &impl IsA<gtk::Widget>) -> LastFrame {
    let clock = widget.frame_clock().expect("realized");
    DRAWN.with_borrow_mut(|drawn| {
        if let Some((_, last)) = drawn.iter().find(|(c, _)| *c == clock) {
            return last.clone();
        }
        let last = Rc::new(Cell::new((-1, 0)));
        let l = last.clone();
        clock.connect_after_paint(move |c| l.set((c.frame_counter(), c.frame_time())));
        drawn.push((clock, last.clone()));
        last
    })
}

/// The frame clock's time of the last frame drawn (µs; see [`watch_frames`]).
fn drawn_at(widget: &impl IsA<gtk::Widget>) -> i64 {
    let clock = widget.frame_clock().expect("realized");
    let (counter, time) = watch_frames(widget).get();
    assert_eq!(counter, clock.frame_counter(), "the frame's time was kept");
    time
}

/// Run until `widget`'s frame clock has drawn `n` more frames.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    watch_frames(widget);
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn block(width: i32, height: i32) -> gtk::Widget {
    gtk::Box::builder().width_request(width).height_request(height).css_classes(["card"]).build().upcast()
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

/// The children of `view` that aren't pages: what it draws around a slide.
fn decorations(view: &adw::NavigationView) -> Vec<gtk::Widget> {
    let mut found = Vec::new();
    let mut child = view.first_child();
    while let Some(c) = child {
        child = c.next_sibling();
        if !c.is::<adw::NavigationPage>() {
            found.push(c);
        }
    }
    found
}

/// A block of one colour.
fn swatch(colour: (f64, f64, f64), width: i32, height: i32) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(width).content_height(height).build();
    area.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(colour.0, colour.1, colour.2);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    area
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

/// A window with a layer around a navigation view: a root page with a small tile and a
/// detail page with a large hero, both shared elements with the key `photo`; the root
/// page also has an element (`only-here`) with no counterpart.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    view: adw::NavigationView,
    detail: adw::NavigationPage,
    tile: SharedElement,
    hero: SharedElement,
    /// Where the two ends rest (layer coordinates).
    tile_rect: Rect,
    hero_rect: Rect,
    started: Rc<RefCell<Vec<SharedTransition>>>,
    finished: Rc<Cell<(u32, u32)>>,
}

impl Scene {
    fn new() -> Scene {
        let tile = SharedElement::new("photo");
        tile.set_child(Some(block(120, 90)));
        tile.set_halign(gtk::Align::Start);
        tile.set_valign(gtk::Align::Start);
        tile.set_margin_start(40);
        tile.set_margin_top(60);
        let lonely = SharedElement::new("only-here");
        lonely.set_child(Some(block(40, 40)));
        lonely.set_halign(gtk::Align::Start);
        let root_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        root_box.append(&tile);
        root_box.append(&lonely);
        let root = adw::NavigationPage::builder().title("Grid").tag("grid").child(&root_box).build();

        let hero = SharedElement::new("photo");
        let content = block(200, 300);
        content.set_hexpand(true);
        hero.set_child(Some(content));
        hero.set_valign(gtk::Align::Start);
        let detail_box = gtk::Box::new(gtk::Orientation::Vertical, 0);
        detail_box.append(&hero);
        let detail = adw::NavigationPage::builder().title("Photo").tag("detail").child(&detail_box).build();

        let view = adw::NavigationView::new();
        view.add(&root);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&view));
        layer.set_navigation_view(Some(&view));
        assert_eq!(layer.navigation_view().as_ref(), Some(view.upcast_ref::<gtk::Widget>()));
        assert_eq!(layer.property::<Option<gtk::Widget>>("navigation-view").as_ref(), Some(view.upcast_ref::<gtk::Widget>()));
        let window = gtk::Window::builder().child(&layer).default_width(700).default_height(500).build();
        window.present();
        wait_for("shown", || tile.is_mapped() && tile.width() > 0);
        frames(&layer, 2);
        let tile_rect = bounds(&tile, &layer);
        // The hero's resting place: measured once on its page, without an animation.
        view.set_animate_transitions(false);
        view.push(&detail);
        frames(&layer, 2);
        let hero_rect = bounds(&hero, &layer);
        view.pop();
        frames(&layer, 2);
        view.set_animate_transitions(true);
        assert!(layer.shared_flights().is_empty(), "a view that doesn't animate has nothing to follow");
        assert!(hero_rect.w > 3.0 * tile_rect.w, "{hero_rect:?} vs {tile_rect:?}");

        let started: Rc<RefCell<Vec<SharedTransition>>> = Rc::default();
        let finished = Rc::new(Cell::new((0, 0)));
        let s = started.clone();
        layer.connect_transition_started(move |_, t| s.borrow_mut().push(t.clone()));
        let f = finished.clone();
        layer.connect_transition_finished(move |_, _, committed| {
            let (yes, no) = f.get();
            f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        });
        Scene { window, layer, view, detail, tile, hero, tile_rect, hero_rect, started, finished }
    }

    /// How much of the detail page the view shows.
    fn shown(&self) -> f64 {
        (1.0 - slide(&self.detail, &self.view).abs() / self.view.width() as f64).clamp(0.0, 1.0)
    }

    /// Whether the view is between two pages.
    fn sliding(&self) -> bool {
        self.detail.is_mapped() && self.view.find_page("grid").is_some_and(|p| p.is_mapped())
    }

    fn flight(&self) -> Option<FlightInfo> {
        self.layer.shared_flights().into_iter().find(|f| f.key.as_name() == Some("photo"))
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
            let flight = self.flight().unwrap_or_else(|| panic!("frame {n}: the photo flies while the pages slide"));
            each(flight, self.shown());
            n += 1;
            assert!(n < 600, "the view never finished");
        }
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
        assert!(!self.tile.is_in_flight() && !self.hero.is_in_flight());
        assert!(!self.tile.is_hidden_in_place() && !self.hero.is_hidden_in_place());
    }
}

/// What the follower relies on (see `Nav` in the library): if a libadwaita to come
/// changes one of these, this test says which.
fn libadwaita_behaves_as_assumed() {
    assert!(glib::Type::from_name("AdwNavigationView").is_some_and(|t| adw::NavigationView::static_type().is_a(t)));
    assert!(glib::Type::from_name("AdwNavigationPage").is_some_and(|t| adw::NavigationPage::static_type().is_a(t)));
    let s = Scene::new();
    s.layer.set_navigation_view(None::<&gtk::Widget>);
    assert!(s.view.find_property("visible-page").is_some());
    let mapped_pages = || {
        let mut pages = Vec::new();
        let mut child = s.view.first_child();
        while let Some(c) = child {
            child = c.next_sibling();
            if let Some(page) = c.downcast_ref::<adw::NavigationPage>()
                && c.is_mapped()
            {
                pages.push(page.tag().unwrap_or_default().to_string());
            }
        }
        pages
    };
    assert_eq!(mapped_pages(), ["grid"]);
    let width = s.view.width() as f64;

    // A push: both pages are mapped children, the lower one first; the upper one is the
    // visible page and slides in from the view's width to 0, sideways only.
    s.view.push(&s.detail);
    let mut offsets = Vec::new();
    let mut shades = Vec::new();
    loop {
        frames(&s.layer, 1);
        if !s.sliding() {
            break;
        }
        // What the view draws around the slide (a shade over the lower page, a shadow
        // at the upper page's edge) are children of its own that aren't pages, and it
        // says how opaque they are in every frame it lays out: made transparent here,
        // the shade is back in the next frame. (A container transform that takes the
        // place of the slide leaves them out, frame by frame.)
        let decorations = decorations(&s.view);
        assert!(decorations.iter().any(|d| d.css_name() == "shadow"), "{:?}", decorations.iter().map(|d| d.css_name()).collect::<Vec<_>>());
        let shade = decorations.iter().find(|d| d.css_name() == "dimming").expect("the shade over the lower page");
        shades.push(shade.opacity());
        shade.set_opacity(0.0);
        assert_eq!(mapped_pages(), ["grid", "detail"], "the lower page first");
        assert_eq!(s.view.visible_page().as_ref(), Some(&s.detail));
        let p = s.detail.compute_point(&s.view, &graphene::Point::zero()).unwrap();
        assert_eq!(p.y(), 0.0);
        assert_eq!(slide(&s.view.find_page("grid").unwrap(), &s.view), 0.0, "the lower page stays put");
        offsets.push(p.x() as f64);
    }
    assert!(offsets.len() >= 5, "a transition of several frames: {offsets:?}");
    assert!(shades.iter().skip(1).filter(|o| **o > 0.0).count() >= 3, "the view says how opaque its shade is in every frame: {shades:?}");
    assert!(offsets[0] > 0.6 * width && offsets[0] <= width, "in from the edge: {offsets:?}");
    assert!(offsets.windows(2).all(|w| w[1] <= w[0]), "and on to its place: {offsets:?}");
    assert!(*offsets.last().unwrap() < 0.1 * width);
    assert_eq!(mapped_pages(), ["detail"], "one page when it is over");
    assert_eq!(slide(&s.detail, &s.view), 0.0);

    // A pop: the page below is the visible page at once, the popped page slides out.
    s.view.pop();
    let mut offsets = Vec::new();
    loop {
        frames(&s.layer, 1);
        if !s.sliding() {
            break;
        }
        assert_eq!(mapped_pages(), ["grid", "detail"]);
        assert_eq!(s.view.visible_page().and_then(|p| p.tag()).as_deref(), Some("grid"));
        offsets.push(slide(&s.detail, &s.view));
    }
    assert!(offsets.len() >= 5 && offsets.windows(2).all(|w| w[1] >= w[0]), "out to the edge: {offsets:?}");
    assert!(offsets[0] < 0.4 * width && *offsets.last().unwrap() > 0.9 * width, "{offsets:?}");
    assert_eq!(mapped_pages(), ["grid"]);

    // A pop in the middle of a push: libadwaita finishes the push at once (the page
    // jumps in) and slides out from there. The follower's carry is for this jump; a
    // libadwaita that turns around from where the page is would fail here, and the
    // carry would then have nothing to do.
    // (On a busy machine a late frame can take the page past the middle in one step:
    // then it is pushed again, until the pop comes with the page well out.)
    let mut tries = 0;
    let (offsets, at) = loop {
        tries += 1;
        s.view.push(&s.detail);
        let mut offsets = Vec::new();
        let mut popped = None;
        loop {
            frames(&s.layer, 1);
            if !s.sliding() {
                break;
            }
            offsets.push(slide(&s.detail, &s.view));
            if popped.is_none() && offsets.last().is_some_and(|o| *o < 0.6 * width) {
                s.view.pop();
                popped = Some(offsets.len());
            }
        }
        let at = popped.expect("popped mid-push");
        if offsets[at - 1] > 0.3 * width {
            break (offsets, at);
        }
        assert!(tries < 5, "popped with the page well out, in five tries: {offsets:?}");
    };
    assert!(offsets[at] < 0.2 * width, "the page jumps in before it slides out: {offsets:?}");
    assert!(offsets[at..].windows(2).all(|w| w[1] >= w[0]), "then out to the edge: {offsets:?}");
    assert_eq!(mapped_pages(), ["grid"]);
    s.window.destroy();
}

fn push_and_pop_follow_the_page() {
    let s = Scene::new();
    s.view.push(&s.detail);
    let mut seen = Vec::new();
    let n = s.each_frame(|f, shown| {
        // The progress is how much of the page is in, in the same frame; the element is
        // on the straight line between its two resting places (the page's slide taken
        // out of the hero's place), drawn by the layer.
        assert_eq!(f.stage, "flying");
        assert!((f.progress - shown).abs() < 1e-9, "progress {} with {shown} of the page in", f.progress);
        assert!(close(f.rect, lerp(s.tile_rect, s.hero_rect, shown), 0.01), "{:?} at {shown}", f.rect);
        assert!(close(f.source, s.tile_rect, 0.01) && close(f.target.unwrap(), s.hero_rect, 0.01), "resting places: {f:?}");
        assert!(s.tile.is_hidden_in_place() && s.hero.is_hidden_in_place());
        seen.push(shown);
    });
    assert!(n >= 5 && seen[0] < 0.4 && seen.windows(2).all(|w| w[1] >= w[0]), "from the first frame on: {seen:?}");
    assert_eq!(s.layer.shared_flights().len(), 1, "a key on one page only isn't flown");
    {
        let started = s.started.borrow();
        assert_eq!(started.len(), 1);
        assert!(started[0].follows_navigation());
        assert_eq!(started[0].keys().len(), 1);
        // The view has the progress: the app's hands do nothing to it.
        started[0].seek(0.1);
        started[0].skip();
    }
    s.landed();
    wait_for("told", || s.finished.get() == (1, 0));
    assert!(s.started.borrow()[0].is_finished());

    // And back: the progress is how much of the page is out.
    s.view.pop();
    let mut seen = Vec::new();
    let n = s.each_frame(|f, shown| {
        assert!((f.progress - (1.0 - shown)).abs() < 1e-9);
        assert!(close(f.rect, lerp(s.hero_rect, s.tile_rect, 1.0 - shown), 0.01), "{:?} at {shown}", f.rect);
        assert!(close(f.source, s.hero_rect, 0.01) && close(f.target.unwrap(), s.tile_rect, 0.01));
        seen.push(shown);
    });
    assert!(n >= 5 && seen[0] > 0.6 && seen.windows(2).all(|w| w[1] <= w[0]), "{seen:?}");
    s.landed();
    wait_for("told", || s.finished.get() == (2, 0));
    assert_eq!(s.started.borrow().len(), 2);
    s.window.destroy();
}

/// The headless shell's refresh interval (µs; 60 Hz).
const REFRESH: f64 = 16_667.0;

/// The largest change of `values` between two frames running, per refresh interval
/// (`times`: each frame's frame clock time, µs). libadwaita moves its page on plain
/// frame time and the element follows it, so after a frame that came late both are as
/// much further on as the time that went by, which is no jump; a change in a frame that
/// came on time counts in full.
fn largest_step(values: &[f64], times: &[i64]) -> f64 {
    values.windows(2).zip(times.windows(2)).map(|(v, t)| (v[1] - v[0]).abs() / ((t[1] - t[0]) as f64 / REFRESH).max(1.0)).fold(0.0, f64::max)
}

fn turned_around_it_ends_at_the_source() {
    let s = Scene::new();
    s.view.push(&s.detail);
    let popped: Cell<Option<usize>> = Cell::new(None);
    let mut widths = Vec::new();
    let mut pages = Vec::new();
    let mut times = Vec::new();
    s.each_frame(|f, shown| {
        times.push(drawn_at(&s.layer));
        // The progress is the page's all the way.
        assert!((f.progress - shown).abs() < 1e-9);
        if popped.get().is_none() {
            assert!(close(f.rect, lerp(s.tile_rect, s.hero_rect, shown), 0.01), "in step with the page until the turn");
        }
        widths.push(f.rect.w);
        pages.push(shown);
        if popped.get().is_none() && shown > 0.4 {
            s.view.pop();
            popped.set(Some(widths.len()));
        }
    });
    let at = popped.get().expect("popped mid-push");
    assert_eq!(s.started.borrow().len(), 1, "the view turned its transition around: still the one");
    // libadwaita's page jumps in at the turn; the element doesn't jump with it: it
    // goes on from where it was, at about its speed, and turns around.
    let range = s.hero_rect.w - s.tile_rect.w;
    assert!(pages[at] - pages[at - 1] > 0.25, "the page jumped (libadwaita finishes the push first): {pages:?}");
    let before = largest_step(&widths[..at], &times[..at]);
    let after = largest_step(&widths[at - 1..], &times[at - 1..]);
    assert!(after < 1.5 * before + 0.03 * range, "no jump at the turn: steps up to {before:.1} px before, {after:.1} px after: {widths:?} at {times:?}");
    let turn = largest_step(&widths[at - 1..=at], &times[at - 1..=at]);
    assert!(turn < 1.5 * before + 0.03 * range, "the frame of the turn: {widths:?} at {times:?}");
    let largest = widths.iter().cloned().fold(0.0, f64::max);
    assert!(largest < s.hero_rect.w - 5.0, "it never got to the target: {widths:?}");
    assert!((widths.last().unwrap() - s.tile_rect.w).abs() < 0.1 * (s.hero_rect.w - s.tile_rect.w), "back near the source at the end: {widths:?}");
    s.landed();
    wait_for("told", || s.finished.get() == (0, 1));
    assert_eq!(s.view.visible_page().and_then(|p| p.tag()).as_deref(), Some("grid"));
    s.window.destroy();
}

fn a_postponed_target_is_caught_up_with() {
    let s = Scene::new();
    s.hero.set_postponed(true);
    s.view.push(&s.detail);
    // The view can't be held back: the page slides in, the element waits at its source,
    // drawn by the layer above the pages.
    let n = s.each_frame(|f, _| {
        assert_eq!(f.stage, "waiting");
        assert!(close(f.rect, s.tile_rect, 0.01), "held at the source: {:?}", f.rect);
        assert!(s.hero.is_hidden_in_place());
    });
    assert!(n >= 5);
    frames(&s.layer, 2);
    let f = s.flight().expect("still waiting when the view is done");
    assert_eq!(f.stage, "waiting");
    assert!(close(f.rect, s.tile_rect, 0.01));
    // Ready: it flies from where it waited to the target, by itself.
    s.hero.set_postponed(false);
    frames(&s.layer, 1);
    let mut boxes = vec![s.flight().expect("flying").rect];
    assert!(close(boxes[0], s.tile_rect, 0.25 * s.hero_rect.w), "no jump to the target: {:?}", boxes[0]);
    while let Some(f) = s.flight() {
        assert_eq!(f.stage, "flying");
        boxes.push(f.rect);
        frames(&s.layer, 1);
    }
    assert!(boxes.len() >= 5 && boxes.windows(2).all(|w| w[1].w >= w[0].w - 0.01), "it grows to the target: {boxes:?}");
    assert!(close(*boxes.last().unwrap(), s.hero_rect, 2.0), "and lands there: {:?}", boxes.last());
    s.landed();
    wait_for("told", || s.finished.get() == (1, 0));

    // Never ready: after the timeout it flies anyway. And a transition that turns back
    // while the element still waits lets it go.
    s.view.pop();
    s.each_frame(|_, _| {});
    s.landed();
    s.layer.set_postpone_timeout(60);
    s.hero.set_postponed(true);
    s.view.push(&s.detail);
    wait_for("the timeout", || s.flight().is_some_and(|f| f.stage == "flying"));
    s.landed();
    s.view.pop();
    s.each_frame(|_, _| {});
    s.landed();
    s.layer.set_postpone_timeout(5000);
    s.view.push(&s.detail);
    frames(&s.layer, 3);
    assert_eq!(s.flight().map(|f| f.stage), Some("waiting"));
    s.view.pop();
    wait_for("back", || !s.sliding());
    frames(&s.layer, 2);
    assert!(s.layer.shared_flights().is_empty(), "nothing is left waiting");
    assert!(!s.tile.is_hidden_in_place());
    s.window.destroy();
}

fn on_to_another_page_mid_flight() {
    let s = Scene::new();
    // A third page with the photo again, somewhere else.
    let third = SharedElement::new("photo");
    third.set_child(Some(block(300, 100)));
    third.set_halign(gtk::Align::End);
    third.set_valign(gtk::Align::End);
    let page = adw::NavigationPage::builder().title("More").tag("more").child(&third).build();
    s.view.push(&s.detail);
    let mut last = None;
    for _ in 0..4 {
        frames(&s.layer, 1);
        last = s.flight();
    }
    let before = last.expect("flying to the detail page");
    assert!(before.progress > 0.2 && before.progress < 0.98, "mid-flight: {}", before.progress);
    // The view goes on to the third page: the photo turns towards its place there from
    // where it is drawn. No jump, and nothing is left behind.
    s.view.push(&page);
    frames(&s.layer, 1);
    let f = s.flight().expect("flying on");
    let third_rect = {
        let mut r = bounds(&third, &s.layer);
        r.x -= slide(&page, &s.view);
        r
    };
    assert!(close(f.target.unwrap(), third_rect, 0.01), "to the third page's element: {f:?}");
    let step = (f.rect.w - before.rect.w).abs().max((f.rect.x - before.rect.x).abs());
    assert!(step < 0.3 * (s.hero_rect.w - s.tile_rect.w), "it carries on from where it was: {:?} then {:?}", before.rect, f.rect);
    let mut boxes = vec![f.rect];
    while let Some(f) = s.flight() {
        boxes.push(f.rect);
        frames(&s.layer, 1);
    }
    let largest = boxes.windows(2).map(|w| (w[1].w - w[0].w).abs().max((w[1].x - w[0].x).abs())).fold(0.0, f64::max);
    assert!(largest < 0.3 * s.view.width() as f64, "no jump on the way: {boxes:?}");
    assert!(close(*boxes.last().unwrap(), third_rect, 2.0), "it lands on the third page: {:?} vs {third_rect:?}", boxes.last());
    wait_for("the view is done", || !s.detail.is_mapped());
    frames(&s.layer, 2);
    assert!(s.layer.shared_flights().is_empty());
    assert!(!third.is_hidden_in_place() && !third.is_in_flight() && !s.hero.is_in_flight() && !s.tile.is_in_flight());
    // Two transitions: the first never got the photo to its target.
    assert_eq!(s.started.borrow().len(), 2);
    wait_for("told", || s.finished.get() == (1, 1));
    // Back to the root in one go (the page between is skipped): to the tile.
    s.view.pop_to_tag("grid");
    frames(&s.layer, 2);
    let f = s.flight().expect("flying back");
    assert!(close(f.target.unwrap(), s.tile_rect, 0.01) && close(f.source, third_rect, 0.01), "{f:?}");
    wait_for("back", || s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    assert!(!s.tile.is_hidden_in_place());
    wait_for("told", || s.finished.get() == (2, 1));
    s.window.destroy();
}

fn riding_the_page() {
    let s = Scene::new();
    s.hero.set_ride_page(true);
    assert!(s.hero.property::<bool>("ride-page"));
    s.view.push(&s.detail);
    let n = s.each_frame(|f, shown| {
        // The target is where the hero is on its sliding page now.
        let off = slide(&s.detail, &s.view);
        let riding = Rect::new(s.hero_rect.x + off, s.hero_rect.y, s.hero_rect.w, s.hero_rect.h);
        assert!(close(f.target.unwrap(), riding, 0.01), "{:?} with the page at {off}", f.target);
        assert!(close(f.rect, lerp(s.tile_rect, riding, shown), 0.01));
    });
    assert!(n >= 5);
    s.landed();
    s.window.destroy();
}

fn right_to_left() {
    gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
    let s = Scene::new();
    s.view.push(&s.detail);
    let mut offsets = Vec::new();
    s.each_frame(|f, shown| {
        offsets.push(slide(&s.detail, &s.view));
        assert!((f.progress - shown).abs() < 1e-9);
        assert!(close(f.rect, lerp(s.tile_rect, s.hero_rect, shown), 0.01));
    });
    assert!(offsets.len() >= 5 && offsets[0] < 0.0, "the page comes in from the other edge: {offsets:?}");
    s.landed();
    s.view.pop();
    s.each_frame(|f, shown| assert!((f.progress - (1.0 - shown)).abs() < 1e-9));
    s.landed();
    wait_for("told", || s.finished.get() == (2, 0));
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

fn a_container_transform_follows_the_page() {
    for rtl in [false, true] {
        if rtl {
            gtk::Widget::set_default_direction(gtk::TextDirection::Rtl);
        }
        let s = Scene::new();
        s.tile.set_mode(SharedMode::Bounds);
        s.tile.set_radius(8.0);
        s.hero.set_mode(SharedMode::Bounds);
        let look = s.hero.container();
        // A push opens it: as far open as the page is in, in the same frame, in the
        // box the transform has there.
        s.view.push(&s.detail);
        let mut seen = Vec::new();
        let n = s.each_frame(|f, shown| {
            assert!(f.bounds && f.stage == "flying", "{f:?}");
            assert!((f.openness - shown).abs() < 1e-9 && (f.progress - shown).abs() < 1e-9, "open {} with {shown} of the page in", f.openness);
            assert!(close(f.rect, look.bounds(s.tile_rect, s.hero_rect, shown), 0.01), "{:?} at {shown}", f.rect);
            assert!(s.tile.is_hidden_in_place() && s.hero.is_hidden_in_place());
            seen.push(shown);
        });
        assert!(n >= 5 && seen[0] < 0.4 && seen.windows(2).all(|w| w[1] >= w[0]), "rtl {rtl}: {seen:?}");
        s.landed();
        // A pop closes it: the same boxes and the same look, the other way.
        s.view.pop();
        let mut seen = Vec::new();
        let n = s.each_frame(|f, shown| {
            assert!(f.bounds, "{f:?}");
            assert!((f.openness - shown).abs() < 1e-9 && (f.progress - (1.0 - shown)).abs() < 1e-9, "open {} with {shown} of the page in", f.openness);
            assert!(close(f.rect, look.bounds(s.tile_rect, s.hero_rect, shown), 0.01), "{:?} at {shown}", f.rect);
            seen.push(shown);
        });
        assert!(n >= 5 && seen[0] > 0.6 && seen.windows(2).all(|w| w[1] <= w[0]), "rtl {rtl}: {seen:?}");
        s.landed();
        wait_for("told", || s.finished.get() == (2, 0));
        s.window.destroy();
        gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
    }
}

fn a_container_transform_turned_around() {
    let s = Scene::new();
    s.tile.set_mode(SharedMode::Bounds);
    s.hero.set_mode(SharedMode::Bounds);
    s.view.push(&s.detail);
    let popped: Cell<Option<usize>> = Cell::new(None);
    let mut open = Vec::new();
    let mut pages = Vec::new();
    let mut times = Vec::new();
    s.each_frame(|f, shown| {
        times.push(drawn_at(&s.layer));
        assert!(f.bounds && (0.0..=1.0).contains(&f.openness), "{f:?}");
        if popped.get().is_none() {
            assert!((f.openness - shown).abs() < 1e-9, "in step with the page until the turn");
        }
        open.push(f.openness);
        pages.push(shown);
        if popped.get().is_none() && shown > 0.4 {
            s.view.pop();
            popped.set(Some(open.len()));
        }
    });
    let at = popped.get().expect("popped mid-push");
    // libadwaita's page jumps in at the turn; the look doesn't jump with it (no flash
    // of the scrim, no content popping in): it goes on from how far open it was.
    assert!(pages[at] - pages[at - 1] > 0.25, "the page jumped: {pages:?}");
    let before = largest_step(&open[..at], &times[..at]);
    let after = largest_step(&open[at - 1..], &times[at - 1..]);
    assert!(after < 1.5 * before + 0.03, "no jump at the turn: steps up to {before:.3} before, {after:.3} after: {open:?} at {times:?}");
    let widest = open.iter().cloned().fold(0.0, f64::max);
    assert!(widest < 0.97, "it never opened all the way: {open:?}");
    assert!(*open.last().unwrap() < 0.1, "closed again at the end: {open:?}");
    s.landed();
    wait_for("told", || s.finished.get() == (0, 1));
    s.window.destroy();
}

fn a_whole_page_transform_takes_the_place_of_the_slide() {
    // A list page with a row at the top and a red mark in its far corner, and a page
    // that is one element. With `whole` the element is all of its page.
    let run = |whole: bool| {
        let row = SharedElement::new("mail");
        row.set_mode(SharedMode::Bounds);
        row.set_child(Some(swatch((0.1, 0.1, 0.9), 300, 50)));
        row.set_halign(gtk::Align::Start);
        row.set_margin_start(30);
        row.set_margin_top(30);
        let mark = swatch((0.9, 0.1, 0.1), 60, 60);
        mark.set_halign(gtk::Align::End);
        mark.set_valign(gtk::Align::End);
        mark.set_vexpand(true);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.append(&row);
        list.append(&mark);
        let root = adw::NavigationPage::builder().title("List").tag("list").child(&list).build();
        let page = SharedElement::new("mail");
        page.set_mode(SharedMode::Bounds);
        let content = swatch((0.1, 0.7, 0.1), 100, 100);
        content.set_hexpand(true);
        content.set_vexpand(whole);
        page.set_child(Some(content));
        if !whole {
            page.set_valign(gtk::Align::Start);
        }
        let detail = adw::NavigationPage::builder().title("Page").tag("page").child(&page).build();
        let view = adw::NavigationView::new();
        view.add(&root);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&view));
        layer.set_navigation_view(Some(&view));
        let window = gtk::Window::builder().child(&layer).default_width(700).default_height(500).build();
        window.present();
        wait_for("shown", || row.is_mapped() && row.width() > 0);
        frames(&layer, 2);
        let mark_rect = bounds(&mark, &layer);
        let red = |p: [u8; 4]| p[2] > p[1].saturating_add(40) && p[2] > p[0].saturating_add(40);
        let at_rest = pixels(&layer);
        assert!(red(at_rest(mark_rect.x + 30.0, mark_rect.y + 30.0)), "the mark is where it is thought to be");
        let both = || root.is_mapped() && detail.is_mapped();
        let shade = || decorations(&view).into_iter().find(|d| d.css_name() == "dimming").expect("the view's shade");
        // Opening and closing: in the middle of each, where the view draws the upper
        // page over the mark.
        for opening in [true, false] {
            if opening {
                view.push(&detail);
            } else {
                view.pop();
            }
            let mut looked = false;
            loop {
                frames(&layer, 1);
                if !both() {
                    break;
                }
                let edge = slide(&detail, &view);
                let flight = layer.shared_flights().into_iter().next().expect("the transform flies");
                if looked || !flight.bounds || edge < 150.0 || edge > mark_rect.x - 80.0 || flight.rect.y + flight.rect.h > mark_rect.y - 60.0 {
                    continue;
                }
                looked = true;
                let seen = pixels(&layer);
                let on_mark = seen(mark_rect.x + 30.0, mark_rect.y + 30.0);
                // Two places with nothing on them, at the same height on both sides of
                // the upper page's edge.
                let (left, right) = (seen(edge - 60.0, mark_rect.y - 30.0), seen(edge + 60.0, mark_rect.y - 30.0));
                let same = (0..3).all(|c| left[c].abs_diff(right[c]) <= 2);
                if whole {
                    // The list is there, whole, under the scrim: the mark shows where
                    // the view has the upper page, and nothing tells where its edge is.
                    assert!(red(on_mark), "opening {opening}: the lower page shows through where the upper one is: {on_mark:?}");
                    assert!(same, "opening {opening}: no shade on one side of the page's edge: {left:?} vs {right:?}");
                    assert_eq!(shade().opacity(), 0.0, "the view's own shade is left out");
                } else {
                    // An element that is part of its page: the page slides as it does.
                    assert!(!red(on_mark), "opening {opening}: the page covers the mark: {on_mark:?}");
                    assert!(shade().opacity() > 0.0, "and the view shades the lower page");
                }
            }
            assert!(looked, "whole {whole}, opening {opening}: a frame in the middle was looked at");
            wait_for("landed", || layer.shared_flights().is_empty());
            frames(&layer, 2);
        }
        // Afterwards the view's decorations are its own again.
        view.push(&detail);
        frames(&layer, 3);
        layer.set_navigation_view(None::<&gtk::Widget>);
        frames(&layer, 2);
        if both() {
            assert!(shade().opacity() > 0.0, "whole {whole}: the shade is back when the layer stops following");
        }
        window.destroy();
    };
    run(true);
    run(false);
}

fn the_apps_own_transition_keeps_its_keys() {
    let s = Scene::new();
    // Begun by hand before the push: the key is that transition's, on its own curve,
    // and the follower leaves it alone.
    let own = s.layer.begin_transition_for(["photo"]);
    s.view.push(&s.detail);
    frames(&s.layer, 2);
    assert!(!own.follows_navigation());
    assert_eq!(own.keys().len(), 1);
    assert_eq!(s.layer.shared_flights().len(), 1);
    let followed: Vec<bool> = s.started.borrow().iter().map(|t| t.follows_navigation()).collect();
    assert!(followed.contains(&false));
    wait_for("the view is done", || !s.sliding());
    s.landed();
    assert!(own.is_finished());

    // A view that doesn't animate has nothing to follow; begun by hand, it still flies.
    s.view.set_animate_transitions(false);
    let before = s.started.borrow().len();
    s.view.pop();
    frames(&s.layer, 2);
    assert!(s.layer.shared_flights().is_empty());
    assert_eq!(s.started.borrow().len(), before);
    let own = s.layer.begin_transition_for(["photo"]);
    s.view.push(&s.detail);
    frames(&s.layer, 2);
    let f = s.flight().expect("flown by the app's own transition");
    assert!(close(f.source, s.tile_rect, 0.5) && close(f.target.unwrap(), s.hero_rect, 0.5), "{f:?}");
    s.landed();
    assert!(own.is_finished());
    s.window.destroy();
}

fn a_view_that_does_not_slide() {
    // The self-check: the pages are there but nothing slides (here: the follower made
    // blind to it). After a moment the elements go on their own curve.
    let s = Scene::new();
    gtk_smth::__private::set_nav_blind(true);
    s.view.push(&s.detail);
    frames(&s.layer, 2);
    let f = s.flight().expect("a flight from the first frame");
    assert!(f.progress < 1e-9 && close(f.rect, s.tile_rect, 0.01), "waiting for a slide: {f:?}");
    let begun = Instant::now();
    wait_for("its own curve", || {
        s.layer.queue_draw();
        s.flight().is_none_or(|f| f.progress > 0.05)
    });
    assert!(begun.elapsed() >= Duration::from_millis(60), "not before the self-check's patience is over");
    let mut seen = Vec::new();
    while let Some(f) = s.flight() {
        seen.push(f.progress);
        frames(&s.layer, 1);
    }
    assert!(seen.len() >= 4 && seen.windows(2).all(|w| w[1] >= w[0]), "on its own curve to the target: {seen:?}");
    gtk_smth::__private::set_nav_blind(false);
    s.landed();
    wait_for("told", || s.finished.get() == (1, 0));
    s.window.destroy();
}

fn collapsed_split_view() {
    let tile = SharedElement::new("photo");
    tile.set_child(Some(block(120, 90)));
    tile.set_halign(gtk::Align::Start);
    tile.set_valign(gtk::Align::Start);
    let hero = SharedElement::new("photo");
    let content = block(200, 300);
    content.set_hexpand(true);
    hero.set_child(Some(content));
    hero.set_valign(gtk::Align::End);
    let sidebar = adw::NavigationPage::builder().title("List").child(&tile).build();
    let content = adw::NavigationPage::builder().title("Content").child(&hero).build();
    let split = adw::NavigationSplitView::builder().sidebar(&sidebar).content(&content).build();
    let layer = TransitionLayer::new();
    layer.set_child(Some(&split));
    // The split view is named: its navigation view (its own, while collapsed) is found.
    layer.set_navigation_view(Some(&split));
    let window = gtk::Window::builder().child(&layer).default_width(700).default_height(500).build();
    window.present();
    wait_for("shown", || tile.is_mapped() && tile.width() > 0);
    frames(&layer, 2);
    // Side by side: both ends are shown, nothing navigates, nothing flies.
    assert!(tile.is_mapped() && hero.is_mapped());
    assert!(layer.shared_flights().is_empty() && !tile.is_hidden_in_place() && !hero.is_hidden_in_place());

    split.set_collapsed(true);
    frames(&layer, 3);
    assert!(tile.is_mapped() && !hero.is_mapped(), "collapsed: the sidebar is the page shown");
    assert!(layer.shared_flights().is_empty());
    let finished = Rc::new(Cell::new((0, 0)));
    let f = finished.clone();
    layer.connect_transition_finished(move |_, t, committed| {
        assert!(t.follows_navigation());
        let (yes, no) = f.get();
        f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
    });
    let tile_rect = bounds(&tile, &layer);
    split.set_show_content(true);
    let mut seen = Vec::new();
    loop {
        frames(&layer, 1);
        if !(tile.is_mapped() && hero.is_mapped()) {
            break;
        }
        let flights = layer.shared_flights();
        assert_eq!(flights.len(), 1, "followed inside the split view");
        assert!(close(flights[0].source, tile_rect, 0.01));
        seen.push(flights[0].progress);
    }
    assert!(seen.len() >= 5 && seen.windows(2).all(|w| w[1] >= w[0]) && seen[0] < 0.4 && *seen.last().unwrap() > 0.9, "{seen:?}");
    wait_for("landed", || layer.shared_flights().is_empty());
    wait_for("told", || finished.get() == (1, 0));
    split.set_show_content(false);
    frames(&layer, 2);
    assert_eq!(layer.shared_flights().len(), 1, "and back");
    wait_for("landed", || layer.shared_flights().is_empty());
    wait_for("told", || finished.get() == (2, 0));
    frames(&layer, 2);
    assert!(!tile.is_hidden_in_place() && !hero.is_hidden_in_place());
    window.destroy();
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let before = settings.property_value("gtk-interface-reduced-motion");
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        let s = Scene::new();
        // libadwaita crossfades its pages: nothing slides, nothing flies, and the
        // elements fade with their pages, drawn in place.
        s.view.push(&s.detail);
        let mut both = 0;
        loop {
            frames(&s.layer, 1);
            if !s.sliding() {
                break;
            }
            both += 1;
            assert_eq!(slide(&s.detail, &s.view), 0.0, "libadwaita crossfades with reduced motion");
            assert!(s.layer.shared_flights().is_empty());
            assert!(!s.tile.is_hidden_in_place() && !s.hero.is_hidden_in_place());
        }
        assert!(both >= 1, "both pages are shown while they crossfade");
        frames(&s.layer, 2);
        assert!(s.started.borrow().is_empty() && s.finished.get() == (0, 0));
        s.window.destroy();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let s = Scene::new();
    s.view.push(&s.detail);
    frames(&s.layer, 3);
    assert!(s.layer.shared_flights().is_empty() && s.started.borrow().is_empty());
    assert!(s.hero.is_mapped() && !s.hero.is_hidden_in_place());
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
        println!("no display: skipping the navigation view tests");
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
    let tests: [(&str, fn()); 14] = [
        ("libadwaita_behaves_as_assumed", libadwaita_behaves_as_assumed),
        ("push_and_pop_follow_the_page", push_and_pop_follow_the_page),
        ("turned_around_it_ends_at_the_source", turned_around_it_ends_at_the_source),
        ("a_postponed_target_is_caught_up_with", a_postponed_target_is_caught_up_with),
        ("on_to_another_page_mid_flight", on_to_another_page_mid_flight),
        ("riding_the_page", riding_the_page),
        ("right_to_left", right_to_left),
        ("a_container_transform_follows_the_page", a_container_transform_follows_the_page),
        ("a_container_transform_turned_around", a_container_transform_turned_around),
        ("a_whole_page_transform_takes_the_place_of_the_slide", a_whole_page_transform_takes_the_place_of_the_slide),
        ("the_apps_own_transition_keeps_its_keys", the_apps_own_transition_keeps_its_keys),
        ("a_view_that_does_not_slide", a_view_that_does_not_slide),
        ("collapsed_split_view", collapsed_split_view),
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
