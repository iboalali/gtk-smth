//! Shared element transitions in one window: `SharedElement`s under a `TransitionLayer`,
//! explicit transitions (`begin_transition`) across a `GtkStack` and a `GtkRevealer`:
//! where the flight is drawn (checked on the pixels the layer draws), the hole at the
//! source, no relayout on the way, interruption with speed, seeking, waiting for targets
//! that aren't ready, reduced motion and animations off, the frame-pacing guard. GTK
//! runs on the main thread, so this test has its own `main` (`harness = false`). Without
//! a display it is skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{glib, graphene, prelude::*, subclass::prelude::*};
use gtk_smth::{Rect, ScaleFit, SharedElement, SharedKey, SharedResize, SharedTransition, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

mod counted {
    use super::*;

    /// A bin that counts how often it is laid out.
    #[derive(Default)]
    pub struct Counted {
        pub allocs: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Counted {
        const NAME: &'static str = "TestSharedCounted";
        type Type = super::Counted;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Counted {
        fn dispose(&self) {
            while let Some(child) = self.obj().first_child() {
                child.unparent();
            }
        }
    }

    impl WidgetImpl for Counted {
        fn request_mode(&self) -> gtk::SizeRequestMode {
            gtk::SizeRequestMode::HeightForWidth
        }

        fn measure(&self, orientation: gtk::Orientation, for_size: i32) -> (i32, i32, i32, i32) {
            self.obj().first_child().map_or((0, 0, -1, -1), |c| c.measure(orientation, for_size))
        }

        fn size_allocate(&self, width: i32, height: i32, baseline: i32) {
            self.allocs.set(self.allocs.get() + 1);
            if let Some(c) = self.obj().first_child() {
                c.allocate(width, height, baseline, None);
            }
        }
    }
}

glib::wrapper! {
    pub struct Counted(ObjectSubclass<counted::Counted>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

impl Counted {
    fn new(child: &impl IsA<gtk::Widget>) -> Self {
        let this: Self = glib::Object::new();
        child.set_parent(&this);
        this
    }

    fn allocs(&self) -> u32 {
        self.imp().allocs.get()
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

/// Run until `widget`'s frame clock has drawn `n` more frames.
fn frames(widget: &impl IsA<gtk::Widget>, n: i64) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        clock.frame_counter() >= start + n
    });
}

fn settings() -> gtk::Settings {
    gtk::Settings::default().unwrap()
}

const RED: (f64, f64, f64) = (0.9, 0.1, 0.1);
const BLUE: (f64, f64, f64) = (0.1, 0.1, 0.9);

fn is_red(p: [u8; 4]) -> bool {
    p[2] > 180 && p[1] < 80 && p[0] < 80
}

fn is_blue(p: [u8; 4]) -> bool {
    p[0] > 180 && p[1] < 80 && p[2] < 80
}

/// A block of one colour that counts how often it is drawn.
fn swatch(colour: (f64, f64, f64), width: i32, height: i32) -> (gtk::DrawingArea, Rc<Cell<u32>>) {
    let area = gtk::DrawingArea::builder().content_width(width).content_height(height).build();
    let draws = Rc::new(Cell::new(0));
    let d = draws.clone();
    area.set_draw_func(move |_, cr, w, h| {
        d.set(d.get() + 1);
        cr.set_source_rgb(colour.0, colour.1, colour.2);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    (area, draws)
}

/// Pixels on a moving edge are blended, so boxes found in a picture are compared with
/// the flight to a few pixels.
///
/// What the layer draws now, as pixels (premultiplied BGRA), in its own coordinates.
struct Shot {
    data: Vec<u8>,
    width: usize,
    height: usize,
}

impl Shot {
    fn of(layer: &TransitionLayer) -> Shot {
        let parent = layer.parent().expect("in a window");
        let window = layer.root().and_downcast::<gtk::Window>().expect("a window");
        let snapshot = gtk::Snapshot::new();
        parent.snapshot_child(layer, &snapshot);
        // Nothing drawn at all (an empty page) is an empty picture.
        let Some(node) = snapshot.to_node() else {
            let (width, height) = (layer.width() as usize, layer.height() as usize);
            return Shot { data: vec![0; width * height * 4], width, height };
        };
        let bounds = layer.compute_bounds(&parent).expect("bounds");
        let texture = window.renderer().expect("a renderer").render_texture(node, Some(&bounds));
        let (width, height) = (texture.width() as usize, texture.height() as usize);
        let mut data = vec![0; width * height * 4];
        texture.download(&mut data, width * 4);
        Shot { data, width, height }
    }

    fn pixel(&self, x: usize, y: usize) -> [u8; 4] {
        let n = (y * self.width + x) * 4;
        [self.data[n], self.data[n + 1], self.data[n + 2], self.data[n + 3]]
    }

    /// The box around every pixel `is` picks.
    fn bbox(&self, is: impl Fn([u8; 4]) -> bool) -> Option<Rect> {
        let (mut x0, mut y0, mut x1, mut y1) = (usize::MAX, usize::MAX, 0, 0);
        for y in 0..self.height {
            for x in 0..self.width {
                if is(self.pixel(x, y)) {
                    x0 = x0.min(x);
                    y0 = y0.min(y);
                    x1 = x1.max(x + 1);
                    y1 = y1.max(y + 1);
                }
            }
        }
        (x1 > x0).then(|| Rect::new(x0 as f64, y0 as f64, (x1 - x0) as f64, (y1 - y0) as f64))
    }

    fn count(&self, is: impl Fn([u8; 4]) -> bool) -> usize {
        (0..self.height).flat_map(|y| (0..self.width).map(move |x| (x, y))).filter(|&(x, y)| is(self.pixel(x, y))).count()
    }
}

fn close(a: Rect, b: Rect, by: f64) -> bool {
    (a.x - b.x).abs() <= by && (a.y - b.y).abs() <= by && (a.w - b.w).abs() <= by && (a.h - b.h).abs() <= by
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

/// A window with a layer around a stack: a "grid" page with a small blue tile and a
/// "detail" page with a large red hero, both shared elements with the key `photo`.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    tile: SharedElement,
    hero: SharedElement,
    hero_content: Counted,
    hero_draws: Rc<Cell<u32>>,
    /// Where the two ends rest (layer coordinates).
    tile_rect: Rect,
    hero_rect: Rect,
    started: Rc<Cell<u32>>,
    finished: Rc<Cell<(u32, u32)>>,
}

impl Scene {
    fn new(transition: gtk::StackTransitionType) -> Scene {
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(transition).transition_duration(150).hexpand(true).vexpand(true).build();
        let tile = SharedElement::new("photo");
        tile.set_child(Some(swatch(BLUE, 120, 90).0));
        tile.set_halign(gtk::Align::Start);
        tile.set_valign(gtk::Align::Start);
        tile.set_margin_start(40);
        tile.set_margin_top(60);
        let grid = gtk::Box::new(gtk::Orientation::Vertical, 0);
        grid.append(&tile);
        stack.add_named(&grid, Some("grid"));

        let hero = SharedElement::new("photo");
        let (area, hero_draws) = swatch(RED, 200, 300);
        area.set_hexpand(true);
        let hero_content = Counted::new(&area);
        hero.set_child(Some(hero_content.clone()));
        hero.set_valign(gtk::Align::Start);
        hero.set_scale_fit(ScaleFit::Fill);
        let detail = gtk::Box::new(gtk::Orientation::Vertical, 0);
        detail.append(&hero);
        stack.add_named(&detail, Some("detail"));

        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(600).default_height(500).build();
        window.present();
        wait_for("shown", || tile.is_mapped() && tile.width() > 0);
        frames(&layer, 2);
        let tile_rect = bounds(&tile, &layer);
        // The hero's place: measured once on its page, then back.
        stack.set_visible_child_full("detail", gtk::StackTransitionType::None);
        frames(&layer, 2);
        let hero_rect = bounds(&hero, &layer);
        stack.set_visible_child_full("grid", gtk::StackTransitionType::None);
        frames(&layer, 2);
        assert!(hero_rect.w > 3.0 * tile_rect.w && hero_rect.h > 3.0 * tile_rect.h, "{hero_rect:?} vs {tile_rect:?}");

        let started = Rc::new(Cell::new(0));
        let finished = Rc::new(Cell::new((0, 0)));
        let s = started.clone();
        layer.connect_transition_started(move |_, _| s.set(s.get() + 1));
        let f = finished.clone();
        layer.connect_transition_finished(move |_, _, committed| {
            let (yes, no) = f.get();
            f.set(if committed { (yes + 1, no) } else { (yes, no + 1) });
        });
        Scene { window, layer, stack, tile, hero, hero_content, hero_draws, tile_rect, hero_rect, started, finished }
    }

    /// Begin a transition and show `page`; returns after the first frame that shows it.
    fn go(&self, page: &str) -> SharedTransition {
        let t = self.layer.begin_transition();
        self.stack.set_visible_child_name(page);
        frames(&self.layer, 1);
        t
    }

    fn flight(&self) -> gtk_smth::__private::FlightInfo {
        let flights = self.layer.shared_flights();
        assert_eq!(flights.len(), 1, "one flight: {flights:?}");
        flights[0].clone()
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
    }
}

fn flies_from_the_source_and_lands() {
    let s = Scene::new(gtk::StackTransitionType::None);
    assert_eq!(s.layer.n_shared_elements("photo"), 1, "only the tile is shown");
    let before = Shot::of(&s.layer);
    assert!(close(before.bbox(is_blue).expect("the tile"), s.tile_rect, 1.0));
    assert!(before.bbox(is_red).is_none());

    let t = s.go("detail");
    // The first frame: drawn where the source was, by the layer; the target draws
    // nothing in place.
    let f = s.flight();
    assert_eq!(f.stage, "flying");
    assert_eq!(f.key, SharedKey::from("photo"));
    assert!(close(f.rect, s.tile_rect, 1.0), "starts at the source: {:?} vs {:?}", f.rect, s.tile_rect);
    assert!(close(f.target.unwrap(), s.hero_rect, 0.5), "heads for the target");
    assert!(s.hero.is_in_flight() && s.hero.is_hidden_in_place());
    assert_eq!(t.keys(), vec![SharedKey::from("photo")]);
    assert!(!t.is_finished());
    let first = Shot::of(&s.layer);
    // The larger end's content (the red hero) in the source's box: nothing at the
    // target's place yet, and no frame without the element.
    let red = first.bbox(is_red).expect("the element is drawn in the first frame");
    assert!(close(red, s.tile_rect, 1.5), "drawn in the source's box: {red:?} vs {:?}", s.tile_rect);
    assert!(first.bbox(is_blue).is_none(), "the source's own content is gone");

    // On the way: one box, between the two.
    frames(&s.layer, 3);
    let f = s.flight();
    assert!(f.progress > 0.05 && f.progress < 0.99, "mid-flight: {}", f.progress);
    assert!(close(f.rect, lerp(s.tile_rect, s.hero_rect, f.progress), 0.5));
    let mid = Shot::of(&s.layer);
    let red = mid.bbox(is_red).expect("drawn");
    assert!(close(red, f.rect, 3.0), "the pixels are where the flight says: {red:?} vs {:?}", f.rect);
    assert!(red.w > s.tile_rect.w + 2.0 && red.w < s.hero_rect.w - 2.0);

    s.landed();
    assert!(t.is_finished() && (t.progress() - 1.0).abs() < 1e-3);
    assert!(!s.hero.is_in_flight() && !s.hero.is_hidden_in_place());
    let after = Shot::of(&s.layer);
    assert!(close(after.bbox(is_red).expect("the hero"), s.hero_rect, 1.0), "drawn in place again");
    wait_for("told", || s.finished.get() == (1, 0));
    assert_eq!(s.started.get(), 1);
    s.window.destroy();
}

fn back_through_a_stack_transition() {
    // The stack crossfades: both pages stay mapped for a while, and the layer tells the
    // outgoing end from the incoming one by the stack's visible child.
    let s = Scene::new(gtk::StackTransitionType::Crossfade);
    s.go("detail");
    assert_eq!(s.layer.n_shared_elements("photo"), 2, "both ends are mapped during the stack's transition");
    let f = s.flight();
    assert!(close(f.source, s.tile_rect, 1.0) && close(f.target.unwrap(), s.hero_rect, 1.0), "tile to hero: {f:?}");
    assert!(s.tile.is_hidden_in_place(), "the source leaves a hole");
    s.landed();
    wait_for("the stack is done", || !s.tile.is_mapped());

    s.go("grid");
    let f = s.flight();
    assert!(close(f.source, s.hero_rect, 1.0) && close(f.target.unwrap(), s.tile_rect, 1.0), "hero to tile: {f:?}");
    assert!(close(f.rect, s.hero_rect, 1.0), "starts where the hero is");
    assert!(s.hero.is_hidden_in_place() && s.tile.is_hidden_in_place());
    frames(&s.layer, 3);
    // The same content on the way back (the larger end's: nothing is scaled up), in one
    // box; neither end is drawn in place under it.
    let f = s.flight();
    let mid = Shot::of(&s.layer);
    let red = mid.bbox(is_red).expect("the hero's content, shrinking");
    assert!(close(red, f.rect, 3.0), "{red:?} vs {:?}", f.rect);
    assert!(mid.bbox(is_blue).is_none(), "the tile isn't drawn under the flight");
    s.landed();
    wait_for("the stack is done", || !s.hero.is_mapped());
    frames(&s.layer, 1);
    let after = Shot::of(&s.layer);
    assert!(close(after.bbox(is_blue).expect("the tile"), s.tile_rect, 1.0));
    assert!(after.bbox(is_red).is_none());
    wait_for("told", || s.finished.get() == (2, 0));
    s.window.destroy();
}

fn scale_never_lays_out_on_the_way() {
    let s = Scene::new(gtk::StackTransitionType::None);
    let before = s.hero_content.allocs();
    s.go("detail");
    let at_start = s.hero_content.allocs();
    assert!(at_start <= before + 1, "laid out once when its page shows ({before} → {at_start})");
    let width = s.hero_content.width();
    for _ in 0..6 {
        frames(&s.layer, 1);
        assert_eq!(s.hero_content.allocs(), at_start, "not laid out in flight");
        assert_eq!(s.hero_content.width(), width, "at its final size all the way");
    }
    assert!(!s.layer.shared_flights().is_empty(), "still flying");
    s.landed();
    assert_eq!(s.hero_content.allocs(), at_start, "nor when it lands");
    s.window.destroy();
}

fn interruption_keeps_place_and_speed() {
    let s = Scene::new(gtk::StackTransitionType::None);
    let first = s.go("detail");
    frames(&s.layer, 2);
    let a = s.flight().rect;
    frames(&s.layer, 1);
    let b = s.flight().rect;
    assert!(b.w > a.w + 1.0, "growing: {a:?} → {b:?}");
    let step = b.w - a.w;

    // Back, in the middle of the flight.
    let second = s.go("grid");
    let c = s.flight();
    assert!(close(c.source, s.hero_rect, 1.0) && close(c.target.unwrap(), s.tile_rect, 1.0), "now hero to tile: {c:?}");
    // No jump: it carries on from where it was drawn, still growing for a moment (its
    // speed), then turns around.
    assert!(c.rect.w >= b.w - 0.5 && c.rect.w - b.w < 2.5 * step + 2.0, "carries on: {} after {} (step {step})", c.rect.w, b.w);
    let mut widths = vec![c.rect.w];
    for _ in 0..40 {
        frames(&s.layer, 1);
        match s.layer.shared_flights().first() {
            Some(f) => widths.push(f.rect.w),
            None => break,
        }
    }
    let biggest = widths.iter().cloned().fold(0.0, f64::max);
    assert!(biggest < s.hero_rect.w - 5.0, "it never jumped to the target: {biggest}");
    let jumps = widths.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
    assert!(jumps < 4.0 * step + 4.0, "no jump on the way back: {jumps} (step {step}), {widths:?}");
    s.landed();
    let after = Shot::of(&s.layer);
    assert!(close(after.bbox(is_blue).expect("back in the tile"), s.tile_rect, 1.0));
    wait_for("told", || s.finished.get() == (1, 1));
    assert!(first.is_finished() && second.is_finished());
    s.window.destroy();
}

fn seeking_and_cancelling() {
    let s = Scene::new(gtk::StackTransitionType::None);
    let t = s.layer.begin_transition_for(["photo"]);
    t.seek(0.0);
    s.stack.set_visible_child_name("detail");
    frames(&s.layer, 3);
    assert!(close(s.flight().rect, s.tile_rect, 1.0), "nothing moves by itself");
    t.seek(0.5);
    frames(&s.layer, 1);
    let half = lerp(s.tile_rect, s.hero_rect, 0.5);
    assert!(close(s.flight().rect, half, 0.5), "where the app put it");
    frames(&s.layer, 4);
    assert!(close(s.flight().rect, half, 0.5) && (t.progress() - 0.5).abs() < 1e-9, "and it stays there");
    let shot = Shot::of(&s.layer);
    assert!(close(shot.bbox(is_red).expect("drawn"), half, 3.0));
    // Let go, back to the source: it runs there by itself.
    t.finish(false, -1.0);
    frames(&s.layer, 2);
    let f = s.flight();
    assert!(f.progress < 0.5 && f.progress > 0.0, "running back: {}", f.progress);
    s.landed();
    wait_for("told", || s.finished.get() == (0, 1));
    assert!(t.progress().abs() < 1e-3, "at the source");
    // The app puts the old screen back.
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);

    // And committed with the gesture's speed; then skipped to the end.
    let t = s.layer.begin_transition_for(["photo"]);
    t.seek(0.2);
    s.stack.set_visible_child_name("detail");
    frames(&s.layer, 2);
    t.finish(true, 3.0);
    frames(&s.layer, 2);
    let p = s.flight().progress;
    assert!(p > 0.25, "on its way with the gesture's speed: {p}");
    t.skip();
    frames(&s.layer, 2);
    wait_for("skipped", || t.is_finished());
    assert!(s.layer.shared_flights().is_empty());
    wait_for("told", || s.finished.get() == (1, 1));
    s.window.destroy();
}

fn waits_for_targets() {
    let s = Scene::new(gtk::StackTransitionType::None);
    // A postponed target (its picture still loading): held at the source, drawn by the
    // layer (the source's page is gone), and the target draws nothing meanwhile.
    s.hero.set_postponed(true);
    s.go("detail");
    frames(&s.layer, 3);
    let f = s.flight();
    assert_eq!(f.stage, "waiting");
    assert!(close(f.rect, s.tile_rect, 0.5));
    assert!(s.hero.is_hidden_in_place());
    let held = Shot::of(&s.layer);
    assert!(close(held.bbox(is_blue).expect("the source's picture is held"), s.tile_rect, 1.0));
    assert!(held.bbox(is_red).is_none(), "the target isn't shown before it is ready");
    // Ready: it flies from where it waited.
    s.hero.set_postponed(false);
    frames(&s.layer, 1);
    let f = s.flight();
    assert_eq!(f.stage, "flying");
    assert!(close(f.rect, s.tile_rect, 2.0), "catches up from the source, no jump: {:?}", f.rect);
    s.landed();
    assert!(close(Shot::of(&s.layer).bbox(is_red).unwrap(), s.hero_rect, 1.0));
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);

    // Never ready: after the timeout it flies anyway.
    s.layer.set_postpone_timeout(80);
    assert_eq!(s.layer.property::<u32>("postpone-timeout"), 80);
    s.hero.set_postponed(true);
    s.go("detail");
    assert_eq!(s.flight().stage, "waiting");
    wait_for("the timeout", || s.layer.shared_flights().first().is_none_or(|f| f.stage == "flying"));
    assert_eq!(s.flight().stage, "flying");
    s.landed();
    s.hero.set_postponed(false);
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);

    // A key asked for by name, with no target at all: it waits, then fades out where it
    // was.
    let empty = gtk::Box::new(gtk::Orientation::Vertical, 0);
    s.stack.add_named(&empty, Some("empty"));
    let t = s.layer.begin_transition_for(["photo"]);
    s.stack.set_visible_child_name("empty");
    frames(&s.layer, 2);
    assert_eq!(s.flight().stage, "waiting");
    assert!(close(Shot::of(&s.layer).bbox(is_blue).unwrap(), s.tile_rect, 1.0), "held where it was");
    wait_for("gives up", || s.layer.shared_flights().first().is_none_or(|f| f.stage == "fading"));
    wait_for("gone", || s.layer.shared_flights().is_empty());
    wait_for("over", || t.is_finished());
    frames(&s.layer, 1);
    assert!(Shot::of(&s.layer).bbox(is_blue).is_none());

    // Without the name, a key with no counterpart is left alone.
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);
    let t = s.layer.begin_transition();
    s.stack.set_visible_child_name("empty");
    frames(&s.layer, 2);
    assert!(s.layer.shared_flights().is_empty(), "nothing to fly");
    wait_for("over", || t.is_finished());
    assert!(t.keys().is_empty());

    // A target that shows up later (a page built after the navigation), first without a
    // size (bounds of a widget that isn't laid out are 0×0): waited for, then flown to.
    s.layer.set_postpone_timeout(2000);
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);
    s.layer.begin_transition_for(["photo"]);
    s.stack.set_visible_child_name("empty");
    frames(&s.layer, 2);
    assert_eq!(s.flight().stage, "waiting");
    let late = SharedElement::new("photo");
    late.set_halign(gtk::Align::Start);
    empty.append(&late);
    frames(&s.layer, 2);
    let f = s.flight();
    assert_eq!(f.stage, "waiting", "there, but with no size yet");
    assert!(close(f.rect, s.tile_rect, 0.5));
    late.set_child(Some(swatch(RED, 300, 200).0));
    wait_for("flying", || s.layer.shared_flights().first().is_some_and(|f| f.stage == "flying"));
    let f = s.flight();
    assert!(f.target.unwrap().w == 300.0, "to the late target: {f:?}");
    s.landed();
    assert_eq!(Shot::of(&s.layer).bbox(is_red).map(|r| (r.w, r.h)), Some((300.0, 200.0)));
    s.window.destroy();
}

fn holes_and_sources_that_stay() {
    // Both ends on screen at once: a tile, and a panel in a revealer beside it.
    let layer = TransitionLayer::new();
    let tile = SharedElement::new("card");
    tile.set_child(Some(swatch(BLUE, 100, 60).0));
    tile.set_halign(gtk::Align::Start);
    tile.set_valign(gtk::Align::Start);
    let panel = SharedElement::new("card");
    panel.set_child(Some(swatch(RED, 240, 200).0));
    panel.set_valign(gtk::Align::Start);
    let revealer = gtk::Revealer::builder().transition_type(gtk::RevealerTransitionType::None).child(&panel).halign(gtk::Align::End).hexpand(true).build();
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    row.append(&tile);
    row.append(&revealer);
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(600).default_height(400).build();
    window.present();
    wait_for("shown", || tile.is_mapped() && tile.width() > 0);
    frames(&layer, 2);
    let tile_rect = bounds(&tile, &layer);

    // Opening: the tile is the source and leaves a hole by default.
    layer.begin_transition();
    revealer.set_reveal_child(true);
    frames(&layer, 1);
    assert_eq!(layer.shared_flights().len(), 1);
    assert!(tile.is_in_flight() && tile.is_hidden_in_place() && panel.is_hidden_in_place());
    let shot = Shot::of(&layer);
    assert!(shot.bbox(is_blue).is_none(), "a hole where the source was");
    assert!(close(shot.bbox(is_red).expect("the element"), tile_rect, 1.5), "and the element in its place, in the same frame");
    wait_for("landed", || layer.shared_flights().is_empty());
    frames(&layer, 2);
    assert!(!tile.is_in_flight() && !tile.is_hidden_in_place());

    // Closing: the panel is in a revealer that closes, so it is the source.
    layer.begin_transition();
    revealer.set_reveal_child(false);
    frames(&layer, 1);
    let flights = layer.shared_flights();
    assert_eq!(flights.len(), 1);
    assert!(close(flights[0].target.unwrap(), tile_rect, 1.0), "back to the tile: {:?}", flights[0]);
    wait_for("landed", || layer.shared_flights().is_empty());
    frames(&layer, 2);

    // `keep-source-visible`: the tile stays drawn while the element flies.
    tile.set_keep_source_visible(true);
    layer.begin_transition();
    revealer.set_reveal_child(true);
    frames(&layer, 3);
    assert!(tile.is_in_flight() && !tile.is_hidden_in_place());
    let shot = Shot::of(&layer);
    assert!(shot.count(is_blue) > 1000, "the source is still drawn");
    assert!(shot.bbox(is_red).is_some());
    wait_for("landed", || layer.shared_flights().is_empty());

    // Both shown before and after, nothing new: no way to tell the ends apart, so
    // nothing flies.
    let t = layer.begin_transition();
    tile.set_margin_top(20);
    frames(&layer, 2);
    assert!(layer.shared_flights().is_empty());
    wait_for("over", || t.is_finished());
    window.destroy();
}

fn clip_and_pictures() {
    let s = Scene::new(gtk::StackTransitionType::None);
    // Clip: the content at its own size, cut by the moving box.
    s.hero.set_resize(SharedResize::Clip);
    assert_eq!(s.hero.property::<SharedResize>("resize"), SharedResize::Clip);
    s.go("detail");
    frames(&s.layer, 3);
    let f = s.flight();
    let shot = Shot::of(&s.layer);
    assert!(close(shot.bbox(is_red).expect("drawn"), f.rect, 3.0), "cut to the box: {:?}", f.rect);
    s.landed();
    s.stack.set_visible_child_name("grid");
    s.hero.set_resize(SharedResize::Scale);
    frames(&s.layer, 2);

    // Live: content that changes in flight is drawn again.
    let area = s.hero_content.first_child().unwrap();
    s.go("detail");
    let before = s.hero_draws.get();
    for _ in 0..3 {
        area.queue_draw();
        frames(&s.layer, 1);
    }
    assert!(!s.flight().as_picture);
    assert!(s.hero_draws.get() > before, "live: drawn again while it flies");
    s.landed();
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);

    // As a picture: a texture taken when it takes off.
    s.hero.set_as_picture(true);
    s.go("detail");
    assert!(s.flight().as_picture);
    let before = s.hero_draws.get();
    for _ in 0..3 {
        area.queue_draw();
        frames(&s.layer, 1);
    }
    let f = s.flight();
    assert_eq!(s.hero_draws.get(), before, "a picture: the content isn't drawn while it flies");
    let shot = Shot::of(&s.layer);
    assert!(close(shot.bbox(is_red).expect("the picture"), f.rect, 3.0));
    s.landed();
    assert!(s.hero_draws.get() > before, "drawn live again when it has landed");
    s.window.destroy();
}

fn keys_and_opting_out() {
    let s = Scene::new(gtk::StackTransitionType::None);
    // A model item as the key, on both ends.
    let item: glib::Object = gtk::StringObject::new("photo 7").upcast();
    s.tile.set_shared_key(Some(SharedKey::item(&item)));
    assert_eq!(s.tile.key(), None);
    assert_eq!(s.tile.key_item().as_ref(), Some(&item));
    assert_eq!(s.layer.n_shared_elements("photo"), 0);
    assert_eq!(s.layer.n_shared_elements(SharedKey::item(&item)), 1);
    // Different keys: nothing flies.
    s.go("detail");
    assert!(s.layer.shared_flights().is_empty());
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);
    s.hero.set_property("key", None::<String>);
    s.hero.set_property("key-item", &item);
    assert_eq!(s.hero.shared_key(), Some(SharedKey::item(&item)));
    let t = s.go("detail");
    assert_eq!(s.flight().key, SharedKey::item(&item));
    assert_eq!(t.keys(), vec![SharedKey::item(&item)]);
    s.landed();
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);
    // A name and an item together is a third key.
    s.tile.set_key(Some("thumbnail"));
    assert_eq!(s.tile.shared_key(), Some(SharedKey::both("thumbnail", &item)));
    s.go("detail");
    assert!(s.layer.shared_flights().is_empty());
    s.stack.set_visible_child_name("grid");
    frames(&s.layer, 2);
    // No key: the element takes part in nothing.
    s.tile.set_shared_key(None::<SharedKey>);
    assert_eq!(s.layer.n_shared_elements(SharedKey::both("thumbnail", &item)), 0);
    s.go("detail");
    assert!(s.layer.shared_flights().is_empty());
    // A key that changes in flight (a recycled row): the flight goes on to where the
    // target was and ends; nothing flies to the wrong element.
    s.stack.set_visible_child_name("grid");
    s.tile.set_shared_key(Some(SharedKey::item(&item)));
    frames(&s.layer, 2);
    s.go("detail");
    frames(&s.layer, 2);
    assert_eq!(s.layer.shared_flights().len(), 1);
    s.hero.set_shared_key(Some("something else"));
    s.landed();
    assert!(!s.hero.is_hidden_in_place());
    s.window.destroy();
}

fn slow_first_frame_does_not_skip_the_start() {
    let s = Scene::new(gtk::StackTransitionType::None);
    let t = s.layer.begin_transition();
    s.stack.set_visible_child_name("detail");
    frames(&s.layer, 1);
    // The frame that showed the new screen took long (it was built for it).
    std::thread::sleep(Duration::from_millis(300));
    frames(&s.layer, 1);
    let p = t.progress();
    assert!(p < 0.5, "the slow frame doesn't count: progress {p} one frame in");
    assert!(!s.layer.shared_flights().is_empty());
    s.landed();
    s.window.destroy();
}

fn reduced_motion_and_off() {
    let settings = settings();
    if settings.find_property("gtk-interface-reduced-motion").is_some() {
        let before = settings.property_value("gtk-interface-reduced-motion");
        let pspec = settings.find_property("gtk-interface-reduced-motion").unwrap();
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        let s = Scene::new(gtk::StackTransitionType::None);
        s.go("detail");
        frames(&s.layer, 2);
        // Nothing moves: the source fades out where it was while the target fades in
        // where it is.
        let f = s.flight();
        assert!(f.crossfade, "reduced motion crossfades");
        let shot = Shot::of(&s.layer);
        let reddish = |p: [u8; 4]| p[2] > p[1].saturating_add(20) && p[2] > p[0].saturating_add(20);
        let bluish = |p: [u8; 4]| p[0] > p[1].saturating_add(20) && p[0] > p[2].saturating_add(20);
        let red = shot.bbox(reddish).expect("the target, fading in");
        assert!(red.w > s.hero_rect.w - 3.0 && red.h > s.hero_rect.h - 3.0, "in its own place: {red:?}");
        assert!(shot.count(bluish) > 0, "and the source, fading out in its place");
        s.landed();
        assert!(close(Shot::of(&s.layer).bbox(is_red).unwrap(), s.hero_rect, 1.0));
        s.stack.set_visible_child_name("grid");
        frames(&s.layer, 2);
        // An app's own gesture is direct manipulation: sought, it moves.
        let t = s.layer.begin_transition();
        t.seek(0.5);
        s.stack.set_visible_child_name("detail");
        frames(&s.layer, 1);
        assert!(!s.flight().crossfade);
        // (It starts at the source and catches up with where it was put: no jump.)
        let half = lerp(s.tile_rect, s.hero_rect, 0.5);
        wait_for("moved to where it was put", || {
            s.layer.queue_draw();
            close(s.flight().rect, half, 0.5)
        });
        t.finish(true, 0.0);
        s.landed();
        s.window.destroy();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    // Animations off: nothing is drawn in between, the transition is over at once.
    settings.set_gtk_enable_animations(false);
    let s = Scene::new(gtk::StackTransitionType::None);
    let t = s.layer.begin_transition();
    assert!(t.is_finished());
    s.stack.set_visible_child_name("detail");
    frames(&s.layer, 1);
    assert!(s.layer.shared_flights().is_empty());
    assert!(!s.hero.is_hidden_in_place());
    assert!(close(Shot::of(&s.layer).bbox(is_red).unwrap(), s.hero_rect, 1.0));
    wait_for("told", || s.finished.get() == (1, 0));
    s.window.destroy();
    settings.set_gtk_enable_animations(true);
}

fn the_layer_going_away_lands_everything() {
    let s = Scene::new(gtk::StackTransitionType::None);
    let t = s.go("detail");
    frames(&s.layer, 2);
    assert!(s.hero.is_hidden_in_place());
    s.window.set_visible(false);
    assert!(s.layer.shared_flights().is_empty());
    assert!(!s.hero.is_hidden_in_place() && !s.hero.is_in_flight());
    wait_for("over", || t.is_finished());
    s.window.destroy();
    let _ = graphene::Rect::zero();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the shared element tests");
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
    let tests: [(&str, fn()); 10] = [
        ("flies_from_the_source_and_lands", flies_from_the_source_and_lands),
        ("back_through_a_stack_transition", back_through_a_stack_transition),
        ("scale_never_lays_out_on_the_way", scale_never_lays_out_on_the_way),
        ("interruption_keeps_place_and_speed", interruption_keeps_place_and_speed),
        ("seeking_and_cancelling", seeking_and_cancelling),
        ("waits_for_targets", waits_for_targets),
        ("holes_and_sources_that_stay", holes_and_sources_that_stay),
        ("clip_and_pictures", clip_and_pictures),
        ("keys_and_opting_out", keys_and_opting_out),
        ("slow_first_frame_does_not_skip_the_start", slow_first_frame_does_not_skip_the_start),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    // These change the motion settings, which reloads the theme (a theme the test
    // session can't find complains then).
    for (name, test) in [("the_layer_going_away_lands_everything", the_layer_going_away_lands_everything as fn()), ("reduced_motion_and_off", reduced_motion_and_off)] {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
