//! Moving children: the `scale` size mode (laid out once at the final size, drawn scaled),
//! `move-as-picture` (a texture while moving), and children that move from one container
//! to another (`Departure`, `move_child_to`, bound models, plain GTK sources, the
//! `TransitionLayer`), at full and reduced motion, scrolled, right to left, and into
//! another window. GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, graphene, prelude::*, subclass::prelude::*};
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, Departure, ListLayout, ScaleFit, SizeMode, TileLayout, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

mod counted {
    use super::*;

    /// A bin that counts how often it is measured and laid out.
    #[derive(Default)]
    pub struct Counted {
        pub allocs: Cell<u32>,
        pub measures: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Counted {
        const NAME: &'static str = "TestMovesCounted";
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
            self.measures.set(self.measures.get() + 1);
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
    /// A card of wrapped text that counts its layouts.
    fn new(words: usize) -> Self {
        let this: Self = glib::Object::new();
        let text = (0..words).map(|k| format!("word{k}")).collect::<Vec<_>>().join(" ");
        let label = gtk::Label::builder().label(text).wrap(true).xalign(0.0).build();
        label.set_parent(&this);
        this
    }

    fn allocs(&self) -> u32 {
        self.imp().allocs.get()
    }

    fn reset(&self) {
        self.imp().allocs.set(0);
        self.imp().measures.set(0);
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

fn tiles(c: &AnimatedContainer) -> TileLayout {
    c.layout().downcast().expect("a tile layout")
}

fn animations() -> bool {
    gtk::Settings::default().unwrap().is_gtk_enable_animations()
}

/// A window with a 2-column grid of four wrapped-text cards, settled.
fn text_grid() -> (gtk::Window, AnimatedContainer, Vec<Counted>) {
    let c = AnimatedContainer::new();
    tiles(&c).set_columns(2);
    let cards: Vec<Counted> = (0..4).map(|_| Counted::new(60)).collect();
    for card in &cards {
        c.append(card, ChildLayout::default());
    }
    let window = gtk::Window::builder().child(&c).default_width(700).default_height(700).build();
    window.present();
    wait_for("settled", || c.width() > 0 && c.is_mapped() && !c.is_animating());
    frames(&c, 2);
    (window, c, cards)
}

fn scale_lays_out_once() {
    if !animations() {
        return;
    }
    let (window, c, cards) = text_grid();
    // Exact (the default): the text card is laid out at every in-between width.
    cards.iter().for_each(Counted::reset);
    tiles(&c).set_columns(3);
    wait_for("moving", || c.is_animating());
    frames(&c, 6);
    assert!(cards[1].allocs() > 3, "exact: laid out every frame ({})", cards[1].allocs());
    wait_for("settled", || !c.is_animating());

    // Scale: laid out once at the final width, then only the transform changes.
    c.set_size_mode(SizeMode::Scale);
    cards.iter().for_each(Counted::reset);
    tiles(&c).set_columns(2);
    wait_for("moving", || c.is_animating());
    frames(&c, 6);
    assert!(c.is_animating());
    assert!(cards[1].allocs() <= 1, "scale: laid out once ({})", cards[1].allocs());
    let item = c.item_for(&cards[1]).unwrap();
    let final_w = c.final_rects()[1].unwrap().w;
    assert_eq!(item.width() as f64, final_w.ceil(), "laid out at its final width");
    let drawn = c.drawn_placement(&cards[1]).unwrap().rect;
    assert!((drawn.w - final_w).abs() > 2.0, "still between widths: {} vs {final_w}", drawn.w);
    // Fill width: the item is drawn as wide as its box (the scale is in its transform, so
    // input and accessibility see where it is drawn).
    let b = item.compute_bounds(&c).unwrap();
    assert!((b.width() as f64 - drawn.w).abs() < 1.5, "scaled to the box: {} vs {}", b.width(), drawn.w);
    assert!((b.x() as f64 - drawn.x).abs() < 1.5);
    wait_for("settled", || !c.is_animating());
    assert!(cards[1].allocs() <= 2, "and at most once more when it settles ({})", cards[1].allocs());
    let b = item.compute_bounds(&c).unwrap();
    assert!((b.width() as f64 - final_w).abs() < 1.0, "unscaled when settled");

    // Contain keeps the aspect ratio inside the box.
    c.set_scale_fit(ScaleFit::Contain);
    tiles(&c).set_columns(3);
    wait_for("moving", || c.is_animating());
    frames(&c, 3);
    let drawn = c.drawn_placement(&cards[1]).unwrap().rect;
    let b = c.item_for(&cards[1]).unwrap().compute_bounds(&c).unwrap();
    assert!(b.width() as f64 <= drawn.w + 1.0 && b.height() as f64 <= drawn.h + 1.0, "inside the box");
    wait_for("settled", || !c.is_animating());
    window.destroy();
}

fn per_child_size_mode() {
    if !animations() {
        return;
    }
    let (window, c, cards) = text_grid();
    let item = c.item_for(&cards[1]).unwrap();
    item.set_size_mode(SizeMode::Scale);
    assert!(item.size_mode_set());
    cards.iter().for_each(Counted::reset);
    tiles(&c).set_columns(3);
    wait_for("moving", || c.is_animating());
    frames(&c, 6);
    assert!(cards[1].allocs() <= 1, "its own mode: scaled ({})", cards[1].allocs());
    assert!(cards[2].allocs() > 3, "the others: the container's mode ({})", cards[2].allocs());
    wait_for("settled", || !c.is_animating());
    // Unset: the container's mode again.
    item.set_size_mode_set(false);
    cards.iter().for_each(Counted::reset);
    tiles(&c).set_columns(2);
    wait_for("moving", || c.is_animating());
    frames(&c, 6);
    assert!(cards[1].allocs() > 3, "back to the container's mode ({})", cards[1].allocs());
    wait_for("settled", || !c.is_animating());
    window.destroy();
}

fn move_as_picture_draws_a_texture() {
    if !animations() {
        return;
    }
    let c = AnimatedContainer::new();
    tiles(&c).set_columns(2);
    c.set_size_mode(SizeMode::Scale);
    let draws = Rc::new(Cell::new(0_u32));
    let areas: Vec<gtk::DrawingArea> = (0..4)
        .map(|_| {
            let area = gtk::DrawingArea::builder().content_width(100).content_height(80).build();
            let d = draws.clone();
            area.set_draw_func(move |_, cr, w, h| {
                d.set(d.get() + 1);
                cr.set_source_rgb(0.2, 0.4, 0.8);
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
            });
            c.append(&area, ChildLayout::default());
            area
        })
        .collect();
    let window = gtk::Window::builder().child(&c).default_width(600).default_height(500).build();
    window.present();
    wait_for("settled", || c.is_mapped() && !c.is_animating());
    frames(&c, 2);

    // Live: content that changes mid-flight is drawn again.
    tiles(&c).set_columns(3);
    wait_for("moving", || c.is_animating());
    frames(&c, 2);
    let before = draws.get();
    for _ in 0..4 {
        areas[1].queue_draw();
        frames(&c, 1);
    }
    assert!(draws.get() > before, "live: redrawn while moving");
    assert!(!c.is_drawn_as_picture(&areas[1]));
    wait_for("settled", || !c.is_animating());

    // As a picture: a texture taken once; the child isn't drawn until it settles.
    c.set_move_as_picture(true);
    tiles(&c).set_columns(2);
    wait_for("a picture", || c.is_drawn_as_picture(&areas[1]));
    let before = draws.get();
    for _ in 0..4 {
        areas[1].queue_draw();
        frames(&c, 1);
        if !c.is_animating() {
            break;
        }
    }
    if c.is_animating() {
        assert_eq!(draws.get(), before, "a picture: not drawn while moving");
    }
    wait_for("settled", || !c.is_animating());
    frames(&c, 2);
    assert!(!c.is_drawn_as_picture(&areas[1]), "live again once settled");
    assert!(draws.get() > before, "drawn live again");
    window.destroy();
}

/// A card of a fixed size.
fn card(name: &str) -> gtk::Widget {
    gtk::Label::builder().label(name).width_request(160).height_request(60).name(name).build().upcast()
}

struct Board {
    window: gtk::Window,
    layer: Option<TransitionLayer>,
    a: AnimatedContainer,
    b: AnimatedContainer,
    sa: gtk::ScrolledWindow,
    cards: Vec<gtk::Widget>,
}

fn column() -> AnimatedContainer {
    let c = AnimatedContainer::new();
    c.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    c
}

/// Two list columns side by side, each in its own scrolled window (they clip), with or
/// without a transition layer around them; `n` cards in the left one.
fn board(n: usize, layer: bool) -> Board {
    let (a, b) = (column(), column());
    let cards: Vec<gtk::Widget> = (0..n).map(|k| card(&format!("card{k}"))).collect();
    for c in &cards {
        a.append(c, ChildLayout::default());
    }
    b.append(&card("b0"), ChildLayout::default());
    let sa = gtk::ScrolledWindow::builder().child(&a).hexpand(true).build();
    let sb = gtk::ScrolledWindow::builder().child(&b).hexpand(true).build();
    let row = gtk::Box::builder().spacing(40).homogeneous(true).build();
    row.append(&sa);
    row.append(&sb);
    let layer = layer.then(TransitionLayer::new);
    let window = gtk::Window::builder().default_width(800).default_height(500).build();
    match &layer {
        Some(l) => {
            l.set_child(Some(&row));
            window.set_child(Some(l));
        }
        None => window.set_child(Some(&row)),
    }
    window.present();
    wait_for("settled", || a.is_mapped() && b.is_mapped() && !a.is_animating() && !b.is_animating());
    frames(&a, 2);
    Board { window, layer, a, b, sa, cards }
}

/// Where `w` is drawn by `c`, in the window.
fn in_window(c: &AnimatedContainer, w: &impl IsA<gtk::Widget>, window: &gtk::Window) -> (f64, f64) {
    let r = c.drawn_placement(w).expect("a child").rect;
    let p = c.compute_point(window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    (p.x() as f64, p.y() as f64)
}

fn final_in_window(c: &AnimatedContainer, w: &impl IsA<gtk::Widget>, window: &gtk::Window) -> (f64, f64) {
    let n = c.layout_children().iter().position(|x| x == w.as_ref()).expect("a child");
    let r = c.final_rects()[n].unwrap();
    let p = c.compute_point(window, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
    (p.x() as f64, p.y() as f64)
}

fn dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt()
}

/// After one frame, a card that left `from` is drawn near there, far from its new place.
fn starts_near(to: &AnimatedContainer, w: &gtk::Widget, window: &gtk::Window, from: (f64, f64)) {
    frames(to, 1);
    let now = in_window(to, w, window);
    let target = final_in_window(to, w, window);
    let far = dist(from, target);
    assert!(far > 100.0, "a real move ({far})");
    assert!(dist(now, from) < far * 0.35, "starts where it was: {now:?}, was {from:?}, goes to {target:?}");
}

fn moves_between_containers() {
    if !animations() {
        return;
    }
    let board = board(4, true);
    let (a, b, layer) = (&board.a, &board.b, board.layer.as_ref().unwrap());
    let w = board.cards[1].clone();
    let from = in_window(a, &w, &board.window);
    let moved = a.move_child_to(&w, b, 0).expect("moved");
    assert_eq!(w.parent().as_ref(), Some(moved.upcast_ref()));
    assert_eq!(a.n_fading(), 0, "no picture left behind: the widget itself flies");
    assert!(b.is_flying(&w));
    starts_near(b, &w, &board.window, from);
    assert_eq!(layer.n_flights(), 1, "drawn by the layer, above both scrolled windows");
    // The layer draws it outside the receiving column's scrolled window.
    let sb = b.ancestor(gtk::ScrolledWindow::static_type()).unwrap();
    let sb_bounds = sb.compute_bounds(layer).unwrap();
    let flight = layer.flight_bounds()[0];
    assert!(flight.x() < sb_bounds.x() - 10.0, "outside the receiver's clip: {flight:?} vs {sb_bounds:?}");
    wait_for("landing", || !b.is_flying(&w) && !b.is_animating());
    frames(b, 2);
    assert_eq!(layer.n_flights(), 0, "landed: drawn in place again");
    let landed = in_window(b, &w, &board.window);
    assert!(dist(landed, final_in_window(b, &w, &board.window)) < 1.0);

    // Remove and add in one turn: the same.
    let w2 = board.cards[2].clone();
    let from = in_window(a, &w2, &board.window);
    a.remove(&w2);
    b.append(&w2, ChildLayout::default());
    assert!(b.is_flying(&w2));
    starts_near(b, &w2, &board.window, from);
    wait_for("landing", || !b.is_animating());

    // Moved on before the receiver laid it out once (a busy machine: no frame between
    // the two moves): it flies from where it really was, not from the middle receiver.
    let c = column();
    let row = board.layer.as_ref().unwrap().child().unwrap().downcast::<gtk::Box>().unwrap();
    let sc = gtk::ScrolledWindow::builder().child(&c).hexpand(true).build();
    row.append(&sc);
    wait_for("mapped", || c.is_mapped() && !a.is_animating() && !b.is_animating());
    frames(&c, 2);
    let w4 = board.cards[3].clone();
    let from = in_window(a, &w4, &board.window);
    a.move_child_to(&w4, b, 0).unwrap();
    assert!(b.drawn_placement(&w4).is_some_and(|p| p.rect.w == 0.0), "not laid out in b yet");
    b.move_child_to(&w4, &c, 0).unwrap();
    assert!(c.is_flying(&w4), "the departure goes on");
    starts_near(&c, &w4, &board.window, from);
    wait_for("landing", || !c.is_animating() && !b.is_animating());
    c.move_child_to(&w4, a, -1).unwrap();
    wait_for("back", || !a.is_animating() && !c.is_animating());
    frames(a, 2);

    // In different turns: no flight (it just grows in).
    let w3 = board.cards[3].clone();
    a.remove(&w3);
    frames(a, 2);
    b.append(&w3, ChildLayout::default());
    assert!(!b.is_flying(&w3), "a later add doesn't fly");
    wait_for("settled", || !b.is_animating() && !a.is_animating());

    // Focus moves with it.
    let w0 = board.cards[0].clone();
    a.item_for(&w0).unwrap().grab_focus();
    let moved = a.move_child_to(&w0, b, -1).unwrap();
    assert_eq!(gtk::prelude::GtkWindowExt::focus(&board.window).as_ref(), Some(moved.upcast_ref()), "focus follows the moved child");
    wait_for("settled", || !b.is_animating());
    board.window.destroy();
}

/// The receiver's `accept-arrivals` off: a child moved in fades out where it was and grows
/// in at its new place; an explicit departure still flies; `Departure::forget` opts one
/// move out while it is on.
fn accept_arrivals_opt_out() {
    if !animations() {
        return;
    }
    let board = board(4, true);
    let (a, b, layer) = (&board.a, &board.b, board.layer.as_ref().unwrap());
    assert!(b.accept_arrivals(), "on by default");
    b.set_property("accept-arrivals", false);
    assert!(!b.accept_arrivals());
    let w = board.cards[0].clone();
    let at = final_in_window(a, &w, &board.window);
    a.move_child_to(&w, b, 0).expect("moved");
    assert!(!b.is_flying(&w), "off: it doesn't fly");
    assert_eq!(a.n_fading(), 1, "off: the old place fades out");
    frames(b, 1);
    assert_eq!(layer.n_flights(), 0, "off: nothing for the layer");
    let now = in_window(b, &w, &board.window);
    assert!(dist(now, at) > 100.0, "off: drawn at its new place, not where it was ({now:?}, was {at:?})");
    let h = b.drawn_placement(&w).unwrap().rect.h;
    assert!(h < 59.0, "off: grows in like a new child ({h})");
    wait_for("settled", || !a.is_animating() && !b.is_animating() && a.n_fading() == 0);

    // Remove and add in one turn: the same.
    let w1 = board.cards[1].clone();
    a.remove(&w1);
    b.append(&w1, ChildLayout::default());
    assert!(!b.is_flying(&w1));
    assert_eq!(a.n_fading(), 1);
    wait_for("settled", || !a.is_animating() && !b.is_animating() && a.n_fading() == 0);

    // An explicit departure is this move's own opt-in.
    let w2 = board.cards[2].clone();
    let from = in_window(a, &w2, &board.window);
    let departure = Departure::capture(&w2).unwrap();
    a.remove(&w2);
    b.insert_from(&w2, 0, ChildLayout::default(), departure);
    assert!(b.is_flying(&w2), "insert_from flies even with accept-arrivals off");
    starts_near(b, &w2, &board.window, from);
    wait_for("settled", || !a.is_animating() && !b.is_animating() && a.n_fading() == 0);

    // On again, `Departure::forget` opts one move out.
    b.set_accept_arrivals(true);
    let w3 = board.cards[3].clone();
    a.remove(&w3);
    assert!(Departure::forget(&w3), "the removal left a departure");
    assert!(!Departure::forget(&w3), "only once");
    b.append(&w3, ChildLayout::default());
    assert!(!b.is_flying(&w3), "forgotten: it doesn't fly");
    assert_eq!(a.n_fading(), 1, "forgotten: the old place fades out");
    wait_for("settled", || !a.is_animating() && !b.is_animating() && a.n_fading() == 0);
    board.window.destroy();
}

/// Drag `w` in `c` from its middle by `steps` of (dx, dy), letting the container see each
/// motion (as a pointer would). Returns where the pointer ended (container coordinates).
fn drag_by(c: &AnimatedContainer, w: &impl IsA<gtk::Widget>, steps: usize, d: (f64, f64)) -> (f64, f64) {
    let r = c.drawn_placement(w).expect("a child").rect;
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    assert!(c.script_drag_begin((x, y)), "a drag can start on the child");
    let mut p = (x, y);
    for k in 1..=steps {
        p = (x + d.0 * k as f64, y + d.1 * k as f64);
        c.script_drag_to(p);
        frames(c, 1);
    }
    p
}

/// A child dragged within its container is drawn by the layer from the moment it is
/// picked up: above the column next to it, not cut off by its own scrolled window; back
/// in place once it settled.
fn dragged_child_is_drawn_above() {
    let board = board(3, true);
    let (a, layer) = (&board.a, board.layer.as_ref().unwrap());
    a.set_reorderable(true);
    let w = board.cards[0].clone();
    assert_eq!(layer.n_flights(), 0);
    drag_by(a, &w, 8, (30.0, 2.0));
    frames(a, 2);
    assert_eq!(layer.n_flights(), 1, "the dragged child is drawn by the layer");
    let sa = board.sa.compute_bounds(layer).unwrap();
    let flight = layer.flight_bounds()[0];
    assert!(flight.x() + flight.width() > sa.x() + sa.width() + 100.0, "over the next column, outside its own clip: {flight:?} vs {sa:?}");
    a.script_drag_end(true);
    frames(a, 1);
    assert_eq!(layer.n_flights(), 1, "still drawn by the layer while it settles");
    // Settled: drawn in place again.
    wait_for("drawn in place", || !a.is_animating() && layer.n_flights() == 0);
}

/// Every built-in layout that reorders can drag a child out (the container's
/// `can-drag-out`, the default `drag_position`): only with the switch on, only well past
/// the visible part, in both text directions; a child the handler takes away leaves no
/// picture.
fn drag_out_of_every_layout() {
    if !animations() {
        return;
    }
    type Make = fn() -> AnimatedLayoutManager;
    let layouts: [(&str, Make); 6] = [
        ("grid", || gtk_smth::GridLayout::new().upcast()),
        ("flow", || gtk_smth::FlowLayout::new().upcast()),
        ("list", || ListLayout::new().upcast()),
        ("masonry", || gtk_smth::MasonryLayout::new().upcast()),
        ("featured", || gtk_smth::FeaturedLayout::new().upcast()),
        ("pane", || gtk_smth::PaneLayout::new().upcast()),
    ];
    for rtl in [false, true] {
        for (name, make) in &layouts {
            let c = AnimatedContainer::new();
            c.set_layout(make());
            c.set_reorderable(true);
            if rtl {
                c.set_direction(gtk::TextDirection::Rtl);
            }
            let cards: Vec<gtk::Widget> = (0..3).map(|k| card(&format!("{name}{k}"))).collect();
            for w in &cards {
                c.append(w, ChildLayout::default());
            }
            // Room around the container, so the pointer can leave it inside the window.
            let frame = gtk::Box::builder().margin_start(200).margin_end(200).margin_top(100).margin_bottom(100).build();
            c.set_hexpand(true);
            frame.append(&c);
            let window = gtk::Window::builder().child(&frame).default_width(1000).default_height(600).build();
            window.present();
            wait_for("settled", || c.is_mapped() && !c.is_animating());
            frames(&c, 2);
            let out: Rc<std::cell::RefCell<Vec<gtk::Widget>>> = Rc::default();
            let o = out.clone();
            c.connect_drag_out(move |c, item, _, _| {
                let w = item.child().unwrap();
                o.borrow_mut().push(w.clone());
                c.remove(&w);
            });
            // Out towards the end side (right in left to right, left in right to left).
            let side = if rtl { -1.0 } else { 1.0 };
            let steps = (c.width() as f64 / 40.0) as usize + 4;
            let step = (side * 40.0, 0.0);

            // Off (the default): the drag stays a drag, however far it goes.
            assert!(!c.can_drag_out(), "{name}: off by default");
            drag_by(&c, &cards[1], steps, step);
            assert!(out.borrow().is_empty(), "{name}: no drag-out with can-drag-out off");
            assert!(c.dragged_child().is_some(), "{name}: still dragging");
            c.script_drag_end(false);
            wait_for("back in place", || {
                frames(&c, 1);
                !c.is_animating() && c.drawn_placement(&cards[1]).map(|p| p.rect) == c.final_rects()[1]
            });

            // On: it leaves once the pointer is well past the visible part (4 × the drag
            // threshold), not before.
            c.set_can_drag_out(true);
            assert!(c.property::<bool>("can-drag-out"), "{name}: the GObject property");
            let r = c.drawn_placement(&cards[1]).unwrap().rect;
            let (x0, y0) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
            assert!(c.script_drag_begin((x0, y0)));
            let w = c.width() as f64;
            let past = |by: f64| if rtl { -by } else { w + by };
            for x in [x0 + side * 10.0, x0 + side * 20.0, past(0.0), past(20.0)] {
                c.script_drag_to((x, y0));
                frames(&c, 1);
            }
            assert!(out.borrow().is_empty(), "{name}: 20 px past the edge it is still a drag");
            assert!(c.dragged_child().is_some(), "{name}: still dragging near the edge");
            c.script_drag_to((past(60.0), y0));
            frames(&c, 1);
            assert_eq!(out.borrow().as_slice(), &cards[1..2], "{name} (rtl {rtl}): dragged out");
            assert!(c.dragged_child().is_none(), "{name}: the drag ended");
            assert_eq!(c.layout_children().len(), 2, "{name}: the handler took it away");
            assert_eq!(c.n_fading(), 0, "{name}: no picture left behind (the drag icon carries it)");
            wait_for("settled", || !c.is_animating());

            // Removed later (not in the handler), a child fades out as usual.
            c.remove(&cards[0]);
            assert_eq!(c.n_fading(), 1, "{name}: a plain removal still fades");
            window.destroy();
        }
    }
}

/// `can-drag-out` is the container's, like `reorderable`: it survives swapping the layout
/// (and a layout's own `drag_position`, the tab strip's, follows it too), and turned off
/// mid-way no child leaves, whatever the layout says.
fn can_drag_out_survives_a_layout_swap() {
    if !animations() {
        return;
    }
    let c = AnimatedContainer::new();
    c.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    c.set_reorderable(true);
    c.set_can_drag_out(true);
    let cards: Vec<gtk::Widget> = (0..3).map(|k| card(&format!("s{k}"))).collect();
    for w in &cards {
        c.append(w, ChildLayout::default());
    }
    let frame = gtk::Box::builder().margin_start(200).margin_end(200).margin_top(100).margin_bottom(100).build();
    c.set_hexpand(true);
    frame.append(&c);
    let window = gtk::Window::builder().child(&frame).default_width(1000).default_height(600).build();
    window.present();
    let out: Rc<std::cell::RefCell<Vec<gtk::Widget>>> = Rc::default();
    let o = out.clone();
    c.connect_drag_out(move |_, item, _, _| o.borrow_mut().push(item.child().unwrap()));
    let drag_far = |c: &AnimatedContainer, w: &gtk::Widget| {
        wait_for("settled", || c.is_mapped() && !c.is_animating());
        frames(c, 2);
        let r = c.drawn_placement(w).unwrap().rect;
        let (x0, y0) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        assert!(c.script_drag_begin((x0, y0)));
        for k in 1..=8 {
            c.script_drag_to((x0 + 15.0 * k as f64, y0));
            frames(c, 1);
        }
        c.script_drag_to((c.width() as f64 + 80.0, y0));
        frames(c, 1);
        if c.dragged_child().is_some() {
            c.script_drag_end(false);
        }
    };
    for (name, layout) in [
        ("grid", gtk_smth::GridLayout::new().upcast::<AnimatedLayoutManager>()),
        ("flow", gtk_smth::FlowLayout::new().upcast()),
        ("tab strip", gtk_smth::TabStripLayout::new().upcast()),
    ] {
        out.borrow_mut().clear();
        c.set_layout(&layout);
        assert!(c.can_drag_out(), "{name}: kept across the swap");
        drag_far(&c, &cards[1]);
        assert_eq!(out.borrow().as_slice(), &cards[1..2], "{name}: the new layout drags out with the container's switch");
    }
    // Off: the same drag stays a drag.
    out.borrow_mut().clear();
    c.set_can_drag_out(false);
    c.set_layout(ListLayout::new().upcast_ref::<AnimatedLayoutManager>());
    drag_far(&c, &cards[1]);
    assert!(out.borrow().is_empty(), "off: nothing leaves");
    window.destroy();
}

/// A drag out that is cancelled: put back with `DragReturn`'s departure, the child flies
/// into its old place from where the pointer let it go (not growing in there), at full
/// motion; at reduced motion it fades in at its place, with animations off it is just
/// there.
fn cancelled_drag_flies_back() {
    let settings = gtk::Settings::default().unwrap();
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let board = board(3, true);
    let (a, window) = (&board.a, &board.window);
    a.set_reorderable(true);
    a.set_can_drag_out(true);
    let back: Rc<std::cell::RefCell<Option<(gtk_smth::DragReturn, gtk::Widget, usize)>>> = Rc::default();
    let bk = back.clone();
    a.connect_drag_out(move |c, item, x, y| {
        let w = item.child().unwrap();
        let index = c.layout_children().iter().position(|x| x == &w).unwrap();
        let r = c.drawn_placement(item).unwrap().rect;
        let hotspot = c.drag_out_hotspot().expect("a hotspot in the handler");
        bk.replace(Some((gtk_smth::DragReturn::new(c, x, y, hotspot, (r.w, r.h)), w.clone(), index)));
        c.remove(&w);
    });
    let cancel = |level: &str| -> (gtk::Widget, gtk_smth::Rect) {
        wait_for("calm", || !a.is_animating() && a.n_fading() == 0 && board.layer.as_ref().unwrap().n_flights() == 0);
        frames(a, 2);
        let w = a.layout_children()[1].clone();
        drag_by(a, &w, 12, (40.0, 8.0));
        let (ret, w2, index) = back.take().unwrap_or_else(|| panic!("{level}: dragged out"));
        assert_eq!(w2, w);
        // The pointer goes on (over the other column), then the drag is cancelled there.
        ret.moved(a, a.width() as f64 + 150.0, 120.0);
        let held = ret.bounds();
        // A part of the drag icon (one child of several it carries): offset in it.
        let part = ret.departure_part((10.0, 2.0), (held.w / 2.0, held.h)).expect("a part").bounds();
        let d = ret.departure().expect("a departure");
        let whole = d.bounds();
        assert!((part.x - whole.x - 10.0).abs() < 0.5 && (part.y - whole.y - 2.0).abs() < 0.5 && (part.w - held.w / 2.0).abs() < 0.5, "{part:?} in {whole:?}");
        a.insert_from(&w, index as i32, ChildLayout::default(), d);
        frames(a, 1);
        (w, held)
    };

    // Full motion: from the box under the pointer, flying, not fading or growing in.
    let (w, held) = cancel("full");
    let r = a.drawn_placement(&w).unwrap().rect;
    assert!(a.is_flying(&w), "it flies back");
    let home = a.final_rects()[1].unwrap();
    assert!(held.x > home.x + 200.0, "let go far from its place: {held:?}, {home:?}");
    assert!(dist((r.x, r.y), (held.x, held.y)) < 40.0, "from where the pointer let it go: {r:?}, held at {held:?}");
    assert_eq!(a.shown_fraction(&w), Some(1.0), "not faded in");
    assert!(r.w > 0.5 * a.final_rects()[1].unwrap().w, "not grown in from nothing: {r:?}");
    wait_for("landed", || {
        frames(a, 1);
        !a.is_animating() && !a.is_flying(&w)
    });
    assert!(dist(in_window(a, &w, window), final_in_window(a, &w, window)) < 1.0, "in its old place");
    assert_eq!(a.layout_children()[1], w, "at its old index");

    // Reduced motion: it fades in at its place.
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        let (w, _) = cancel("reduced");
        assert!(!a.is_flying(&w), "reduced: nothing flies");
        assert!(a.shown_fraction(&w).unwrap() < 1.0, "reduced: it fades in");
        assert!(dist(in_window(a, &w, window), final_in_window(a, &w, window)) < 1.0, "reduced: in its place at once");
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    // Off: just there.
    settings.set_gtk_enable_animations(false);
    let (w, _) = cancel("off");
    assert!(!a.is_flying(&w) && !a.is_animating(), "off: back at once");
    settings.set_gtk_enable_animations(true);
    window.destroy();
}

/// A drag cancelled over another window of the app: the pointer crossed into it from the
/// drag's window, so where that window sits is known, and the child flies back from the
/// place it was let go there, mapped into its own window (outside it). Crossing over a gap
/// (more than a quarter of a second between the windows) tells nothing: the last place
/// known is kept.
fn cancelled_over_another_window() {
    if !animations() {
        return;
    }
    let board = board(3, true);
    let (a, window) = (&board.a, &board.window);
    let other = gtk::Window::builder().default_width(300).default_height(200).build();
    let label = gtk::Label::new(Some("another window"));
    other.set_child(Some(&label));
    other.present();
    wait_for("the other window", || label.is_mapped());
    let w = a.layout_children()[1].clone();
    let r = a.final_rects()[1].unwrap();
    // The window's right edge in the container's coordinates, at the card's height.
    let edge = window.compute_point(a, &graphene::Point::new(window.width() as f32, 0.0)).unwrap().x() as f64;
    let start = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let back = gtk_smth::DragReturn::new(a, start.0, start.1, (r.w / 2.0, r.h / 2.0), (r.w, r.h));
    // Dragged out: it leaves the column.
    a.remove(&w);
    wait_for("closed the gap", || {
        frames(a, 1);
        !a.is_animating() && a.n_fading() == 0
    });
    let now = glib::monotonic_time();
    // In the drag's window, heading right at 1000 px/s, out at its right edge...
    let wx = window.width() as f64;
    for (k, x) in [wx - 60.0, wx - 40.0, wx - 20.0, wx - 1.0].into_iter().enumerate() {
        back.seen_at(window, x, 100.0, now - 100_000 + k as i64 * 20_000);
    }
    // ...into the other window at its left edge 20 ms later: it sits about 15 px to the
    // right of the first.
    back.seen_at(&other, 1.0, 120.0, now - 20_000);
    // Let go 200 px into it.
    back.seen_at(&other, 200.0, 120.0, now);
    let held = back.bounds();
    let cx = held.x + r.w / 2.0;
    assert!(cx > edge + 180.0 && cx < edge + 260.0, "let go beyond the window's right edge: {held:?}, edge {edge}");
    let window_y = |y: f64| a.compute_point(window, &graphene::Point::new(0.0, y as f32)).unwrap().y() as f64;
    // It came in 20 px lower in the other window than it left the first: let go at the
    // height it came in, that is where it left.
    assert!((window_y(held.y + r.h / 2.0) - 100.0).abs() < 2.0, "at the height it was let go: {held:?}");
    let d = back.departure().expect("a departure in the drag's window");
    a.insert_from(&w, 1, ChildLayout::default(), d);
    frames(a, 1);
    assert!(a.is_flying(&w), "it flies back");
    let drawn = a.drawn_placement(&w).unwrap().rect;
    assert!(drawn.x > edge - 40.0, "from outside the window, where it was let go: {drawn:?}, edge {edge}");
    wait_for("landed", || {
        frames(a, 1);
        !a.is_animating() && !a.is_flying(&w)
    });
    assert!(dist(in_window(a, &w, window), final_in_window(a, &w, window)) < 1.0, "in its old place");

    // Over a gap: the pointer left the window and came into the other one half a second
    // later. Where that one sits isn't known: the last place known (the edge) is kept.
    let back = gtk_smth::DragReturn::new(a, start.0, start.1, (r.w / 2.0, r.h / 2.0), (r.w, r.h));
    let now = glib::monotonic_time();
    back.seen_at(window, wx - 1.0, 100.0, now - 600_000);
    back.seen_at(&other, 1.0, 120.0, now - 100_000);
    back.seen_at(&other, 200.0, 120.0, now);
    let held = back.bounds();
    assert!((held.x + r.w / 2.0 - (edge - 1.0)).abs() < 2.0, "the last place known, at the edge: {held:?}, edge {edge}");
    other.destroy();
    window.destroy();
}

/// `with_drop_on_nothing` offers the app's own formats and
/// `application/x-rootwindow-drop`; only a request for that one (what GNOME's compositor
/// sends for a drag let go over no window) makes `dropped_on_nothing` true.
fn drop_on_nothing_format() {
    let label = gtk::Label::new(None);
    let back = gtk_smth::DragReturn::new(&label, 0.0, 0.0, (0.0, 0.0), (10.0, 10.0));
    let content = back.with_drop_on_nothing(&gdk::ContentProvider::for_value(&"card".to_value()));
    let formats = content.formats();
    assert!(formats.contain_mime_type("application/x-rootwindow-drop"), "offered: {formats}");
    assert!(formats.contains_type(glib::Type::STRING), "the app's own value too: {formats}");
    let write = |mime: &str| {
        let stream = gio::MemoryOutputStream::new_resizable();
        glib::MainContext::default().block_on(content.write_mime_type_future(mime, &stream, glib::Priority::DEFAULT))
    };
    // Something else asked for (not offered here, so it fails): not on nothing.
    let _ = write("text/plain;charset=utf-8");
    assert!(!back.dropped_on_nothing(), "another format asked for: not on nothing");
    write("application/x-rootwindow-drop").expect("written");
    assert!(back.dropped_on_nothing(), "the compositor asked for it");
}

/// A cancel with `NoTarget` (X11) is a drop on nothing only over none of the app's
/// windows: GDK's X11 drag also says `NoTarget` for a release over one of them that it
/// hadn't asked yet, and that drop was meant for the window.
fn no_target_over_a_window() {
    let window = gtk::Window::builder().default_width(200).default_height(100).build();
    let label = gtk::Label::new(Some("a window"));
    window.set_child(Some(&label));
    window.present();
    wait_for("the window", || label.is_mapped());
    let back = gtk_smth::DragReturn::new(&label, 0.0, 0.0, (0.0, 0.0), (10.0, 10.0));
    let surface = window.surface().expect("a mapped window has a surface");
    back.no_target_over(Some(&surface));
    assert!(!back.dropped_on_nothing(), "over the app's window: not on nothing");
    back.no_target_over(None);
    assert!(back.dropped_on_nothing(), "over no window of the app");
    // A real drag begun from this window: over the window it started from, it is still
    // the app's window (only the drag icon doesn't count).
    let device = WidgetExt::display(&window).default_seat().and_then(|s| s.pointer()).expect("a pointer");
    let drag = gdk::Drag::begin(&surface, &device, &gdk::ContentProvider::for_value(&"card".to_value()), gdk::DragAction::MOVE, 5.0, 5.0)
        .expect("a drag");
    assert_eq!(drag.surface(), surface, "the drag's origin surface is the window's");
    back.no_target_over_during(&drag, Some(&surface));
    assert!(!back.dropped_on_nothing(), "over the window the drag started from: not on nothing");
    if let Some(icon) = drag.drag_surface() {
        back.no_target_over_during(&drag, Some(&icon));
        assert!(back.dropped_on_nothing(), "over the drag icon only: on nothing");
    }
    drag.drop_done(false);
    // A popup of the window (a menu, a popover) is part of it.
    // Not modal: nothing to give the focus back to when it closes.
    let popover = gtk::Popover::builder().autohide(false).build();
    popover.set_child(Some(&gtk::Label::new(Some("popup"))));
    popover.set_parent(&label);
    popover.popup();
    wait_for("the popover", || popover.is_mapped());
    let popup = popover.native().and_then(|n| n.surface()).expect("a mapped popover has a surface");
    assert_ne!(popup, surface, "a surface of its own");
    back.no_target_over(Some(&popup));
    assert!(!back.dropped_on_nothing(), "over the window's popover: not on nothing");
    popover.popdown();
    wait_for("the popover gone", || !popover.is_mapped());
    popover.unparent();
    window.destroy();
}

/// Whether GTK tells assistive technologies `accessible` is hidden (the AT-SPI backend then
/// leaves it out of the tree, `gtk_accessible_should_present`).
fn a11y_hidden(accessible: &impl IsA<gtk::Accessible>) -> bool {
    use glib::translate::ToGlibPtr;
    // SAFETY: GTK's test helper takes the expected value as a gboolean vararg and returns
    // NULL when it matches, or a message we own.
    unsafe {
        let message = gtk::ffi::gtk_test_accessible_check_state(
            accessible.as_ref().to_glib_none().0,
            gtk::ffi::GTK_ACCESSIBLE_STATE_HIDDEN,
            glib::ffi::GTRUE,
        );
        if message.is_null() {
            true
        } else {
            glib::ffi::g_free(message.cast());
            false
        }
    }
}

/// The stand-in that holds the gap for a drop isn't there for screen readers: hidden from
/// the accessibility tree and left out of the positions (the others stay "n of 3"); the
/// child that takes over (the stand-in itself, or with a model the new child) joins with
/// its right position, and a drag that only passes leaves the positions as they were.
fn drop_stand_in_is_hidden_from_screen_readers() {
    if !animations() {
        return;
    }
    let board = board(1, true);
    let (a, b, window) = (&board.a, &board.b, &board.window);
    for k in 1..3 {
        b.append(&card(&format!("b{k}")), ChildLayout::default());
    }
    wait_for("settled", || !b.is_animating());
    frames(b, 2);
    let others = b.layout_children();
    let positions = |b: &AnimatedContainer, ws: &[gtk::Widget]| ws.iter().map(|w| b.accessible_position(w)).collect::<Vec<_>>();
    assert_eq!(positions(b, &others), [Some((1, 3)), Some((2, 3)), Some((3, 3))]);

    let w = board.cards[0].clone();
    a.remove(&w);
    let r = b.final_rects()[1].unwrap();
    let item = b.begin_drop(&w, r.x + 30.0, r.y + 10.0, (20.0, 20.0)).expect("a place opens");
    assert!(a11y_hidden(&item), "the stand-in is hidden from the accessibility tree from the start");
    frames(b, 3);
    assert!(a11y_hidden(&item), "and stays hidden while the gap moves");
    assert_eq!(b.accessible_position(&w), None, "no position for the stand-in");
    assert_eq!(positions(b, &others), [Some((1, 3)), Some((2, 3)), Some((3, 3))], "the others don't count it");
    for o in &others {
        assert!(!a11y_hidden(o), "the others are there");
    }
    let at = b.layout_children().iter().position(|c| c == &w).unwrap();
    b.finish_drop().expect("dropped");
    assert!(!a11y_hidden(&item), "dropped: a child now");
    frames(b, 1);
    assert_eq!(b.accessible_position(&w), Some((at as i32 + 1, 4)), "with its position");
    let mut expected: Vec<Option<(i32, i32)>> = (1..=3).map(|k| Some((k, 4))).collect();
    for e in expected.iter_mut().skip(at) {
        *e = e.map(|(p, n)| (p + 1, n));
    }
    assert_eq!(positions(b, &others), expected, "the others renumbered around it");

    // Passing by: nothing changes for screen readers.
    let passer = card("passer");
    let item = b.begin_drop(&passer, r.x + 30.0, r.y + 10.0, (20.0, 20.0)).unwrap();
    frames(b, 2);
    assert!(a11y_hidden(&item));
    assert_eq!(b.accessible_position(&passer), None);
    assert_eq!(b.accessible_position(&w), Some((at as i32 + 1, 4)), "the positions stay");
    b.cancel_drop();
    window.destroy();

    // With a bound model: the new child that takes over is there, with its position; the
    // stand-in never was.
    let store = gio::ListStore::new::<gtk::StringObject>();
    for n in ["p", "q", "r"] {
        store.append(&gtk::StringObject::new(n));
    }
    let c = column();
    c.bind_model(Some(&store), |o| card(&o.downcast_ref::<gtk::StringObject>().unwrap().string()));
    let window = gtk::Window::builder().child(&c).default_width(400).default_height(500).build();
    window.present();
    wait_for("mapped", || c.is_mapped() && !c.is_animating());
    frames(&c, 2);
    let r = c.final_rects()[0].unwrap();
    let stand_in = card("dropped");
    let item = c.begin_drop(&stand_in, r.x + 30.0, r.y + 10.0, (20.0, 20.0)).unwrap();
    frames(&c, 2);
    assert!(a11y_hidden(&item));
    let new = c.finish_drop_with(|position| store.insert(position, &gtk::StringObject::new("dropped"))).expect("taken over");
    assert!(!a11y_hidden(&new), "the new child is there");
    frames(&c, 1);
    let at = c.layout_children().iter().position(|w| Some(w) == new.child().as_ref()).unwrap();
    assert_eq!(c.accessible_position(&new), Some((at as i32 + 1, 4)), "with its position");
    assert_eq!(c.layout_children().len(), 4, "the stand-in left");
    window.destroy();
}

/// A child dragged in from outside makes room (the others glide apart), follows the
/// pointer and settles from where it is let go; with a bound model through
/// `finish_drop_with`. Its position in the set is right for screen readers.
fn drop_in_settles_from_the_pointer() {
    if !animations() {
        return;
    }
    let board = board(3, true);
    let (a, b, window) = (&board.a, &board.b, &board.window);
    // Two more in b.
    for k in 1..3 {
        b.append(&card(&format!("b{k}")), ChildLayout::default());
    }
    wait_for("settled", || !b.is_animating());
    frames(b, 2);
    let first_y = b.final_rects()[0].unwrap().y;
    // Over the first card in b, held 20 px in from its corner.
    let w = board.cards[0].clone();
    a.remove(&w);
    wait_for("settled", || !a.is_animating() && a.n_fading() == 0);
    let r0 = b.final_rects()[0].unwrap();
    let (x, y) = (r0.x + 30.0, r0.y + 20.0);
    let item = b.begin_drop(&w, x, y, (20.0, 20.0)).expect("a place opens");
    assert_eq!(b.drop_child().as_ref(), Some(&item));
    assert_eq!(b.layout_children()[0], w, "it takes the place of the card under the pointer");
    let moved_y = b.final_rects()[1].unwrap().y;
    assert!(moved_y > first_y + 30.0, "the others make room ({first_y} -> {moved_y})");
    frames(b, 3);
    assert!(b.is_animating(), "they glide apart");
    // It follows the pointer down past the second card.
    let target = b.final_rects()[2].unwrap();
    let (px, py) = (x, target.y + target.h / 2.0);
    for k in 1..=8 {
        b.drop_motion(x, y + (py - y) * k as f64 / 8.0);
        frames(b, 1);
    }
    let at = b.layout_children().iter().position(|c| c == &w).unwrap();
    assert!(at >= 1, "the gap follows the pointer (at {at})");
    let dropped = b.finish_drop().expect("dropped");
    assert_eq!(dropped, item);
    frames(b, 1);
    let drawn = b.drawn_placement(&w).unwrap().rect;
    let held = (px - 20.0, py - 20.0);
    assert!(dist((drawn.x, drawn.y), held) < 25.0, "settles from where it was let go: {drawn:?}, held at {held:?}");
    let pos = b.accessible_position(&w).expect("in the set");
    assert_eq!(pos, (at as i32 + 1, 4), "its position in the set");
    wait_for("settled", || !b.is_animating());
    let fin = final_in_window(b, &w, window);
    assert!(dist(in_window(b, &w, window), fin) < 1.0, "landed");
    assert_eq!(b.layout_children().len(), 4);

    // A drag that only passes by leaves no trace.
    let passer = card("passer");
    b.begin_drop(&passer, x, y, (20.0, 20.0)).unwrap();
    frames(b, 2);
    b.cancel_drop();
    assert!(passer.parent().is_none(), "the stand-in left");
    wait_for("settled", || !b.is_animating());
    assert_eq!(b.layout_children().len(), 4);
    assert_eq!(b.n_fading(), 0, "no picture of it");
    window.destroy();

    // Bound models: the drag-out handler takes the item out of one store, the drop puts it
    // into the other where the stand-in made room; the new widget settles from the pointer.
    let strings = |names: &[&str]| {
        let store = gio::ListStore::new::<gtk::StringObject>();
        for n in names {
            store.append(&gtk::StringObject::new(n));
        }
        store
    };
    let (ma, mb) = (strings(&["x", "y", "z"]), strings(&["p", "q"]));
    let (a2, b2) = (column(), column());
    let make = |o: &glib::Object| card(&o.downcast_ref::<gtk::StringObject>().unwrap().string());
    a2.bind_model(Some(&ma), make);
    b2.bind_model(Some(&mb), make);
    a2.set_reorderable(true);
    a2.set_can_drag_out(true);
    let row = gtk::Box::builder().spacing(200).homogeneous(true).build();
    row.append(&a2);
    row.append(&b2);
    let window2 = gtk::Window::builder().child(&row).default_width(900).default_height(500).build();
    window2.present();
    wait_for("mapped", || a2.is_mapped() && b2.is_mapped() && !a2.is_animating() && !b2.is_animating());
    frames(&a2, 2);
    let taken: Rc<std::cell::RefCell<Option<glib::Object>>> = Rc::default();
    let (t, store) = (taken.clone(), ma.clone());
    a2.connect_drag_out(move |c, item, _, _| {
        let n = c.layout_children_items().iter().position(|i| i == item).unwrap();
        *t.borrow_mut() = store.item(n as u32);
        store.remove(n as u32);
    });
    let y_widget = a2.layout_children()[1].clone();
    let width = a2.width() as f64;
    drag_by(&a2, &y_widget, (width / 40.0) as usize + 6, (40.0, 0.0));
    let object = taken.borrow().clone().expect("dragged out");
    assert_eq!(ma.n_items(), 2);
    assert_eq!(a2.n_fading(), 0, "no picture left behind");
    let r = b2.final_rects()[1].unwrap();
    let (x, y) = (r.x + 30.0, r.y + 20.0);
    b2.begin_drop(&make(&object), x, y, (30.0, 20.0)).expect("a place opens");
    frames(&b2, 3);
    let new = b2.finish_drop_with(|position| mb.insert(position, &object)).expect("the new child");
    assert_eq!(mb.item(1).as_ref(), Some(&object), "inserted where the drop made room");
    frames(&b2, 1);
    let drawn = b2.drawn_placement(&new).unwrap().rect;
    assert!(dist((drawn.x, drawn.y), (x - 30.0, y - 20.0)) < 25.0, "the new child settles from the pointer: {drawn:?}");
    assert_eq!(b2.layout_children().len(), 3, "the stand-in left");
    wait_for("settled", || !b2.is_animating() && !a2.is_animating());
    window2.destroy();
}

fn retarget_mid_flight_keeps_speed() {
    if !animations() {
        return;
    }
    let board = board(3, true);
    let (a, b, window) = (&board.a, &board.b, &board.window);
    let w = board.cards[0].clone();
    a.move_child_to(&w, b, 0).unwrap();
    frames(b, 4);
    let p0 = in_window(b, &w, window);
    frames(b, 1);
    let p1 = in_window(b, &w, window);
    let dx = p1.0 - p0.0;
    assert!(dx > 2.0, "moving right ({dx})");
    let departure = Departure::capture(&w).expect("drawn");
    assert!(departure.velocity()[0] > 100.0, "the departure carries the speed: {:?}", departure.velocity());
    // Back to where it came from, mid-flight: it carries on from where it is, and keeps
    // going right for a moment (its speed), instead of jumping or stopping.
    b.move_child_to(&w, a, 0).unwrap();
    frames(a, 1);
    let p2 = in_window(a, &w, window);
    assert!((p2.0 - p1.0).abs() < dx.abs() * 3.0 + 4.0, "no jump: {p1:?} -> {p2:?}");
    frames(a, 1);
    let p3 = in_window(a, &w, window);
    assert!(p3.0 > p2.0 + 0.5, "still moving right after the turn: {p1:?} -> {p2:?} -> {p3:?}");
    wait_for("settled", || !a.is_animating() && !b.is_animating());
    let landed = in_window(a, &w, window);
    assert!(dist(landed, final_in_window(a, &w, window)) < 1.0);
    window.destroy();
}

/// Into a container shown in the same turn (a view switch that moves children into a
/// pane it shows): it flies when that container shows, the picture it left goes, and sent
/// back mid-flight it flies back from where it is drawn instead of growing in.
fn shown_later_and_back_mid_flight() {
    if !animations() {
        return;
    }
    let board = board(3, true);
    let (a, window) = (&board.a, &board.window);
    let hidden = column();
    let sh = gtk::ScrolledWindow::builder().child(&hidden).hexpand(true).visible(false).build();
    let row = board.layer.as_ref().unwrap().child().unwrap().downcast::<gtk::Box>().unwrap();
    row.append(&sh);
    frames(a, 2);
    let w = board.cards[0].clone();
    let from = in_window(a, &w, window);
    a.move_child_to(&w, &hidden, 0).unwrap();
    assert_eq!(a.n_fading(), 1, "the receiver isn't shown: the old place keeps its picture");
    sh.set_visible(true);
    starts_near(&hidden, &w, window, from);
    assert!(hidden.is_flying(&w));
    assert_eq!(a.n_fading(), 0, "flown: no picture left behind");

    frames(&hidden, 2);
    let p0 = in_window(&hidden, &w, window);
    hidden.move_child_to(&w, a, 0).unwrap();
    assert!(a.is_flying(&w), "flies back");
    frames(a, 1);
    let p1 = in_window(a, &w, window);
    let target = final_in_window(a, &w, window);
    assert!(dist(p1, p0) < dist(p0, target) * 0.5, "from where it was drawn: {p0:?} -> {p1:?}, goes to {target:?}");
    wait_for("settled", || !a.is_animating() && !hidden.is_animating());
    assert!(dist(in_window(a, &w, window), target) < 1.0);
    window.destroy();
}

fn from_a_plain_container_and_models() {
    if !animations() {
        return;
    }
    // A plain GTK box: remember the bounds, then move.
    let (b, plain) = (column(), gtk::Box::new(gtk::Orientation::Vertical, 0));
    plain.set_margin_top(200);
    let w = card("plain");
    plain.append(&w);
    let row = gtk::Box::builder().spacing(200).build();
    row.append(&plain);
    row.append(&gtk::ScrolledWindow::builder().child(&b).hexpand(true).build());
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(800).default_height(500).build();
    window.present();
    wait_for("mapped", || w.is_mapped() && b.is_mapped());
    frames(&b, 2);
    let from = w.compute_point(&window, &graphene::Point::new(0.0, 0.0)).map(|p| (p.x() as f64, p.y() as f64)).unwrap();
    assert!(Departure::remember(&w));
    plain.remove(&w);
    b.append(&w, ChildLayout::default());
    assert!(b.is_flying(&w));
    starts_near(&b, &w, &window, from);
    wait_for("settled", || !b.is_animating());

    // Bound models: the same item object removed from one and inserted into the other.
    let strings = |names: &[&str]| {
        let store = gio::ListStore::new::<gtk::StringObject>();
        for n in names {
            store.append(&gtk::StringObject::new(n));
        }
        store
    };
    let (ma, mb) = (strings(&["x", "y", "z"]), strings(&["p"]));
    let (a2, b2) = (column(), column());
    let make = |o: &glib::Object| card(&o.downcast_ref::<gtk::StringObject>().unwrap().string());
    a2.bind_model(Some(&ma), make);
    b2.bind_model(Some(&mb), make);
    let row2 = gtk::Box::builder().spacing(200).homogeneous(true).build();
    row2.append(&a2);
    row2.append(&b2);
    let layer2 = TransitionLayer::new();
    layer2.set_child(Some(&row2));
    let window2 = gtk::Window::builder().child(&layer2).default_width(800).default_height(500).build();
    window2.present();
    wait_for("mapped", || a2.is_mapped() && b2.is_mapped() && !a2.is_animating() && !b2.is_animating());
    frames(&a2, 2);
    let y_widget = a2.layout_children()[1].clone();
    let from = in_window(&a2, &y_widget, &window2);
    let y = ma.item(1).unwrap();
    ma.remove(1);
    mb.insert(0, &y);
    let new_widget = b2.layout_children()[0].clone();
    assert_ne!(new_widget, y_widget, "the model made a new widget");
    assert!(b2.is_flying(&new_widget), "matched by the model item");
    assert_eq!(a2.n_fading(), 0, "no picture left behind");
    starts_near(&b2, &new_widget, &window2, from);
    wait_for("settled", || !b2.is_animating() && !a2.is_animating());

    // `arrive_with`: the app adds the child itself (a factory making a new widget).
    let x_widget = a2.layout_children()[0].clone();
    let from = in_window(&a2, &x_widget, &window2);
    let departure = Departure::capture(&x_widget).unwrap();
    let x = ma.item(0).unwrap();
    ma.remove(0);
    let item = b2.arrive_with(departure, || mb.append(&gtk::StringObject::new(&x.downcast_ref::<gtk::StringObject>().unwrap().string())));
    let item = item.expect("the first child that joined");
    let new_widget = item.child().unwrap();
    assert!(b2.is_flying(&new_widget));
    starts_near(&b2, &new_widget, &window2, from);
    wait_for("settled", || !b2.is_animating() && !a2.is_animating());
    window.destroy();
    window2.destroy();
}

fn scrolled_and_right_to_left() {
    if !animations() {
        return;
    }
    for rtl in [false, true] {
        let board = board(12, true);
        let (a, b, window) = (&board.a, &board.b, &board.window);
        if rtl {
            window.child().unwrap().set_direction(gtk::TextDirection::Rtl);
            for w in [a.upcast_ref::<gtk::Widget>(), b.upcast_ref(), board.sa.upcast_ref()] {
                w.set_direction(gtk::TextDirection::Rtl);
            }
            wait_for("mirrored", || !a.is_animating() && !b.is_animating());
            frames(a, 2);
        }
        // Scroll the left column down: a card in view now is not where it is in the column.
        let adj = board.sa.vadjustment();
        adj.set_value(250.0);
        frames(a, 3);
        let w = a.layout_children().into_iter().find(|c| {
            let r = c.compute_bounds(&board.sa).unwrap();
            r.y() > 20.0 && r.y() + r.height() < board.sa.height() as f32 - 20.0
        });
        let w = w.expect("a card in view");
        let from = in_window(a, &w, window);
        a.move_child_to(&w, b, 1).unwrap();
        assert!(b.is_flying(&w), "rtl {rtl}");
        starts_near(b, &w, window, from);
        wait_for("settled", || !b.is_animating() && !a.is_animating());
        // Scrolled out of sight: nothing to fly from, it grows in where it goes.
        let hidden = a.layout_children()[0].clone();
        assert!(hidden.compute_bounds(&board.sa).unwrap().y() < 0.0, "scrolled out");
        a.move_child_to(&hidden, b, 0).unwrap();
        assert!(!b.is_flying(&hidden));
        wait_for("settled", || !b.is_animating() && !a.is_animating());
        window.destroy();
    }
}

fn without_a_layer_and_in_another_window() {
    if !animations() {
        return;
    }
    let board = board(3, false);
    let (a, b, window) = (&board.a, &board.b, &board.window);
    let w = board.cards[0].clone();
    let from = in_window(a, &w, window);
    a.move_child_to(&w, b, 0).unwrap();
    starts_near(b, &w, window, from);
    wait_for("settled", || !b.is_animating());

    // Into another window: it fades in there, the picture fades out here.
    let other = column();
    let other_window = gtk::Window::builder().child(&other).default_width(300).default_height(300).build();
    other_window.present();
    wait_for("mapped", || other.is_mapped());
    frames(&other, 2);
    let w1 = board.cards[1].clone();
    a.move_child_to(&w1, &other, 0).unwrap();
    assert_eq!(a.n_fading(), 1, "the old place fades out");
    frames(&other, 1);
    assert!(!other.is_flying(&w1));
    let f = other.shown_fraction(&w1).unwrap();
    assert!(f < 1.0, "fades in ({f})");
    wait_for("settled", || !other.is_animating() && !a.is_animating() && a.n_fading() == 0);
    other_window.destroy();

    // Into a container that isn't shown yet: when it shows, too late to fly: it fades in.
    let stack = gtk::Stack::new();
    let hidden = column();
    stack.add_named(&gtk::Label::new(Some("first")), Some("first"));
    stack.add_named(&hidden, Some("second"));
    let box_ = board.window.child().unwrap().downcast::<gtk::Box>().unwrap();
    box_.append(&stack);
    frames(a, 2);
    let w2 = board.cards[2].clone();
    a.move_child_to(&w2, &hidden, 0).unwrap();
    assert!(hidden.is_flying(&w2), "waits for the receiver to show");
    // (A departure older than a second isn't trusted: the time is what is tested.)
    std::thread::sleep(Duration::from_millis(1100));
    stack.set_visible_child_name("second");
    wait_for("shown", || hidden.is_mapped());
    frames(&hidden, 2);
    assert!(!hidden.is_flying(&w2));
    window.destroy();
}

fn reduced_motion_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let board = board(3, true);
    let (a, b) = (&board.a, &board.b);
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(a, 3);
        wait_for("calm", || !a.is_animating() && !b.is_animating() && a.n_fading() == 0 && b.n_fading() == 0);
        let w = board.cards[0].clone();
        a.move_child_to(&w, b, 0).unwrap();
        assert_eq!(a.n_fading(), 1, "reduced: the old place fades out");
        frames(b, 1);
        assert!(!b.is_flying(&w), "reduced: nothing flies");
        let f = b.shown_fraction(&w).unwrap();
        assert!(f < 1.0, "reduced: fades in where it goes ({f})");
        let at = in_window(b, &w, &board.window);
        assert!(dist(at, final_in_window(b, &w, &board.window)) < 1.0, "already in its place");
        wait_for("settled", || !b.is_animating() && !a.is_animating() && a.n_fading() == 0);
        // From a plain container: the picture taken there fades out in the receiver.
        let plain = card("plain");
        let host = gtk::Box::new(gtk::Orientation::Vertical, 0);
        host.append(&plain);
        board.window.child().unwrap().downcast::<TransitionLayer>().unwrap().child().unwrap().downcast::<gtk::Box>().unwrap().append(&host);
        wait_for("mapped", || plain.is_mapped());
        frames(&plain, 2);
        assert!(Departure::remember(&plain));
        host.remove(&plain);
        b.append(&plain, ChildLayout::default());
        frames(b, 1);
        assert_eq!(b.n_fading(), 1, "reduced: the departure's picture fades out");
        wait_for("settled", || !b.is_animating() && b.n_fading() == 0);
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    let w = board.cards[1].clone();
    a.move_child_to(&w, b, 0).unwrap();
    assert_eq!(a.n_fading(), 0);
    frames(b, 1);
    assert!(!b.is_flying(&w) && !b.is_animating(), "off: it jumps");
    settings.set_gtk_enable_animations(true);
    board.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the move tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let tests: [(&str, fn()); 18] = [
        ("scale_lays_out_once", scale_lays_out_once),
        ("per_child_size_mode", per_child_size_mode),
        ("move_as_picture_draws_a_texture", move_as_picture_draws_a_texture),
        ("moves_between_containers", moves_between_containers),
        ("accept_arrivals_opt_out", accept_arrivals_opt_out),
        ("dragged_child_is_drawn_above", dragged_child_is_drawn_above),
        ("drag_out_of_every_layout", drag_out_of_every_layout),
        ("can_drag_out_survives_a_layout_swap", can_drag_out_survives_a_layout_swap),
        ("drop_stand_in_is_hidden_from_screen_readers", drop_stand_in_is_hidden_from_screen_readers),
        ("drop_in_settles_from_the_pointer", drop_in_settles_from_the_pointer),
        ("retarget_mid_flight_keeps_speed", retarget_mid_flight_keeps_speed),
        ("shown_later_and_back_mid_flight", shown_later_and_back_mid_flight),
        ("from_a_plain_container_and_models", from_a_plain_container_and_models),
        ("scrolled_and_right_to_left", scrolled_and_right_to_left),
        ("without_a_layer_and_in_another_window", without_a_layer_and_in_another_window),
        ("cancelled_over_another_window", cancelled_over_another_window),
        ("drop_on_nothing_format", drop_on_nothing_format),
        ("no_target_over_a_window", no_target_over_a_window),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
    // These two change the motion settings, which reloads the theme (a theme the test
    // session can't find complains then).
    for (name, test) in [("cancelled_drag_flies_back", cancelled_drag_flies_back as fn()), ("reduced_motion_and_off", reduced_motion_and_off)] {
        let mut complaints = gtk_complaints(test);
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
