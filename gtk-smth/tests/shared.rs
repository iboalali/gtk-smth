//! Shared element transitions in one window: `SharedElement`s under a `TransitionLayer`,
//! explicit transitions (`begin_transition`) across a `GtkStack` and a `GtkRevealer`:
//! where the flight is drawn (checked on the pixels the layer draws), the hole at the
//! source, no relayout on the way, interruption with speed, seeking, waiting for targets
//! that aren't ready, reduced motion and animations off, the frame-pacing guard; and
//! the container transform (`Bounds` mode), checked on the render nodes the layer draws
//! (the scrim, the shadow, the rounded box, the two contents and their opacities). GTK
//! runs on the main thread, so this test has its own `main` (`harness = false`). Without
//! a display it is skipped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use gtk_smth::{ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, Rect, ScaleFit, SharedEffects, SharedMode, SharedElement, SharedKey, SharedPicture, SharedResize, SharedTransition, TransitionLayer};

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

fn settings() -> gtk::Settings {
    gtk::Settings::default().unwrap()
}

const RED: (f64, f64, f64) = (0.9, 0.1, 0.1);
const BLUE: (f64, f64, f64) = (0.1, 0.1, 0.9);
const GREEN: (f64, f64, f64) = (0.1, 0.9, 0.1);

fn is_red(p: [u8; 4]) -> bool {
    p[2] > 180 && p[1] < 80 && p[0] < 80
}

fn is_blue(p: [u8; 4]) -> bool {
    p[0] > 180 && p[1] < 80 && p[2] < 80
}

fn is_green(p: [u8; 4]) -> bool {
    p[1] > 180 && p[0] < 80 && p[2] < 80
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

    // Always a picture: a texture taken when it takes off.
    s.hero.set_picture(SharedPicture::Always);
    assert_eq!(s.hero.property::<SharedPicture>("picture"), SharedPicture::Always);
    let (takes, _) = s.layer.shared_picture_counts();
    s.go("detail");
    assert!(s.flight().as_picture);
    assert_eq!(s.layer.shared_picture_counts().0, takes + 1, "taken in the first frame");
    let before = s.hero_draws.get();
    for _ in 0..3 {
        area.queue_draw();
        frames(&s.layer, 1);
    }
    let f = s.flight();
    assert_eq!(s.hero_draws.get(), before, "a picture: the content isn't drawn while it flies");
    assert_eq!(s.layer.shared_picture_counts().0, takes + 1, "one picture for the flight");
    let shot = Shot::of(&s.layer);
    assert!(close(shot.bbox(is_red).expect("the picture"), f.rect, 3.0));
    s.landed();
    assert!(s.hero_draws.get() > before, "drawn live again when it has landed");
    s.window.destroy();
}

/// A label with enough text to tell it from an empty box, at a fixed size.
fn text_block(lines: usize) -> gtk::Label {
    let text = vec!["The quick brown fox jumps over the lazy dog"; lines].join("\n");
    gtk::Label::builder().label(text).xalign(0.0).build()
}

/// A stack with a small text tile and a large text hero under the key `text`.
struct TextScene {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    hero: SharedElement,
    label: gtk::Label,
}

impl TextScene {
    fn new(picture: SharedPicture) -> TextScene {
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).hexpand(true).vexpand(true).build();
        let tile = SharedElement::new("text");
        tile.set_child(Some(text_block(1)));
        tile.set_halign(gtk::Align::Start);
        tile.set_valign(gtk::Align::Start);
        tile.set_picture(picture);
        stack.add_named(&tile, Some("grid"));
        let hero = SharedElement::new("text");
        let label = text_block(6);
        label.add_css_class("title-1");
        hero.set_child(Some(label.clone()));
        hero.set_halign(gtk::Align::Start);
        hero.set_valign(gtk::Align::End);
        hero.set_picture(picture);
        stack.add_named(&hero, Some("detail"));
        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(900).default_height(500).build();
        window.present();
        wait_for("shown", || tile.is_mapped() && tile.width() > 0);
        frames(&layer, 2);
        TextScene { window, layer, stack, hero, label }
    }

    fn go(&self, page: &str) {
        self.layer.begin_transition();
        self.stack.set_visible_child_name(page);
        frames(&self.layer, 1);
    }

    fn flight(&self) -> gtk_smth::__private::FlightInfo {
        let flights = self.layer.shared_flights();
        assert_eq!(flights.len(), 1, "one flight: {flights:?}");
        flights[0].clone()
    }

    /// Fly to `page` until it has landed; in how many frames it was a picture, of how many.
    fn fly(&self, page: &str) -> (u32, u32) {
        self.go(page);
        let (mut pictures, mut all) = (0, 0);
        while let Some(f) = self.layer.shared_flights().first() {
            all += 1;
            pictures += f.as_picture as u32;
            frames(&self.layer, 1);
        }
        frames(&self.layer, 2);
        (pictures, all)
    }

    fn takes(&self) -> u64 {
        self.layer.shared_picture_counts().0
    }
}

fn pictures_are_kept_while_the_content_is_the_same() {
    // Always a picture: taken once, and kept for the way back and the next time, as
    // long as the content isn't drawn again.
    let s = TextScene::new(SharedPicture::Always);
    // (An element that is always a picture gets the renderer ready while nothing moves.)
    wait_for("the renderer's first picture", || s.takes() >= 1);
    let (pictures, all) = s.fly("detail");
    assert!(all >= 4 && pictures == all, "a picture from the first frame: {pictures} of {all}");
    let takes = s.takes();
    assert!(s.hero.has_picture());
    let (pictures, all) = s.fly("grid");
    assert_eq!(pictures, all, "and on the way back");
    assert_eq!(s.takes(), takes, "the same picture: none taken for the way back");
    let (_, hits) = s.layer.shared_picture_counts();
    assert!(hits >= 1, "drawn from the one that was there");
    // Shown again, the page is drawn again (GTK draws a widget anew when it is mapped),
    // to the same render nodes' values: the picture is still good.
    s.fly("detail");
    assert_eq!(s.takes(), takes, "none for the page shown again");
    s.fly("grid");
    assert_eq!(s.takes(), takes);
    // Taken out of the window and put back (unrealized, as a navigation view does with
    // a page it pops): the same.
    s.stack.remove(&s.hero);
    frames(&s.layer, 1);
    assert!(s.hero.has_picture(), "kept while it is out");
    s.stack.add_named(&s.hero, Some("detail"));
    frames(&s.layer, 1);
    s.fly("detail");
    assert_eq!(s.takes(), takes, "none for the page put back");
    s.fly("grid");

    // The content changes: the picture is out of date, the next flight takes another.
    s.fly("detail");
    let takes = s.takes();
    s.label.set_label("Something else altogether\nin two lines");
    frames(&s.layer, 2);
    s.fly("grid");
    assert_eq!(s.takes(), takes + 1, "another picture after the content changed");
    // Another size (the same text in a narrower box wraps): out of date too.
    s.fly("detail");
    let takes = s.takes();
    s.label.set_wrap(true);
    s.label.set_max_width_chars(12);
    frames(&s.layer, 2);
    s.fly("grid");
    assert_eq!(s.takes(), takes + 1, "another picture at another size");
    // A change in flight doesn't show before it lands (that is what `Always` asks for),
    // and doesn't cost a picture either.
    s.go("detail");
    frames(&s.layer, 1);
    let takes = s.takes();
    s.label.set_label("Changed on the way");
    frames(&s.layer, 2);
    assert!(s.flight().as_picture);
    assert_eq!(s.takes(), takes);
    wait_for("landed", || s.layer.shared_flights().is_empty());
    s.window.destroy();
}

fn text_flies_from_a_warm_picture_only() {
    let s = TextScene::new(SharedPicture::Auto);
    assert_eq!(s.hero.property::<SharedPicture>("picture"), SharedPicture::Auto);
    // The first flight: no picture is there, and none is taken for it (the first one a
    // renderer makes takes long). Live all the way.
    let (pictures, all) = s.fly("detail");
    assert!(all >= 4 && pictures == 0, "live: {pictures} of {all} frames from a picture");
    // Landed: now, with nothing moving, the picture for the way back is taken.
    wait_for("a picture of the landed text", || s.hero.has_picture());
    let takes = s.takes();
    assert!(takes >= 1);
    let (pictures, all) = s.fly("grid");
    assert_eq!(pictures, all, "the way back is drawn from it");
    assert_eq!(s.takes(), takes, "and costs none");
    // Shown again, the page is drawn again, the same: from its picture from the first
    // frame.
    s.go("detail");
    assert!(s.flight().as_picture, "from its picture in the first frame");
    frames(&s.layer, 3);
    assert!(s.flight().as_picture);
    assert_eq!(s.takes(), takes);
    // It changes in the middle of the flight: live at once (never an old picture),
    // then, now that the renderer has made pictures before, from a new one taken on
    // the way once the content has stayed the same for a frame.
    s.label.set_label("Changed on the way\nand still text");
    frames(&s.layer, 1);
    assert!(!s.flight().as_picture, "the change shows in the next frame, live");
    frames(&s.layer, 3);
    assert!(s.flight().as_picture, "a new picture once it is steady");
    assert_eq!(s.takes(), takes + 1);
    wait_for("landed", || s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    s.fly("grid");

    // Content that changes in every frame is never worth one. (Drawn again the same,
    // it is: a widget drawn anew to the same values draws what its picture shows.)
    let takes = s.takes();
    s.go("detail");
    for n in 0..4 {
        s.label.set_label(&format!("Frame {n}\nof text that keeps changing"));
        frames(&s.layer, 1);
        assert!(!s.flight().as_picture);
    }
    assert_eq!(s.takes(), takes, "nothing taken of content that keeps changing");
    wait_for("landed", || s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    s.fly("grid");

    // `Never`: live, whatever is there.
    s.hero.set_picture(SharedPicture::Never);
    assert!(!s.hero.has_picture());
    let takes = s.takes();
    let (pictures, _) = s.fly("detail");
    assert_eq!(pictures, 0);
    // (Longer than the layer's pause before it takes a picture while nothing moves, a
    // timer of 30 ms: the time is what is tested, nothing comes to wait for.)
    std::thread::sleep(Duration::from_millis(80));
    frames(&s.layer, 2);
    assert!(!s.hero.has_picture() && s.takes() == takes);
    s.window.destroy();

    // Content without text stays live with `Auto`: scaling a photo costs nothing.
    let s = Scene::new(gtk::StackTransitionType::None);
    let takes = s.layer.shared_picture_counts().0;
    s.go("detail");
    frames(&s.layer, 2);
    assert!(!s.flight().as_picture);
    s.landed();
    // (Longer than the layer's pause before it takes a picture while nothing moves, a
    // timer of 30 ms: the time is what is tested, nothing comes to wait for.)
    std::thread::sleep(Duration::from_millis(80));
    frames(&s.layer, 3);
    assert!(!s.hero.has_picture());
    assert_eq!(s.layer.shared_picture_counts().0, takes);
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
    // Both parts changed at once: the layer knows it by the new key only (never by the
    // new name with the old item, which could be another element's), and each property
    // says once that it changed.
    let other: glib::Object = gtk::StringObject::new("photo 8").upcast();
    let notified = Rc::new(RefCell::new(Vec::new()));
    let n = notified.clone();
    let handler = s.tile.connect_notify_local(None, move |_, pspec| n.borrow_mut().push(pspec.name().to_string()));
    s.tile.set_shared_key(Some(SharedKey::both("poster", &other)));
    s.tile.disconnect(handler);
    let mut names = notified.take();
    names.sort();
    assert_eq!(names, ["key", "key-item"]);
    assert_eq!(s.layer.n_shared_elements(SharedKey::both("thumbnail", &item)), 0);
    assert_eq!(s.layer.n_shared_elements(SharedKey::both("poster", &item)), 0);
    assert_eq!(s.layer.n_shared_elements(SharedKey::both("poster", &other)), 1);
    s.tile.set_shared_key(Some(SharedKey::both("poster", &other)));
    assert_eq!(s.layer.n_shared_elements(SharedKey::both("poster", &other)), 1, "the same key again changes nothing");
    s.tile.set_shared_key(Some(SharedKey::both("thumbnail", &item)));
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

fn a_picture_goes_with_the_theme() {
    let s = TextScene::new(SharedPicture::Always);
    s.fly("detail");
    assert!(s.hero.has_picture());
    // Another theme: the content is drawn again in its colours, so the picture of it
    // is out of date and the way back takes a new one.
    let settings = settings();
    let dark = settings.is_gtk_application_prefer_dark_theme();
    settings.set_gtk_application_prefer_dark_theme(!dark);
    frames(&s.layer, 2);
    let takes = s.takes();
    let (pictures, all) = s.fly("grid");
    assert_eq!(pictures, all);
    assert_eq!(s.takes(), takes + 1, "a new one in the new theme");
    settings.set_gtk_application_prefer_dark_theme(dark);
    frames(&s.layer, 2);
    s.window.destroy();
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

/// A window with a layer around a stack: a "list" page with a low blue row and a "page"
/// page that is one red element, both with the key `mail` and in `Bounds` mode (the
/// row's corners are round, the page's aren't).
struct BoundsScene {
    window: gtk::Window,
    layer: TransitionLayer,
    stack: gtk::Stack,
    row: SharedElement,
    page: SharedElement,
    row_rect: Rect,
    page_rect: Rect,
}

impl BoundsScene {
    fn new() -> BoundsScene {
        let layer = TransitionLayer::new();
        let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).hexpand(true).vexpand(true).build();
        let row = SharedElement::new("mail");
        row.set_mode(SharedMode::Bounds);
        row.set_radius(12.0);
        row.set_child(Some(swatch(BLUE, 300, 50).0));
        row.set_halign(gtk::Align::Start);
        row.set_valign(gtk::Align::Start);
        row.set_margin_start(40);
        row.set_margin_top(200);
        let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
        list.append(&row);
        stack.add_named(&list, Some("list"));

        let page = SharedElement::new("mail");
        page.set_mode(SharedMode::Bounds);
        let (area, _) = swatch(RED, 200, 200);
        area.set_hexpand(true);
        area.set_vexpand(true);
        page.set_child(Some(area));
        stack.add_named(&page, Some("page"));

        layer.set_child(Some(&stack));
        let window = gtk::Window::builder().child(&layer).default_width(600).default_height(500).build();
        window.present();
        wait_for("shown", || row.is_mapped() && row.width() > 0);
        frames(&layer, 2);
        let row_rect = bounds(&row, &layer);
        stack.set_visible_child_name("page");
        frames(&layer, 2);
        let page_rect = bounds(&page, &layer);
        stack.set_visible_child_name("list");
        frames(&layer, 2);
        assert!(close(page_rect, Rect::new(0.0, 0.0, layer.width() as f64, layer.height() as f64), 0.5), "the page fills the layer: {page_rect:?}");
        BoundsScene { window, layer, stack, row, page, row_rect, page_rect }
    }

    /// Begin a transition to `page` that the test seeks: nothing moves by itself.
    fn seek_to(&self, page: &str) -> SharedTransition {
        let t = self.layer.begin_transition();
        t.seek(0.0);
        self.stack.set_visible_child_name(page);
        frames(&self.layer, 2);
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

/// One of the things drawn in a container transform's box.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Inside {
    Color(gdk::RGBA),
    /// An end's content: how opaque, how much scaled, and where its top left corner is.
    Content { opacity: f32, scale: f32, x: f32, y: f32 },
}

/// What the layer draws of a container transform, read from its render nodes.
#[derive(Debug)]
struct Drawn {
    /// The scrim: its colour and what it covers.
    scrim: Option<(gdk::RGBA, graphene::Rect)>,
    /// The shadows: outline, corner radius, colour, offset down, blur.
    shadows: Vec<(graphene::Rect, f32, gdk::RGBA, f32, f32)>,
    /// The box: its outline and corner radius.
    outline: graphene::Rect,
    radius: f32,
    inside: Vec<Inside>,
}

impl Drawn {
    /// The container transform in what `layer` draws now; `None` if there is none.
    fn of(layer: &TransitionLayer) -> Option<Drawn> {
        let parent = layer.parent().expect("in a window");
        let snapshot = gtk::Snapshot::new();
        parent.snapshot_child(layer, &snapshot);
        let node = snapshot.to_node()?;
        // (The layer is drawn at its place in the window, under the title bar: what it
        // draws, in its own coordinates, is under that one transform.)
        let node = match node.downcast_ref::<gsk::TransformNode>() {
            Some(t) if t.transform().category() == gsk::TransformCategory::_2dTranslate => t.child(),
            _ => node,
        };
        // In drawing order, through the nodes that only group, place or clip.
        fn flat(node: &gsk::RenderNode, out: &mut Vec<gsk::RenderNode>) {
            if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
                for n in 0..c.n_children() {
                    flat(&c.child(n), out);
                }
            } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
                flat(&c.child(), out);
            } else if let Some(t) = node.downcast_ref::<gsk::TransformNode>().filter(|t| t.transform().category() == gsk::TransformCategory::Identity) {
                flat(&t.child(), out);
            } else if let Some(d) = node.downcast_ref::<gsk::DebugNode>() {
                flat(&d.child(), out);
            } else {
                out.push(node.clone());
            }
        }
        let mut nodes = Vec::new();
        flat(&node, &mut nodes);
        let at = nodes.iter().position(|n| n.node_type() == gsk::RenderNodeType::RoundedClipNode)?;
        let clip = nodes[at].downcast_ref::<gsk::RoundedClipNode>().expect("a rounded clip");
        assert!(!nodes[at + 1..].iter().any(|n| n.node_type() == gsk::RenderNodeType::RoundedClipNode), "one box");
        let mut shadows = Vec::new();
        let mut scrim = None;
        for node in nodes[..at].iter().rev() {
            if let Some(shadow) = node.downcast_ref::<gsk::OutsetShadowNode>() {
                assert_eq!((shadow.dx(), shadow.spread()), (0.0, 0.0));
                shadows.insert(0, (*shadow.outline().bounds(), shadow.outline().corner()[0].width(), shadow.color(), shadow.dy(), shadow.blur_radius()));
            } else if let Some(color) = node.downcast_ref::<gsk::ColorNode>() {
                scrim = Some((color.color(), node.bounds()));
                break;
            } else {
                break;
            }
        }
        let mut children = Vec::new();
        flat(&clip.child(), &mut children);
        let inside = children
            .iter()
            .map(|child| {
                if let Some(color) = child.downcast_ref::<gsk::ColorNode>() {
                    return Inside::Color(color.color());
                }
                let (opacity, child) = match child.downcast_ref::<gsk::OpacityNode>() {
                    Some(o) => (o.opacity(), o.child()),
                    None => (1.0, child.clone()),
                };
                let (scale, x, y) = match child.downcast_ref::<gsk::TransformNode>() {
                    Some(t) => {
                        let (sx, sy, dx, dy) = t.transform().to_affine();
                        assert!((sx - sy).abs() < 1e-4, "scaled evenly");
                        (sx, dx, dy)
                    }
                    None => (1.0, 0.0, 0.0),
                };
                Inside::Content { opacity, scale, x, y }
            })
            .collect();
        let corner = clip.clip().corner()[0].width();
        for n in 1..4 {
            assert_eq!(clip.clip().corner()[n].width(), corner, "four equal corners");
            assert_eq!(clip.clip().corner()[n].height(), corner);
        }
        Some(Drawn { scrim, shadows, outline: *clip.clip().bounds(), radius: corner, inside })
    }

    fn outline(&self) -> Rect {
        Rect::new(self.outline.x() as f64, self.outline.y() as f64, self.outline.width() as f64, self.outline.height() as f64)
    }

    /// The contents drawn, without the box's colour.
    fn contents(&self) -> Vec<(f32, f32, f32, f32)> {
        self.inside
            .iter()
            .filter_map(|i| match *i {
                Inside::Content { opacity, scale, x, y } => Some((opacity, scale, x, y)),
                Inside::Color(_) => None,
            })
            .collect()
    }
}

fn near(a: f64, b: f64, by: f64) -> bool {
    (a - b).abs() <= by
}

fn container_transform_draws_its_parts() {
    let s = BoundsScene::new();
    let look = ContainerTransform::default();
    assert!(Drawn::of(&s.layer).is_none(), "nothing of it while nothing flies");
    let t = s.seek_to("page");
    // Closed: the row's box and corners, the row's content alone in it; no scrim, no
    // shadow yet.
    let f = s.flight();
    assert!(f.bounds && f.openness == 0.0 && f.stage == "flying", "{f:?}");
    assert!(close(f.rect, s.row_rect, 0.01));
    assert!(s.row.is_hidden_in_place() && s.page.is_hidden_in_place(), "both ends are drawn by the layer");
    let d = Drawn::of(&s.layer).expect("drawn");
    assert!(close(d.outline(), s.row_rect, 0.01) && d.radius == 12.0, "{d:?}");
    assert!(d.scrim.is_none() && d.shadows.is_empty(), "{d:?}");
    assert_eq!(d.contents().len(), 1, "the open end isn't seen yet: {d:?}");
    let (opacity, scale, x, y) = d.contents()[0];
    assert!(opacity == 1.0 && near(scale as f64, 1.0, 1e-4) && near(x as f64, s.row_rect.x, 0.01) && near(y as f64, s.row_rect.y, 0.01), "{d:?}");
    let shot = Shot::of(&s.layer);
    assert!(shot.bbox(is_red).is_none());
    // (Its corners are cut off.)
    let blue = shot.bbox(is_blue).expect("the row");
    assert!(close(blue, s.row_rect, 1.0));
    assert!(!is_blue(shot.pixel(s.row_rect.x as usize + 1, s.row_rect.y as usize + 1)), "a round corner");

    // An eighth open: the page's content half faded in above the row's, both as wide
    // as the box; the scrim an eighth of its strength over the whole layer; most of the
    // shadow.
    t.seek(0.125);
    frames(&s.layer, 2);
    let f = s.flight();
    let expected = look.bounds(s.row_rect, s.page_rect, 0.125);
    assert!(near(f.openness, 0.125, 1e-9) && close(f.rect, expected, 0.01), "{f:?} vs {expected:?}");
    let d = Drawn::of(&s.layer).expect("drawn");
    assert!(close(d.outline(), expected, 0.01), "{d:?}");
    assert!(near(d.radius as f64, 12.0 * (1.0 - 0.125 / 0.75), 1e-3), "{d:?}");
    let (scrim, covers) = d.scrim.expect("a scrim");
    assert!(near(scrim.alpha() as f64, 0.32 * 0.125, 1e-4) && scrim.red() == 0.0, "{scrim:?}");
    assert!(covers.width() == s.layer.width() as f32 && covers.height() == s.layer.height() as f32, "over everything: {covers:?}");
    assert_eq!(d.shadows.len(), 2, "{d:?}");
    for (outline, radius, colour, down, blur) in &d.shadows {
        assert!(outline == &d.outline && *radius == d.radius, "around the box");
        assert!(colour.alpha() > 0.05 && colour.alpha() < 0.18 && *down > 0.0 && *blur > 0.0, "{d:?}");
    }
    let contents = d.contents();
    assert_eq!(contents.len(), 2, "{d:?}");
    let (closed, open) = (contents[0], contents[1]);
    assert!(closed.0 == 1.0 && near(open.0 as f64, 0.5, 1e-4), "the open end fades in on top: {d:?}");
    assert!(near(closed.1 as f64, expected.w / s.row_rect.w, 1e-3) && near(open.1 as f64, expected.w / s.page_rect.w, 1e-3), "{d:?}");
    for c in [closed, open] {
        assert!(near(c.2 as f64, expected.x, 0.01) && near(c.3 as f64, expected.y, 0.01), "from the box's top left: {d:?}");
    }

    // Half open: the page's content covers the row's; the corners are a third of what
    // they were; the whole shadow.
    t.seek(0.5);
    frames(&s.layer, 2);
    let expected = look.bounds(s.row_rect, s.page_rect, 0.5);
    let d = Drawn::of(&s.layer).expect("drawn");
    assert!(close(d.outline(), expected, 0.01) && near(d.radius as f64, 4.0, 1e-3), "{d:?}");
    assert!(near(d.scrim.expect("a scrim").0.alpha() as f64, 0.16, 1e-4));
    assert!(near(d.shadows[0].2.alpha() as f64 + d.shadows[1].2.alpha() as f64, 0.32, 1e-4), "{d:?}");
    assert_eq!(d.contents().iter().map(|c| c.0).collect::<Vec<_>>(), vec![1.0, 1.0]);
    let shot = Shot::of(&s.layer);
    let red = shot.bbox(is_red).expect("the page's content");
    assert!(close(red, expected, 1.5), "the pixels are in the box: {red:?} vs {expected:?}");
    assert!(shot.bbox(is_blue).is_none(), "the row is under it");
    // (The box is by width: the page's content is cut off below.)
    assert!(expected.h < s.page_rect.h * expected.w / s.page_rect.w - 10.0);

    // Open: the page's box, square corners, the whole scrim, no shadow; then it lands
    // and the page draws itself.
    t.seek(1.0);
    frames(&s.layer, 2);
    let f = s.flight();
    assert!(f.bounds && f.openness == 1.0 && close(f.rect, s.page_rect, 0.01), "{f:?}");
    // (A box with square corners that is the whole layer cuts nothing off: GTK draws
    // it without a clip.)
    assert!(Drawn::of(&s.layer).is_none());
    assert!(close(Shot::of(&s.layer).bbox(is_red).expect("the page's content"), s.page_rect, 1.0));
    t.finish(true, 0.0);
    s.landed();
    assert!(Drawn::of(&s.layer).is_none());
    assert!(!s.page.is_hidden_in_place() && !s.page.is_in_flight());
    assert!(close(Shot::of(&s.layer).bbox(is_red).expect("the page"), s.page_rect, 1.0));

    // The way back is the way there in reverse: half way back is the same box, as far
    // open, the page's content still above the row's.
    let t = s.seek_to("list");
    let f = s.flight();
    assert!(f.bounds && near(f.openness, 1.0, 1e-9) && close(f.rect, s.page_rect, 0.01), "{f:?}");
    assert!(close(f.source, s.page_rect, 0.01) && close(f.target.unwrap(), s.row_rect, 0.01));
    t.seek(0.5);
    frames(&s.layer, 2);
    let back = Drawn::of(&s.layer).expect("drawn");
    assert!(near(s.flight().openness, 0.5, 1e-9));
    assert!(close(back.outline(), expected, 0.01) && near(back.radius as f64, 4.0, 1e-3), "{back:?}");
    assert_eq!(back.contents().len(), 2);
    assert!(near(back.contents()[0].1 as f64, expected.w / s.row_rect.w, 1e-3), "the row's content is the lower one: {back:?}");
    t.seek(0.875);
    frames(&s.layer, 2);
    let back = Drawn::of(&s.layer).expect("drawn");
    assert!(near(back.contents()[1].0 as f64, 0.5, 1e-4), "the page's content fades out again: {back:?}");
    t.finish(true, 0.0);
    s.landed();
    assert!(close(Shot::of(&s.layer).bbox(is_blue).expect("the row"), s.row_rect, 1.0));
    s.window.destroy();
}

/// With a GPU renderer the lighter software effects draw the same render nodes as the
/// full look (with the Cairo renderer they are compared on the pixels, in
/// `raster_cache.rs`).
fn software_effects_leave_the_gpu_alone() {
    let s = BoundsScene::new();
    s.page.set_container_color(Some(gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)));
    let t = s.seek_to("page");
    if s.window.renderer().is_some_and(|r| r.is::<gsk::CairoRenderer>()) {
        println!("drawn with the Cairo renderer: the node comparison is for GPU renderers");
    } else {
        for progress in [0.1, 0.5, 0.9] {
            t.seek(progress);
            frames(&s.layer, 2);
            let nodes = |effects| {
                s.layer.set_software_effects(effects);
                s.layer.queue_draw();
                let snapshot = gtk::Snapshot::new();
                s.window.snapshot_child(&s.layer, &snapshot);
                snapshot.to_node().expect("drawn").serialize()
            };
            assert_eq!(nodes(SharedEffects::Full), nodes(SharedEffects::Light), "the same nodes at {progress}");
        }
        s.layer.set_software_effects(SharedEffects::Full);
    }
    t.finish(true, 0.0);
    s.landed();
    s.window.destroy();
}

fn container_transform_looks() {
    let s = BoundsScene::new();
    let white = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
    // The open end says what it looks like: one content after the other, on white, no
    // shadow, a red scrim, the fade over the first half.
    let ranges = ProgressRanges { fade: ProgressRange::new(0.0, 0.5), ..Default::default() };
    s.page.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_color(Some(white)).with_elevation(false).with_ranges(ranges));
    s.page.set_scrim(Some(gdk::RGBA::new(1.0, 0.0, 0.0, 0.5)));
    // (What the closed end says doesn't count then.)
    s.row.set_fade_mode(FadeMode::Out);
    let t = s.seek_to("page");
    t.seek(0.0875);
    frames(&s.layer, 2);
    let d = Drawn::of(&s.layer).expect("drawn");
    assert_eq!(d.inside[0], Inside::Color(white), "{d:?}");
    assert_eq!(d.contents().len(), 1, "{d:?}");
    assert!(near(d.contents()[0].0 as f64, 0.5, 1e-4) && d.contents()[0].1 > 1.0, "the row's content, half gone: {d:?}");
    assert!(d.shadows.is_empty());
    let (scrim, _) = d.scrim.expect("a scrim");
    assert!(scrim.red() == 1.0 && near(scrim.alpha() as f64, 0.5 * 0.0875, 1e-4), "{scrim:?}");
    // Between the two: the colour alone.
    t.seek(0.175);
    frames(&s.layer, 2);
    let d = Drawn::of(&s.layer).expect("drawn");
    assert_eq!(d.inside, vec![Inside::Color(white)], "{d:?}");
    let shot = Shot::of(&s.layer);
    assert!(shot.bbox(is_red).is_none() && shot.bbox(is_blue).is_none());
    t.seek(0.3375);
    frames(&s.layer, 2);
    let d = Drawn::of(&s.layer).expect("drawn");
    assert_eq!(d.contents().len(), 1, "{d:?}");
    assert!(near(d.contents()[0].0 as f64, 0.5, 1e-4) && d.contents()[0].1 < 1.0, "the page's content, half there: {d:?}");
    t.finish(false, 0.0);
    s.landed();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 2);

    // `Out`: the closed end's content fades out above the open end's. No scrim.
    s.page.set_container(ContainerTransform::default().with_fade(FadeMode::Out).with_scrim(None));
    let t = s.seek_to("page");
    t.seek(0.125);
    frames(&s.layer, 2);
    let d = Drawn::of(&s.layer).expect("drawn");
    let contents = d.contents();
    assert_eq!(contents.len(), 2, "{d:?}");
    assert!(contents[0].0 == 1.0 && contents[0].1 < 1.0, "the page's content below: {d:?}");
    assert!(near(contents[1].0 as f64, 0.5, 1e-4) && contents[1].1 > 1.0, "the row's above, fading out: {d:?}");
    assert!(d.scrim.is_none(), "{d:?}");
    t.finish(false, 0.0);
    s.landed();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 2);

    // By height: both contents as tall as the box, centred across.
    s.page.set_container(ContainerTransform::default().with_fit(FitMode::Height));
    let look = s.page.container();
    let t = s.seek_to("page");
    t.seek(0.5);
    frames(&s.layer, 2);
    let expected = look.bounds(s.row_rect, s.page_rect, 0.5);
    let d = Drawn::of(&s.layer).expect("drawn");
    assert!(close(d.outline(), expected, 0.01), "{d:?} vs {expected:?}");
    assert!(near(expected.h, (s.row_rect.h + s.page_rect.h) / 2.0, 1e-6));
    let contents = d.contents();
    assert!(near(contents[0].1 as f64, expected.h / s.row_rect.h, 1e-3) && near(contents[1].1 as f64, expected.h / s.page_rect.h, 1e-3), "{d:?}");
    let row_width = s.row_rect.w * expected.h / s.row_rect.h;
    assert!(near(contents[0].2 as f64, expected.x + (expected.w - row_width) / 2.0, 0.05), "centred: {d:?}");
    t.finish(false, 0.0);
    s.landed();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 2);

    // An open end that isn't in `Bounds` mode: the closed end's look.
    s.page.set_mode(SharedMode::Element);
    s.row.set_container(ContainerTransform::default().with_elevation(false));
    let t = s.seek_to("page");
    t.seek(0.5);
    frames(&s.layer, 2);
    assert!(s.flight().bounds);
    let d = Drawn::of(&s.layer).expect("drawn");
    assert!(d.shadows.is_empty() && d.scrim.is_some() && d.contents().len() == 2, "{d:?}");
    t.finish(false, 0.0);
    s.landed();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 2);
    // Neither: one content, moved and scaled.
    s.row.set_mode(SharedMode::Element);
    let t = s.seek_to("page");
    t.seek(0.5);
    frames(&s.layer, 2);
    assert!(!s.flight().bounds);
    assert!(Drawn::of(&s.layer).is_none());
    t.skip();
    s.landed();
    s.window.destroy();
}

fn container_transform_properties() {
    let element = SharedElement::unkeyed();
    assert_eq!(element.mode(), SharedMode::Element);
    assert_eq!(element.container(), ContainerTransform::default());
    assert_eq!(element.radius(), 0.0);
    assert_eq!(element.property::<Option<gdk::RGBA>>("scrim"), Some(ContainerTransform::SCRIM));
    assert_eq!(element.property::<Option<gdk::RGBA>>("container-color"), None);
    assert!(element.property::<bool>("elevation"));
    let notified = Rc::new(std::cell::RefCell::new(Vec::new()));
    let n = notified.clone();
    element.connect_notify_local(None, move |_, pspec| n.borrow_mut().push(pspec.name().to_string()));
    // The parts are properties of their own, and the whole is one.
    element.set_property("mode", SharedMode::Bounds);
    element.set_property("fade-mode", FadeMode::Through);
    element.set_property("fit-mode", FitMode::Height);
    element.set_property("scrim", None::<gdk::RGBA>);
    element.set_property("elevation", false);
    let grey = gdk::RGBA::new(0.5, 0.5, 0.5, 1.0);
    element.set_property("container-color", Some(grey));
    element.set_property("radius", 9.0);
    let look = element.property::<ContainerTransform>("container");
    assert_eq!(look, ContainerTransform::default().with_fade(FadeMode::Through).with_fit(FitMode::Height).with_scrim(None).with_elevation(false).with_color(Some(grey)));
    assert_eq!((element.mode(), element.radius()), (SharedMode::Bounds, 9.0));
    let mut names = std::mem::take(&mut *notified.borrow_mut());
    assert_eq!(names.iter().filter(|n| *n == "container").count(), 5, "{names:?}");
    names.retain(|n| n != "container");
    assert_eq!(names, ["mode", "fade-mode", "fit-mode", "scrim", "elevation", "container-color", "radius"]);
    // Setting what is there already tells nobody.
    element.set_fade_mode(FadeMode::Through);
    element.set_container(look);
    element.set_radius(9.0);
    assert!(notified.borrow().is_empty());
    // The whole at once: its parts are told.
    element.set_container(ContainerTransform::default());
    let mut names = std::mem::take(&mut *notified.borrow_mut());
    names.sort();
    assert_eq!(names, ["container", "container-color", "elevation", "fade-mode", "fit-mode", "scrim"]);
    assert_eq!(element.fade_mode(), FadeMode::In);
    // Taking the scrim, the colour and the key away from code, without a type to write
    // out.
    element.set_container_color(Some(grey));
    element.set_shared_key(Some(SharedKey::both("part", &element)));
    notified.borrow_mut().clear();
    assert!(element.scrim().is_some() && element.shared_key().is_some());
    element.clear_scrim();
    element.clear_container_color();
    element.clear_shared_key();
    assert_eq!(element.container(), ContainerTransform::default().with_scrim(None));
    assert_eq!((element.scrim(), element.container_color(), element.shared_key()), (None, None, None));
    let mut names = std::mem::take(&mut *notified.borrow_mut());
    names.sort();
    assert_eq!(names, ["container", "container", "container-color", "key", "key-item", "scrim"]);
    // (Nothing to take away: nobody is told.)
    element.clear_scrim();
    element.clear_container_color();
    element.clear_shared_key();
    assert!(notified.borrow().is_empty());
    element.set_scrim(Some(ContainerTransform::SCRIM));
    assert_eq!(element.container(), ContainerTransform::default());
    let layer = TransitionLayer::new();
    // How the scrim and the shadow are drawn in software: the full look unless asked.
    assert_eq!(layer.software_effects(), SharedEffects::Full);
    let told = Rc::new(Cell::new(0));
    let n = told.clone();
    layer.connect_notify_local(Some("software-effects"), move |_, _| n.set(n.get() + 1));
    layer.set_software_effects(SharedEffects::Light);
    layer.set_software_effects(SharedEffects::Light);
    assert_eq!((layer.property::<SharedEffects>("software-effects"), told.get()), (SharedEffects::Light, 1));
    layer.set_property("software-effects", SharedEffects::Full);
    assert_eq!((layer.software_effects(), told.get()), (SharedEffects::Full, 2));
    let view = gtk::Box::new(gtk::Orientation::Vertical, 0);
    layer.set_navigation_view(Some(&view));
    layer.clear_navigation_view();
    assert!(layer.navigation_view().is_none());
    // In a `.ui` file.
    let ui = r#"<interface><object class="SmthSharedElement" id="e">
        <property name="key">mail</property>
        <property name="mode">bounds</property>
        <property name="fade-mode">through</property>
        <property name="fit-mode">width</property>
        <property name="radius">12</property>
        <property name="elevation">false</property>
        <property name="container-color">#ffffff</property>
    </object></interface>"#;
    let built: SharedElement = gtk::Builder::from_string(ui).object("e").expect("built");
    let ui_layer = r#"<interface><object class="SmthTransitionLayer" id="l"><property name="software-effects">light</property></object></interface>"#;
    let built_layer: TransitionLayer = gtk::Builder::from_string(ui_layer).object("l").expect("built");
    assert_eq!(built_layer.software_effects(), SharedEffects::Light);
    assert_eq!((built.mode(), built.fade_mode(), built.fit_mode(), built.radius()), (SharedMode::Bounds, FadeMode::Through, FitMode::Width, 12.0));
    assert_eq!(built.container().color, Some(gdk::RGBA::new(1.0, 1.0, 1.0, 1.0)));
    assert!(!built.container().elevation);
}

fn container_transform_turned_around() {
    let s = BoundsScene::new();
    let first = s.layer.begin_transition();
    s.stack.set_visible_child_name("page");
    // Until it is well open (and its contents have faded into each other).
    let mut opened = Vec::new();
    wait_for("half open", || {
        frames(&s.layer, 1);
        let f = s.flight();
        opened.push(f.openness);
        f.openness > 0.4
    });
    assert!(opened.windows(2).all(|w| w[1] >= w[0]), "opening: {opened:?}");
    let before = s.flight();
    let step = opened[opened.len() - 1] - opened[opened.len() - 2];
    assert!(before.openness < 0.95, "still on the way: {opened:?}");
    let drawn = Drawn::of(&s.layer).expect("drawn");

    // Back, in the middle: it goes on from the box and the look it has (no jump to
    // fully open), then closes.
    let second = s.layer.begin_transition();
    s.stack.set_visible_child_name("list");
    frames(&s.layer, 1);
    let f = s.flight();
    assert!(f.bounds && close(f.source, s.page_rect, 1.0) && close(f.target.unwrap(), s.row_rect, 1.0), "now page to row: {f:?}");
    assert!(f.openness >= before.openness - 0.02 && f.openness < before.openness + 2.5 * step + 0.02, "goes on from {} (step {step}): {}", before.openness, f.openness);
    assert!(f.rect.w >= before.rect.w - 0.5 && f.rect.w < s.page_rect.w - 5.0, "{:?} after {:?}", f.rect, before.rect);
    let now = Drawn::of(&s.layer).expect("drawn");
    assert_eq!(now.contents().len(), 2, "both contents still: {now:?}");
    assert!(now.contents()[0].1 > 1.0 && now.contents()[1].1 < 1.0, "the row's below the page's, as before: {now:?}");
    assert!((now.scrim.expect("a scrim").0.alpha() - drawn.scrim.expect("a scrim").0.alpha()).abs() < 0.32 * (2.5 * step as f32 + 0.02));
    let mut openness = vec![f.openness];
    let mut widths = vec![f.rect.w];
    for _ in 0..80 {
        frames(&s.layer, 1);
        match s.layer.shared_flights().first() {
            Some(f) => {
                openness.push(f.openness);
                widths.push(f.rect.w);
            }
            None => break,
        }
    }
    let jumps = openness.windows(2).map(|w| (w[1] - w[0]).abs()).fold(0.0, f64::max);
    assert!(jumps < 4.0 * step + 0.04, "no jump in the look on the way back: {jumps} (step {step}), {openness:?}");
    assert!(openness.iter().all(|o| (0.0..=1.0).contains(o)) && *openness.last().unwrap() < 0.05, "{openness:?}");
    let biggest = widths.iter().cloned().fold(0.0, f64::max);
    assert!(biggest < s.page_rect.w - 5.0, "it never jumped open: {biggest}");
    s.landed();
    assert!(first.is_finished() && second.is_finished());
    assert!(Drawn::of(&s.layer).is_none());
    assert!(close(Shot::of(&s.layer).bbox(is_blue).expect("back in the row"), s.row_rect, 1.0));
    s.window.destroy();
}

/// Turned around before its open end was ever drawn (fade through, early on), with the
/// open end's content changed on the way: the way back carries that end's content as it
/// is now, not the closed end's nor what it was when the flight took off. Seen when the
/// way back is held near its start (a gesture that holds it open): with the default fade
/// range, with one that starts later (the open end isn't looked at until then), and
/// turned while the open end was still postponed (the flight never took off); and in
/// every frame of a way back that runs by itself.
fn container_transform_turned_before_its_open_end_showed() {
    let s = BoundsScene::new();
    let white = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);
    let page_content = |colour| {
        let (area, _) = swatch(colour, 200, 200);
        area.set_hexpand(true);
        area.set_vexpand(true);
        s.page.set_child(Some(area));
    };
    // Which end each content drawn is, by its scale: as wide as the box (both by width).
    let check = |frame: &str| {
        let Some(f) = s.layer.shared_flights().first().cloned() else { return };
        let Some(d) = Drawn::of(&s.layer) else { return };
        let (closed, open) = s.page.container().opacities(f.openness);
        let box_w = d.outline().w;
        let row = |c: &(f32, f32, f32, f32)| near(c.1 as f64, box_w / s.row_rect.w, 1e-3);
        let page = |c: &(f32, f32, f32, f32)| near(c.1 as f64, box_w / s.page_rect.w, 1e-3);
        let contents = d.contents();
        assert_eq!(contents.len(), (closed > 0.0) as usize + (open > 0.0) as usize, "{frame}: {f:?} {d:?}");
        if closed > 0.0 {
            assert!(row(&contents[0]), "{frame}: the row's content for the row: {f:?} {d:?}");
        }
        if open > 0.0 {
            assert!(page(contents.last().unwrap()), "{frame}: the page's content for the page: {f:?} {d:?}");
        }
    };

    for (case, fade, postponed) in [("default", ProgressRange::new(0.0, 0.25), false), ("late fade", ProgressRange::new(0.4, 0.9), false), ("postponed", ProgressRange::new(0.0, 0.25), true)] {
        let ranges = ProgressRanges { fade, ..Default::default() };
        s.page.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_color(Some(white)).with_ranges(ranges));
        page_content(RED);
        frames(&s.layer, 1);
        s.page.set_postponed(postponed);
        let t = s.seek_to("page");
        t.seek(0.05);
        frames(&s.layer, 2);
        check(&format!("{case}: opening"));
        let f = s.flight();
        assert_eq!(f.stage, if postponed { "waiting" } else { "flying" }, "{case}: {f:?}");
        if !postponed {
            assert_eq!(Drawn::of(&s.layer).expect("drawn").contents().len(), 1, "{case}: the page's content isn't drawn yet");
        }
        // The page's content changes before it is seen; then back, held at the way back's
        // start, where the box is all open.
        page_content(GREEN);
        frames(&s.layer, 1);
        let back = s.layer.begin_transition();
        back.seek(0.0);
        s.stack.set_visible_child_name("list");
        s.page.set_postponed(false);
        for n in 0..60 {
            frames(&s.layer, 1);
            check(&format!("{case}: held back, frame {n}"));
        }
        assert!(s.flight().openness > 0.99, "{case}: open where it is held: {:?}", s.flight());
        let shot = Shot::of(&s.layer);
        assert!(shot.bbox(is_blue).is_none() && shot.bbox(is_red).is_none(), "{case}: neither the row's content nor the page's old one in the open box: blue {:?}, red {:?}", shot.bbox(is_blue), shot.bbox(is_red));
        assert!(close(shot.bbox(is_green).expect("the page's content"), s.page_rect, 1.5), "{case}");
        back.finish(true, 0.0);
        s.landed();
        assert!(t.is_finished() && back.is_finished());
        assert!(close(Shot::of(&s.layer).bbox(is_blue).expect("back in the row"), s.row_rect, 1.0), "{case}");
    }

    // On its own: opened, turned in its second frame, the right content for each end in
    // every frame of the way back.
    page_content(RED);
    frames(&s.layer, 1);
    let t = s.layer.begin_transition();
    s.stack.set_visible_child_name("page");
    frames(&s.layer, 2);
    check("opening on its own");
    page_content(GREEN);
    frames(&s.layer, 1);
    let back = s.layer.begin_transition();
    s.stack.set_visible_child_name("list");
    for n in 0..120 {
        frames(&s.layer, 1);
        if s.layer.shared_flights().is_empty() {
            break;
        }
        check(&format!("back on its own, frame {n}"));
    }
    s.landed();
    assert!(t.is_finished() && back.is_finished());
    s.window.destroy();
}

fn container_transform_on_material_motion() {
    let s = BoundsScene::new();
    let t = s.layer.begin_transition();
    t.set_curve(ContainerTransform::material_curve());
    s.stack.set_visible_child_name("page");
    frames(&s.layer, 1);
    let clock = s.layer.frame_clock().expect("a frame clock");
    let begun = clock.frame_time();
    let mut seen = Vec::new();
    wait_for("landed", || {
        frames(&s.layer, 1);
        match s.layer.shared_flights().first() {
            Some(f) => {
                seen.push(((clock.frame_time() - begun) as f64 / 1e6, f.progress));
                false
            }
            None => true,
        }
    });
    // 300 ms on the emphasized curve: off quickly, most of the way by a third of the
    // time, a long way to slow down in, and never beyond its end.
    let (last, _) = *seen.last().expect("frames on the way");
    assert!(last > 0.2 && last < 0.6, "about 300 ms: {seen:?}");
    assert!(seen.iter().all(|&(_, p)| (0.0..=1.0).contains(&p)), "{seen:?}");
    assert!(seen.windows(2).all(|w| w[1].1 >= w[0].1), "{seen:?}");
    for &(at, p) in &seen {
        // (What the curve says, give or take a frame.)
        let on_curve = |t: f64| gtk_smth::timed::Easing::EMPHASIZED.transform((t / 0.3).clamp(0.0, 1.0));
        assert!(p >= on_curve(at - 0.035) - 0.01 && p <= on_curve(at + 0.035) + 0.01, "on the curve at {at}: {seen:?}");
        if at > 0.12 {
            assert!(p > 0.8, "most of the way early: {seen:?}");
        }
    }
    assert!(t.is_finished());
    s.window.destroy();
}

fn container_transform_at_reduced_motion() {
    let settings = settings();
    let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") else { return };
    let before = settings.property_value("gtk-interface-reduced-motion");
    let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
    settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
    let s = BoundsScene::new();
    let t = s.layer.begin_transition();
    s.stack.set_visible_child_name("page");
    frames(&s.layer, 2);
    // Nothing moves and nothing grows: the two ends fade in their places, without a
    // box, a scrim or a shadow.
    let f = s.flight();
    assert!(f.crossfade && !f.bounds, "{f:?}");
    assert!(Drawn::of(&s.layer).is_none());
    s.landed();
    assert!(t.is_finished());
    assert!(close(Shot::of(&s.layer).bbox(is_red).expect("the page"), s.page_rect, 1.0));
    // An app's own gesture moves it, as a container transform.
    let t = s.seek_to("list");
    t.seek(0.5);
    frames(&s.layer, 2);
    assert!(s.flight().bounds && near(s.flight().openness, 0.5, 1e-9));
    assert!(Drawn::of(&s.layer).is_some());
    t.finish(true, 0.0);
    s.landed();
    s.window.destroy();
    settings.set_property_from_value("gtk-interface-reduced-motion", &before);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

/// Text in a container transform is drawn from pictures from the first frame on: the
/// renderer's first picture is made while nothing moves, of a container on screen, and
/// each end's is taken when the flight first looks at it.
fn container_transform_text_from_pictures() {
    let layer = TransitionLayer::new();
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).hexpand(true).vexpand(true).build();
    let row = SharedElement::new("mail");
    row.set_mode(SharedMode::Bounds);
    row.set_child(Some(gtk::Label::new(Some("A subject line\nand a line of the message")).upcast::<gtk::Widget>()));
    row.set_halign(gtk::Align::Start);
    row.set_valign(gtk::Align::Start);
    stack.add_named(&row, Some("list"));
    let page = SharedElement::new("mail");
    page.set_mode(SharedMode::Bounds);
    let text = gtk::Label::builder().label("The whole message.\n\nSeveral lines of it,\nas a page has.").hexpand(true).vexpand(true).build();
    page.set_child(Some(text.upcast::<gtk::Widget>()));
    stack.add_named(&page, Some("page"));
    layer.set_child(Some(&stack));
    let window = gtk::Window::builder().child(&layer).default_width(500).default_height(400).build();
    window.present();
    wait_for("shown", || row.is_mapped() && row.width() > 0);
    // At rest: the renderer's first picture, of the container that is there.
    wait_for("a picture of the row at rest", || row.has_picture());
    assert_eq!(layer.shared_picture_counts().0, 1);

    let go = |name: &str| {
        layer.begin_transition();
        stack.set_visible_child_name(name);
        let (mut pictures, mut all) = (0, 0);
        loop {
            frames(&layer, 1);
            let flights = layer.shared_flights();
            let Some(f) = flights.first() else { break };
            assert!(f.bounds);
            all += 1;
            pictures += f.as_picture as u32;
        }
        (pictures, all)
    };
    // The first opening: the row's picture is there, the page's is taken in the first
    // frame, not after a frame of looking at it.
    let (pictures, all) = go("page");
    assert!(all >= 4 && pictures == all, "{pictures} of {all} frames from pictures");
    assert!(page.has_picture());
    // (The row was hidden with its page; it is drawn from what was recorded of it.)
    let takes = layer.shared_picture_counts().0;
    assert!((2..=3).contains(&takes), "{takes}");
    // And back: the row is drawn again when its page is shown again, so its picture is
    // taken again, at first sight too; the page's is the one from before.
    let (pictures, all) = go("list");
    assert!(all >= 4 && pictures == all, "{pictures} of {all} frames from pictures");
    assert!(layer.shared_picture_counts().0 <= takes + 2);

    // `Never` stays live, and such a container isn't what the renderer is got ready with.
    window.destroy();
    let layer = TransitionLayer::new();
    let row = SharedElement::new("mail");
    row.set_mode(SharedMode::Bounds);
    row.set_picture(SharedPicture::Never);
    row.set_child(Some(gtk::Label::new(Some("A subject line")).upcast::<gtk::Widget>()));
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(300).default_height(200).build();
    window.present();
    wait_for("shown", || row.is_mapped() && row.width() > 0);
    // (Longer than the layer's pause before it takes a picture while nothing moves, a
    // timer of 30 ms: the time is what is tested, nothing comes to wait for.)
    std::thread::sleep(Duration::from_millis(80));
    frames(&layer, 3);
    assert!(!row.has_picture() && layer.shared_picture_counts().0 == 0);
    window.destroy();
}

/// The window hook's windows without libadwaita (this test doesn't load it): GTK's
/// window and application window with the hook, the content set as their child, named
/// in a `.ui` file; a layer in one flies its elements as in any window, and the hook
/// draws nothing of them (none is in a dialog).
fn windows_with_the_hook() {
    let window = gtk_smth::SmthWindow::new();
    assert!(window.is::<gtk::Window>() && !window.is_adwaita(), "GTK's window, libadwaita isn't here");
    assert_eq!(window.type_().name(), "SmthWindow");
    assert_eq!(gtk_smth::SmthApplicationWindow::static_type().parent(), Some(gtk::ApplicationWindow::static_type()));
    let builder = gtk::Builder::from_string(r#"<interface><object class="SmthWindow" id="w"><property name="title">From a .ui</property></object></interface>"#);
    let built: gtk_smth::SmthWindow = builder.object("w").expect("built");
    assert_eq!(built.title().as_deref(), Some("From a .ui"));
    built.destroy();

    let layer = TransitionLayer::new();
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).build();
    let small = SharedElement::new("box");
    small.set_child(Some(gtk::Box::builder().width_request(40).height_request(40).css_classes(["card"]).build()));
    small.set_halign(gtk::Align::Start);
    small.set_valign(gtk::Align::Start);
    let large = SharedElement::new("box");
    large.set_child(Some(gtk::Box::builder().width_request(200).height_request(160).css_classes(["card"]).build()));
    large.set_halign(gtk::Align::End);
    large.set_valign(gtk::Align::End);
    stack.add_named(&small, Some("a"));
    stack.add_named(&large, Some("b"));
    layer.set_child(Some(&stack));
    window.set_content(Some(&layer));
    assert_eq!(window.content().as_ref(), Some(layer.upcast_ref::<gtk::Widget>()));
    assert_eq!(window.child().as_ref(), Some(layer.upcast_ref::<gtk::Widget>()), "the content is the child");
    window.set_default_size(500, 400);
    window.present();
    wait_for("shown", || small.is_mapped() && small.width() > 0);
    frames(&layer, 2);
    layer.begin_transition();
    stack.set_visible_child_name("b");
    wait_for("flying", || layer.shared_flights().first().is_some_and(|f| f.stage == "flying" && f.progress > 0.2));
    let flight = layer.shared_flights()[0].clone();
    assert!(!flight.in_window, "drawn by the layer: no dialog in it");
    wait_for("landed", || layer.shared_flights().is_empty());
    window.destroy();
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
    let tests: [(&str, fn()); 20] = [
        ("flies_from_the_source_and_lands", flies_from_the_source_and_lands),
        ("back_through_a_stack_transition", back_through_a_stack_transition),
        ("scale_never_lays_out_on_the_way", scale_never_lays_out_on_the_way),
        ("interruption_keeps_place_and_speed", interruption_keeps_place_and_speed),
        ("seeking_and_cancelling", seeking_and_cancelling),
        ("waits_for_targets", waits_for_targets),
        ("holes_and_sources_that_stay", holes_and_sources_that_stay),
        ("clip_and_pictures", clip_and_pictures),
        ("pictures_are_kept_while_the_content_is_the_same", pictures_are_kept_while_the_content_is_the_same),
        ("text_flies_from_a_warm_picture_only", text_flies_from_a_warm_picture_only),
        ("keys_and_opting_out", keys_and_opting_out),
        ("slow_first_frame_does_not_skip_the_start", slow_first_frame_does_not_skip_the_start),
        ("container_transform_draws_its_parts", container_transform_draws_its_parts),
        ("container_transform_looks", container_transform_looks),
        ("software_effects_leave_the_gpu_alone", software_effects_leave_the_gpu_alone),
        ("container_transform_properties", container_transform_properties),
        ("container_transform_turned_around", container_transform_turned_around),
        ("container_transform_turned_before_its_open_end_showed", container_transform_turned_before_its_open_end_showed),
        ("container_transform_on_material_motion", container_transform_on_material_motion),
        ("windows_with_the_hook", windows_with_the_hook),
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
    for (name, test) in [
        ("the_layer_going_away_lands_everything", the_layer_going_away_lands_everything as fn()),
        ("a_picture_goes_with_the_theme", a_picture_goes_with_the_theme),
        ("reduced_motion_and_off", reduced_motion_and_off),
        ("container_transform_at_reduced_motion", container_transform_at_reduced_motion),
        ("container_transform_text_from_pictures", container_transform_text_from_pictures),
    ] {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
