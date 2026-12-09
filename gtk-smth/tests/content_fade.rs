//! `content-fade`: a child whose content changes while it moves crossfades from its old
//! look to its new one. A resize in the `scale` and `clip` size modes, new content while a
//! child moves as a picture (and again, mid-crossfade: live from then on), a size change
//! in the middle of a crossfade, `crossfade_content` (at rest, from the child's own
//! allocation while it reflows), the item's own mode, reduced motion and animations off,
//! a child hidden, removed, shown again, sent to another container or into a list view in
//! the middle of a crossfade (the mix goes on as drawn), and a hidden child shown again
//! with no blank frame (`animate-hiding` on and off, mid-fade and after, shown between
//! frames, from a tick and from the layout phase); read from what is drawn (the
//! opacities, the render nodes and the pixels: no jump). GTK runs on the main thread, so
//! this test has its own `main` (`harness = false`). Without a display it is skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, graphene, gsk, prelude::*, subclass::prelude::*};
use gtk_smth::{AnimatedContainer, ChildLayout, ContentFade, Departure, ListAnimator, Rect, SizeMode, TileLayout, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(10), "timed out waiting for {what}");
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

/// A card of one colour, which the test changes (its new content).
fn swatch(colour: &Rc<Cell<(f64, f64, f64)>>) -> gtk::DrawingArea {
    let area = gtk::DrawingArea::builder().content_width(120).content_height(90).build();
    let c = colour.clone();
    area.set_draw_func(move |_, cr, w, h| {
        let (r, g, b) = c.get();
        cr.set_source_rgb(r, g, b);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    area
}

const BLUE: (f64, f64, f64) = (0.1, 0.2, 0.9);
const RED: (f64, f64, f64) = (0.9, 0.1, 0.1);
const GREEN: (f64, f64, f64) = (0.1, 0.8, 0.2);

struct Grid {
    window: gtk::Window,
    c: AnimatedContainer,
    areas: Vec<gtk::DrawingArea>,
    colours: Vec<Rc<Cell<(f64, f64, f64)>>>,
}

/// A window with a 2-column grid of four swatches, settled.
fn grid() -> Grid {
    let c = AnimatedContainer::new();
    tiles(&c).set_columns(2);
    let colours: Vec<_> = (0..4).map(|_| Rc::new(Cell::new(BLUE))).collect();
    let areas: Vec<gtk::DrawingArea> = colours.iter().map(swatch).collect();
    for area in &areas {
        c.append(area, ChildLayout::default());
    }
    let window = gtk::Window::builder().child(&c).default_width(600).default_height(500).build();
    window.present();
    wait_for("settled", || c.width() > 0 && c.is_mapped() && !c.is_animating());
    frames(&c, 2);
    Grid { window, c, areas, colours }
}

/// The container's drawing in the last frame (GTK keeps it until it draws again), in its
/// parent's coordinates (it sits at the window's origin).
fn drawn(c: &AnimatedContainer) -> gsk::RenderNode {
    let snapshot = gtk::Snapshot::new();
    c.parent().expect("in a window").snapshot_child(c, &snapshot);
    snapshot.to_node().expect("drawn")
}

/// The container as drawn in the last frame, rendered, over `r`: RGBA bytes.
fn pixels(c: &AnimatedContainer, r: Rect) -> Vec<u8> {
    let node = drawn(c);
    let renderer = c.native().unwrap().renderer().unwrap();
    let texture = renderer.render_texture(node, Some(&graphene::Rect::new(r.x as f32, r.y as f32, r.w as f32, r.h as f32)));
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    let (bytes, _) = downloader.download_bytes();
    bytes.to_vec()
}

/// How far two pictures of the same box are apart: the mean difference per channel (0 to
/// 255).
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / a.len() as f64
}

/// The mean colour of a picture (0 to 1 a channel).
fn mean(p: &[u8]) -> (f64, f64, f64) {
    let n = (p.len() / 4) as f64;
    let sum = |k: usize| p.iter().skip(k).step_by(4).map(|v| *v as f64).sum::<f64>() / n / 255.0;
    (sum(0), sum(1), sum(2))
}

/// The render nodes drawn under an opacity, with the opacity: (opacity, textures under it).
fn faded_textures(node: &gsk::RenderNode, opacity: f64, out: &mut Vec<(f64, usize)>) {
    let children: Vec<gsk::RenderNode> = match node.node_type() {
        gsk::RenderNodeType::OpacityNode => {
            let n = node.downcast_ref::<gsk::OpacityNode>().unwrap();
            let o = opacity * n.opacity() as f64;
            let mut count = 0;
            count_textures(&n.child(), &mut count);
            out.push((o, count));
            vec![n.child()]
        }
        gsk::RenderNodeType::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>().unwrap();
            (0..n.n_children()).map(|k| n.child(k)).collect()
        }
        gsk::RenderNodeType::TransformNode => vec![node.downcast_ref::<gsk::TransformNode>().unwrap().child()],
        gsk::RenderNodeType::ClipNode => vec![node.downcast_ref::<gsk::ClipNode>().unwrap().child()],
        gsk::RenderNodeType::RoundedClipNode => vec![node.downcast_ref::<gsk::RoundedClipNode>().unwrap().child()],
        _ => vec![],
    };
    for child in children {
        faded_textures(&child, opacity, out);
    }
}

fn count_textures(node: &gsk::RenderNode, count: &mut usize) {
    match node.node_type() {
        gsk::RenderNodeType::TextureNode | gsk::RenderNodeType::TextureScaleNode => *count += 1,
        gsk::RenderNodeType::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>().unwrap();
            (0..n.n_children()).for_each(|k| count_textures(&n.child(k), count));
        }
        gsk::RenderNodeType::TransformNode => count_textures(&node.downcast_ref::<gsk::TransformNode>().unwrap().child(), count),
        gsk::RenderNodeType::OpacityNode => count_textures(&node.downcast_ref::<gsk::OpacityNode>().unwrap().child(), count),
        gsk::RenderNodeType::ClipNode => count_textures(&node.downcast_ref::<gsk::ClipNode>().unwrap().child(), count),
        gsk::RenderNodeType::RoundedClipNode => count_textures(&node.downcast_ref::<gsk::RoundedClipNode>().unwrap().child(), count),
        _ => {}
    }
}

/// Every frame until the container settles: the opacities `widget`'s two looks are drawn
/// with, in order.
fn watch(c: &AnimatedContainer, widget: &impl IsA<gtk::Widget>) -> Vec<Option<(f64, f64)>> {
    let mut seen = Vec::new();
    let start = Instant::now();
    loop {
        frames(c, 1);
        seen.push(c.content_fade_drawn(widget));
        if !c.is_animating() {
            return seen;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "never settled");
    }
}

/// A resize in the `scale` size mode crossfades from the old look to the new, both drawn
/// (the old one as a texture under its opacity), the opacities as the mode says in every
/// frame, and ends on the live child. Without `content-fade`, nothing crossfades.
fn resize_crossfades() {
    if !animations() {
        return;
    }
    let g = grid();
    let (c, card) = (&g.c, &g.areas[1]);
    c.set_size_mode(SizeMode::Scale);
    let item = c.item_for(card).unwrap();
    item.set_column_span(2);
    let seen = watch(c, card);
    assert!(seen.iter().all(Option::is_none), "off by default");
    assert_eq!(c.content_fades_begun(card), 0);

    for mode in [ContentFade::Cross, ContentFade::In, ContentFade::Out, ContentFade::Through] {
        c.set_content_fade(mode);
        let begun = c.content_fades_begun(card);
        item.set_column_span(if item.column_span() == 1 { 2 } else { 1 });
        frames(c, 2);
        // Both looks are drawn: the old one a texture under its opacity.
        let node = drawn(c);
        let (old, _) = c.content_fade_drawn(card).expect("crossfading");
        let mut faded = Vec::new();
        faded_textures(&node, 1.0, &mut faded);
        if old < 1.0 {
            assert!(faded.iter().any(|&(o, n)| n > 0 && (o - old).abs() < 0.02), "{mode:?}: the old look under {old}: {faded:?}");
        }
        let seen = watch(c, card);
        assert_eq!(c.content_fades_begun(card), begun + 1, "{mode:?}: one crossfade");
        let drawn: Vec<(f64, f64)> = seen.iter().flatten().copied().collect();
        assert!(drawn.len() >= 5, "{mode:?}: crossfaded over the move ({} frames)", drawn.len());
        for (k, &(old, new)) in drawn.iter().enumerate() {
            let expected = mode.opacities(0.0);
            let ok = match mode {
                ContentFade::Cross => (old + new - 1.0).abs() < 1e-9,
                ContentFade::In => old == 1.0,
                ContentFade::Out => new == 1.0,
                ContentFade::Through => old == 0.0 || new == 0.0,
                _ => unreachable!(),
            };
            assert!(ok, "{mode:?}: frame {k}: {old} {new}");
            if k > 0 {
                assert!(new >= drawn[k - 1].1 - 1e-9 && old <= drawn[k - 1].0 + 1e-9, "{mode:?}: back and forth at frame {k}");
                assert!((new - drawn[k - 1].1).abs() < 0.35 && (old - drawn[k - 1].0).abs() < 0.35, "{mode:?}: a jump at frame {k}");
            } else {
                // (`Out` draws the new look whole under the old one from the start.)
                let new_ok = mode == ContentFade::Out || new <= expected.1 + 0.35;
                assert!(old >= expected.0 - 0.35 && new_ok, "{mode:?}: begins on the old look: {old} {new}");
            }
        }
        assert!(seen.last().unwrap().is_none(), "{mode:?}: ends on the live child");
        assert!(!c.is_drawn_as_picture(card));
    }
    g.window.destroy();
}

/// `clip` with `content-fade` lays a shrinking child out at its final size from the start
/// (without it, at its old size until it settles, then it jumps).
fn clip_lays_out_the_end() {
    if !animations() {
        return;
    }
    let g = grid();
    let (c, card) = (&g.c, &g.areas[1]);
    c.set_size_mode(SizeMode::Clip);
    let item = c.item_for(card).unwrap();
    item.set_column_span(2);
    frames(c, 1);
    wait_for("settled", || !c.is_animating());
    let wide = item.width();
    for (fade, at_once) in [(ContentFade::None, false), (ContentFade::Cross, true)] {
        c.set_content_fade(fade);
        item.set_column_span(if item.column_span() == 1 { 2 } else { 1 });
        frames(c, 2);
        let end = c.final_rects()[1].unwrap().w;
        assert!(c.is_animating());
        if at_once {
            assert_eq!(item.width() as f64, end.ceil(), "{fade:?}: laid out at the end's size");
            assert!(c.content_fade_drawn(card).is_some());
        } else if (end - wide as f64).abs() > 2.0 && (end as i32) < wide {
            assert_eq!(item.width(), wide, "{fade:?}: shrinking under the clip at its old size");
        }
        wait_for("settled", || !c.is_animating());
        item.set_column_span(2);
        frames(c, 1);
        wait_for("settled", || !c.is_animating());
    }
    g.window.destroy();
}

/// Moving as a picture: new content crossfades from the picture to a new picture (no
/// jump in the pixels); new content again in the middle of that crossfade fades from the
/// mix to the live child (no jump), which it stays until it settles. Without
/// `content-fade` the live child (`scale`) jumps: what the measure catches.
fn picture_crossfades_to_new_content() {
    if !animations() {
        return;
    }
    let g = grid();
    let (c, card) = (&g.c, &g.areas[0]);
    c.set_size_mode(SizeMode::Scale);
    c.set_time_scale(0.2);
    let rect = |c: &AnimatedContainer| {
        let r = c.drawn_placement(card).unwrap().rect;
        Rect::new(r.x.floor() + 4.0, r.y.floor() + 4.0, (r.w - 8.0).max(1.0).floor(), (r.h - 8.0).max(1.0).floor())
    };

    // The measure: a live child without a crossfade jumps.
    c.move_to(card, 3);
    wait_for("moving", || c.is_animating());
    frames(c, 3);
    let r = rect(c);
    let before = pixels(c, r);
    g.colours[0].set(RED);
    card.queue_draw();
    frames(c, 1);
    let jump = difference(&before, &pixels(c, r));
    assert!(jump > 40.0, "a jump is seen: {jump}");
    c.set_time_scale(1.0);
    wait_for("settled", || !c.is_animating());
    c.set_time_scale(0.2);

    c.set_move_as_picture(true);
    c.set_content_fade(ContentFade::Cross);
    c.move_to(card, 0);
    wait_for("a picture", || c.is_drawn_as_picture(card));
    frames(c, 2);
    let r = rect(c);
    let before = pixels(c, r);
    g.colours[0].set(BLUE);
    card.queue_draw();
    frames(c, 1);
    assert_eq!(c.content_fades_begun(card), 1, "new content: a crossfade");
    let step = difference(&before, &pixels(c, r));
    assert!(step < jump / 4.0, "no jump to the new content: {step} (a jump: {jump})");
    frames(c, 2);
    assert!(c.is_drawn_as_picture(card), "to a new picture");
    // Half way: new content again.
    wait_for("half way", || {
        frames(c, 1);
        c.content_fade_drawn(card).is_some_and(|(_, new)| new > 0.3)
    });
    let r = rect(c);
    let before = pixels(c, r);
    g.colours[0].set(GREEN);
    card.queue_draw();
    frames(c, 1);
    assert_eq!(c.content_fades_begun(card), 2, "again: a new crossfade");
    let step = difference(&before, &pixels(c, r));
    assert!(step < jump / 4.0, "no jump from the mix: {step}");
    let (old, new) = c.content_fade_drawn(card).unwrap();
    assert!(old > 0.95 && new < 0.05, "from the mix as it was drawn: {old} {new}");
    frames(c, 2);
    assert!(!c.is_drawn_as_picture(card), "content that keeps changing: live");
    c.set_time_scale(1.0);
    wait_for("settled", || !c.is_animating());
    frames(c, 2);
    assert!(c.content_fade_drawn(card).is_none() && !c.is_drawn_as_picture(card), "ends on the live child");
    let (r_, g_, b_) = mean(&pixels(c, rect(c)));
    assert!(g_ > 0.4 && g_ > 2.0 * r_ && g_ > 2.0 * b_, "showing the last content (green): {r_} {g_} {b_}");

    // Moving again, as a picture: one change crossfades to a picture again.
    c.move_to(card, 3);
    wait_for("a picture", || c.is_drawn_as_picture(card));
    g.colours[0].set(RED);
    card.queue_draw();
    frames(c, 3);
    assert_eq!(c.content_fades_begun(card), 3);
    assert!(c.is_drawn_as_picture(card), "a new move starts as a picture again");
    wait_for("settled", || !c.is_animating());
    g.window.destroy();
}

/// A size change in the middle of a crossfade begins a new one from the mix as drawn.
fn retarget_mid_crossfade() {
    if !animations() {
        return;
    }
    let g = grid();
    let (c, card) = (&g.c, &g.areas[1]);
    c.set_size_mode(SizeMode::Scale);
    c.set_content_fade(ContentFade::Cross);
    c.set_time_scale(0.3);
    let item = c.item_for(card).unwrap();
    item.set_column_span(2);
    wait_for("half way", || {
        frames(c, 1);
        c.content_fade_drawn(card).is_some_and(|(_, new)| new > 0.4)
    });
    let before = c.content_fades_begun(card);
    item.set_column_span(1);
    frames(c, 1);
    assert_eq!(c.content_fades_begun(card), before + 1);
    let (old, new) = c.content_fade_drawn(card).unwrap();
    assert!(old > 0.9 && new < 0.1, "from the mix: {old} {new}");
    c.set_time_scale(1.0);
    wait_for("settled", || !c.is_animating());
    assert!(c.content_fade_drawn(card).is_none());
    g.window.destroy();
}

/// The red share of what is drawn over `r` (in `widget`'s coordinates), weighted by how
/// opaque each pixel is: the mix of a blue old look and a red new look, whatever the
/// opacity or the size of the whole (a picture fading and shrinking out). `None` when
/// less than a quarter of it is drawn there.
fn red_share(widget: &gtk::Widget, r: Rect) -> Option<f64> {
    let snapshot = gtk::Snapshot::new();
    widget.parent().expect("in a window").snapshot_child(widget, &snapshot);
    let node = snapshot.to_node()?;
    let origin = widget.compute_point(&widget.parent().unwrap(), &graphene::Point::zero()).unwrap();
    let renderer = widget.native().unwrap().renderer().unwrap();
    let bounds = graphene::Rect::new(r.x as f32 + origin.x(), r.y as f32 + origin.y(), r.w as f32, r.h as f32);
    let texture = renderer.render_texture(node, Some(&bounds));
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8Premultiplied);
    let (bytes, _) = downloader.download_bytes();
    let (mut red, mut blue, mut alpha) = (0.0, 0.0, 0.0);
    for p in bytes.chunks(4) {
        red += p[0] as f64;
        blue += p[2] as f64;
        alpha += p[3] as f64;
    }
    // (Below a quarter of the box's opacity the colours' 8 bits, premultiplied, say too
    // little: blue's share rounds away.)
    (alpha > 0.25 * 255.0 * (bytes.len() / 4) as f64).then(|| red / (red + blue).max(1.0))
}

/// What a card's content crossfade (blue to red, `Cross`) looks like when the card goes in
/// the middle of it: hidden, removed, moved to another container, or to a list view run
/// by a `ListAnimator` (whose row for it is red), or hidden and shown again while its
/// picture fades. Every frame from before it goes until
/// nothing of it is left fading (or it has landed and its crossfade ended): the red
/// share of what is drawn in its box (all of it under a `TransitionLayer`, which draws
/// the flights), and how many frames were before it went.
fn goes_mid_crossfade(how: &str) -> (Vec<f64>, usize) {
    let c = AnimatedContainer::new();
    tiles(&c).set_columns(2);
    let other = AnimatedContainer::new();
    tiles(&other).set_columns(1);
    let colours: Vec<_> = (0..4).map(|_| Rc::new(Cell::new(BLUE))).collect();
    let areas: Vec<gtk::DrawingArea> = colours.iter().map(swatch).collect();
    for area in &areas {
        c.append(area, ChildLayout::default());
    }
    other.append(&swatch(&Rc::new(Cell::new(GREEN))), ChildLayout::default());
    // A list whose row for the card is red; the others draw nothing.
    let store = gio::ListStore::new::<gtk::StringObject>();
    store.extend_from_slice(&(0..6).map(|k| gtk::StringObject::new(&format!("row {k}"))).collect::<Vec<_>>());
    let factory = gtk::SignalListItemFactory::new();
    factory.connect_setup(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        item.set_child(Some(&gtk::DrawingArea::builder().content_width(120).content_height(90).build()));
    });
    factory.connect_bind(|_, item| {
        let item = item.downcast_ref::<gtk::ListItem>().unwrap();
        let area = item.child().and_downcast::<gtk::DrawingArea>().unwrap();
        let card = item.item().and_downcast::<gtk::StringObject>().unwrap().string() == "card";
        area.set_draw_func(move |_, cr, w, h| {
            if card {
                cr.set_source_rgb(RED.0, RED.1, RED.2);
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
            }
        });
    });
    let list = gtk::ListView::new(Some(gtk::NoSelection::new(Some(store.clone()))), Some(factory));
    let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
    let animator = ListAnimator::new();
    animator.set_child(Some(&scrolled));
    animator.set_list(Some(&list));
    animator.set_size_request(160, -1);
    // (The list draws nothing but the card's row: no background, no padding, which would
    // show through the mix where it is less than opaque.)
    let provider = gtk::CssProvider::new();
    provider.load_from_string("listview, listview > row { background: none; padding: 0; margin: 0; min-height: 0; }");
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 20);
    c.set_hexpand(true);
    other.set_size_request(200, -1);
    row.append(&c);
    row.append(&animator);
    row.append(&other);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&row));
    let window = gtk::Window::builder().child(&layer).default_width(900).default_height(500).build();
    window.present();
    wait_for("settled", || c.width() > 0 && other.width() > 0 && list.height() > 0 && !c.is_animating() && !other.is_animating() && !animator.is_animating());
    frames(&c, 2);
    // (The last card: nothing moves into its place when it goes.)
    let card = &areas[3];
    c.set_content_fade(ContentFade::Cross);
    other.set_content_fade(ContentFade::Cross);
    c.set_time_scale(0.3);
    other.set_time_scale(0.3);
    animator.set_time_scale(0.3);
    colours[3].set(RED);
    card.queue_draw();
    c.crossfade_content(card);
    let in_layer = |w: &gtk::Widget, r: Rect| {
        let p = w.compute_point(&layer, &graphene::Point::new(r.x as f32, r.y as f32)).unwrap();
        Rect::new(p.x() as f64, p.y() as f64, r.w, r.h)
    };
    let mut shares = Vec::new();
    let mut before = 0;
    let start = Instant::now();
    // Until half way: red and blue mixed.
    loop {
        frames(&c, 1);
        let r = in_layer(c.upcast_ref(), c.drawn_placement(card).unwrap().rect);
        shares.push(red_share(layer.upcast_ref(), r).expect("drawn"));
        before += 1;
        if c.content_fade_drawn(card).is_some_and(|(_, new)| new > 0.45) {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "never half way");
    }
    let box_before = in_layer(c.upcast_ref(), c.drawn_placement(card).unwrap().rect);
    let item = gtk::StringObject::new("card");
    match how {
        "hidden" | "shown again" => card.set_visible(false),
        "removed" => c.remove(card),
        "moved" => {
            c.remove(card);
            other.insert(card, 0, ChildLayout::default());
        }
        "to a list" => {
            let departure = Departure::capture(card).expect("drawn");
            c.remove(card);
            // (Into the third row: in view, nothing scrolls.)
            animator.arrive_with(departure, || store.insert(2, &item));
        }
        _ => unreachable!(),
    }
    let mut after = 0;
    loop {
        if how == "shown again" && after == 5 {
            // Shown again while its picture fades: it turns around, and the crossfade
            // goes on in the child.
            card.set_visible(true);
        }
        frames(&c, 1);
        after += 1;
        let r = match how {
            "moved" => in_layer(other.upcast_ref(), other.drawn_placement(card).expect("flying in").rect),
            // (A row flies at its own size, cut to the box: where both looks are drawn.)
            "to a list" => match animator.arrival_rect(&item).zip(animator.row_rects(&item)) {
                Some(((r, _), (_, row))) => in_layer(list.upcast_ref(), Rect::new(r.x, r.y, r.w.min(row.w), r.h.min(row.h))),
                // Landed: its row draws it (it landed once its crossfade ended too).
                None => break,
            },
            _ => box_before,
        };
        match red_share(layer.upcast_ref(), r) {
            Some(share) => shares.push(share),
            None => break,
        }
        let done = match how {
            "moved" => !other.is_animating() && other.content_fade_drawn(card).is_none(),
            "shown again" => after > 6 && !c.is_animating() && c.content_fade_drawn(card).is_none(),
            "to a list" => false,
            _ => c.n_fading() == 0,
        };
        if done {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "never done");
    }
    if how == "to a list" {
        // Its row, in its place (drawn there from the next frame on): all red.
        frames(&list, 2);
        let (drawn, _) = animator.row_rects(&item).expect("its row");
        shares.push(red_share(layer.upcast_ref(), in_layer(list.upcast_ref(), drawn)).expect("drawn"));
    }
    window.destroy();
    gtk::style_context_remove_provider_for_display(&display, &provider);
    (shares, before)
}

/// A child hidden, removed, moved to another container or to a list in the middle of a
/// content crossfade carries the mix as drawn on, both looks, and the crossfade goes on:
/// no frame shows its new look alone at once (it did: the picture of a child that goes
/// was of its new look only, and a child flying in was drawn live, a row as the row).
fn going_mid_crossfade_carries_the_mix() {
    if !animations() {
        return;
    }
    for how in ["hidden", "removed", "moved", "to a list", "shown again"] {
        let (shares, before) = goes_mid_crossfade(how);
        assert!(shares.len() >= before + 5, "{how}: frames after it went: {shares:?}");
        let last = shares[before - 1];
        assert!(last > 0.2 && last < 0.8, "{how}: mixed when it went: {last}");
        for k in before..shares.len() {
            let step = shares[k] - shares[k - 1];
            assert!(step.abs() < 0.12, "{how}: no jump (frame {} after it went: {:.3} → {:.3}): {shares:?}", k - before + 1, shares[k - 1], shares[k]);
            assert!(step > -0.02, "{how}: the crossfade goes on, not back (frame {}): {shares:?}", k - before + 1);
        }
        if how != "hidden" && how != "removed" {
            // (The red is 0.9, 0.1, 0.1: 0.9 is all red.)
            assert!(*shares.last().unwrap() > 0.89, "{how}: it lands on its new look: {shares:?}");
        }
    }
}

/// The item's own `content-fade` (and unsetting it).
fn per_item_mode() {
    if !animations() {
        return;
    }
    let g = grid();
    let c = &g.c;
    c.set_size_mode(SizeMode::Scale);
    let item = c.item_for(&g.areas[1]).unwrap();
    item.set_content_fade(ContentFade::Cross);
    assert!(item.content_fade_set());
    let other = c.item_for(&g.areas[2]).unwrap();
    item.set_column_span(2);
    other.set_column_span(2);
    frames(c, 3);
    assert!(c.content_fade_drawn(&g.areas[1]).is_some(), "its own mode");
    assert!(c.content_fade_drawn(&g.areas[2]).is_none(), "the container's: none");
    wait_for("settled", || !c.is_animating());
    item.set_content_fade_set(false);
    item.set_column_span(1);
    frames(c, 3);
    assert!(c.content_fade_drawn(&g.areas[1]).is_none(), "unset: the container's");
    wait_for("settled", || !c.is_animating());
    g.window.destroy();
}

mod switcher {
    use super::*;

    /// A card with a compact look and a wide one, switched at a width while it is laid
    /// out (the switch is drawn: no new size request), which asks its container to
    /// crossfade when it switches.
    #[derive(Default)]
    pub struct Switcher {
        pub wide: Cell<Option<bool>>,
        pub switches: Cell<u32>,
    }

    #[glib::object_subclass]
    impl ObjectSubclass for Switcher {
        const NAME: &'static str = "TestContentFadeSwitcher";
        type Type = super::Switcher;
        type ParentType = gtk::Widget;
    }

    impl ObjectImpl for Switcher {}

    impl WidgetImpl for Switcher {
        fn measure(&self, orientation: gtk::Orientation, _: i32) -> (i32, i32, i32, i32) {
            match orientation {
                gtk::Orientation::Horizontal => (40, 120, -1, -1),
                _ => (90, 90, -1, -1),
            }
        }

        fn size_allocate(&self, width: i32, _: i32, _: i32) {
            let wide = width > 200;
            if self.wide.replace(Some(wide)).is_some_and(|w| w != wide) {
                self.switches.set(self.switches.get() + 1);
                let obj = self.obj();
                if let Some(c) = obj.ancestor(AnimatedContainer::static_type()).and_downcast::<AnimatedContainer>() {
                    c.crossfade_content(&*obj);
                }
            }
        }

        fn snapshot(&self, snapshot: &gtk::Snapshot) {
            let obj = self.obj();
            let colour = if self.wide.get() == Some(true) { gdk::RGBA::new(0.9, 0.1, 0.1, 1.0) } else { gdk::RGBA::new(0.1, 0.2, 0.9, 1.0) };
            snapshot.append_color(&colour, &graphene::Rect::new(0.0, 0.0, obj.width() as f32, obj.height() as f32));
        }
    }
}

glib::wrapper! {
    pub struct Switcher(ObjectSubclass<switcher::Switcher>) @extends gtk::Widget, @implements gtk::Accessible, gtk::Buildable, gtk::ConstraintTarget;
}

/// `crossfade_content` from the child's own allocation while it reflows (the default
/// size mode): the frame that first draws the new look already crossfades.
fn crossfade_from_allocation() {
    if !animations() {
        return;
    }
    let c = AnimatedContainer::new();
    tiles(&c).set_columns(2);
    let s: Switcher = glib::Object::new();
    c.append(&s, ChildLayout::default());
    let others: Vec<gtk::DrawingArea> = (0..3).map(|_| swatch(&Rc::new(Cell::new(BLUE)))).collect();
    for o in &others {
        c.append(o, ChildLayout::default());
    }
    let window = gtk::Window::builder().child(&c).default_width(600).default_height(500).build();
    window.present();
    wait_for("settled", || c.width() > 0 && c.is_mapped() && !c.is_animating());
    frames(&c, 2);
    c.set_content_fade(ContentFade::Cross);
    let item = c.item_for(&s).unwrap();
    assert_eq!(s.imp().wide.get(), Some(true));
    item.set_column_span(1);
    tiles(&c).set_columns(3);
    // Every frame: once it has switched, it is crossfading in that very frame.
    let start = Instant::now();
    let mut switched_at = None;
    while switched_at.is_none() || c.is_animating() {
        frames(&c, 1);
        if switched_at.is_none() && s.imp().switches.get() > 0 {
            let drawn = c.content_fade_drawn(&s);
            let (old, new) = drawn.expect("crossfading in the frame it switched");
            assert!(old > 0.9 && new < 0.15, "from the old look: {old} {new}");
            switched_at = Some(c.content_fades_begun(&s));
        }
        assert!(start.elapsed() < Duration::from_secs(10));
    }
    assert!(switched_at.is_some(), "it switched to its compact look");
    assert!(c.content_fade_drawn(&s).is_none());
    window.destroy();
}

/// `crossfade_content` at rest; at reduced motion it still crossfades (a fade, not
/// motion); with animations off the new content is there at once and resizes don't
/// crossfade.
fn at_rest_reduced_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let g = grid();
    let (c, card) = (&g.c, &g.areas[1]);
    // At rest, with no mode set: the default fade.
    g.colours[1].set(RED);
    card.queue_draw();
    c.crossfade_content(card);
    let seen = watch(c, card);
    let drawn: Vec<(f64, f64)> = seen.iter().flatten().copied().collect();
    assert!(drawn.len() >= 5, "at rest: a crossfade ({} frames)", drawn.len());
    assert!(drawn.iter().all(|&(old, _)| old == 1.0), "the default: the new look fades in above the old one");
    assert!(seen.last().unwrap().is_none());

    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        frames(c, 3);
        wait_for("calm", || !c.is_animating() && c.n_fading() == 0);
        c.set_content_fade(ContentFade::Cross);
        g.colours[1].set(GREEN);
        card.queue_draw();
        c.crossfade_content(card);
        let drawn: Vec<(f64, f64)> = watch(c, card).into_iter().flatten().collect();
        assert!(drawn.len() >= 5, "reduced: still a crossfade ({} frames)", drawn.len());
        assert!(drawn.iter().all(|&(o, n)| (o + n - 1.0).abs() < 1e-9));
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
        frames(c, 3);
        wait_for("calm", || !c.is_animating() && c.n_fading() == 0);
    }

    c.set_content_fade(ContentFade::Cross);
    c.set_size_mode(SizeMode::Scale);
    settings.set_gtk_enable_animations(false);
    frames(c, 2);
    c.crossfade_content(card);
    c.item_for(card).unwrap().set_column_span(2);
    frames(c, 2);
    assert!(!c.is_animating() && c.content_fade_drawn(card).is_none(), "off: at once");
    settings.set_gtk_enable_animations(true);
    g.window.destroy();
}

/// How a hidden card is shown again: between frames (an idle callback), from a tick
/// callback (the frame's update phase, before it is laid out), or from the frame's
/// layout phase after the window was laid out (GTK lays it out again before drawing).
#[derive(Clone, Copy, Debug)]
enum Show {
    Between,
    Tick,
    Layout,
}

/// A card hidden and shown again (`animate-hiding` on or off, while its picture fades or
/// after it has gone, `how`): every frame painted from the one it is shown in on, read
/// back from what the container draws (its drawing then, rendered), shows something in
/// the card's box: the fading picture, or the child, which may only grow in from
/// nothing like a new child (a drawn box under a pixel high). Problems, one line each.
fn shown_again(animate_hiding: bool, mid_fade: bool, how: Show) -> Vec<String> {
    let g = grid();
    let c = g.c.clone();
    c.set_animate_hiding(animate_hiding);
    let card = g.areas[3].clone();
    // (The last card: nothing moves into its place while it is hidden.)
    let place = c.drawn_placement(&card).expect("drawn").rect;
    let before = mean(&pixels(&c, place));
    let alpha = |c: &AnimatedContainer, r: Rect| -> f64 {
        if r.w < 1.0 || r.h < 1.0 {
            return 0.0;
        }
        let p = pixels(c, r);
        p.iter().skip(3).step_by(4).map(|a| *a as f64).sum::<f64>() / (p.len() / 4) as f64 / 255.0
    };
    let full_alpha = alpha(&c, place);
    // What the box reads with the card hidden and its picture gone (not quite nothing: the
    // read of a box at rest takes in a strip of the drawing around it).
    card.set_visible(false);
    frames(&c, 3);
    wait_for("gone", || c.n_fading() == 0 && !c.is_animating());
    frames(&c, 2);
    let empty = alpha(&c, place);
    assert!(empty < full_alpha - 0.5, "the empty box reads apart from the card: {empty} against {full_alpha}");
    card.set_visible(true);
    wait_for("back", || !c.is_animating() && c.n_fading() == 0);
    frames(&c, 2);
    card.set_visible(false);
    // (The picture is made in the layout pass after it hid.)
    frames(&c, 3);
    if animate_hiding && motion_level(&c) != "off" {
        assert_eq!(c.fading_of(&card).len(), 1, "its picture fades");
    }
    if !mid_fade {
        wait_for("gone", || c.n_fading() == 0 && !c.is_animating());
        frames(&c, 2);
    }
    let clock = c.frame_clock().expect("a frame clock");
    let painted = Rc::new(Cell::new(0u32));
    let (cc, cd, pt) = (c.clone(), card.clone(), painted.clone());
    // Each painted frame's read of the box, from the last one drawn hidden on.
    let reads: Rc<std::cell::RefCell<Vec<(i64, f64, bool)>>> = Rc::default();
    let rd = reads.clone();
    let after = clock.connect_after_paint(move |clock| {
        if !cd.is_visible() {
            rd.borrow_mut().clear();
            rd.borrow_mut().push((clock.frame_counter(), alpha(&cc, place), false));
            return;
        }
        pt.set(pt.get() + 1);
        let drawn = cc.drawn_placement(&cd).map(|p| p.rect);
        let growing = drawn.is_some_and(|r| r.h < 1.0 || r.w < 1.0);
        let a = alpha(&cc, place);
        rd.borrow_mut().push((clock.frame_counter(), a, growing));
    });
    // (The last frame drawn while hidden: the show may come before another is painted.)
    reads.borrow_mut().push((clock.frame_counter(), alpha(&c, place), false));
    match how {
        Show::Between => {
            let cd = card.clone();
            glib::idle_add_local_once(move || cd.set_visible(true));
        }
        Show::Tick => {
            let cd = card.clone();
            c.add_tick_callback(move |_, _| {
                cd.set_visible(true);
                glib::ControlFlow::Break
            });
        }
        Show::Layout => {
            let cd = card.clone();
            let once: Rc<Cell<Option<glib::SignalHandlerId>>> = Rc::default();
            let o = once.clone();
            once.set(Some(clock.connect_layout(move |clock| {
                cd.set_visible(true);
                if let Some(h) = o.take() {
                    clock.disconnect(h);
                }
            })));
            clock.request_phase(gdk::FrameClockPhase::LAYOUT);
        }
    }
    wait_for("shown", || card.is_visible());
    frames(&c, 3);
    wait_for("settled", || !c.is_animating() && c.n_fading() == 0);
    frames(&c, 2);
    clock.disconnect(after);
    let mut problems = Vec::new();
    // A blank frame: the box reads empty after it had something in it (the picture still
    // fading, or the card come back), or for more than the first two frames after the
    // show (a fade in from nothing starts close to nothing at an easing's start).
    let reads = reads.take();
    let blank = |a: f64| a <= empty + 0.01;
    let mut had = !reads.is_empty() && !blank(reads[0].1);
    for (n, &(frame, a, growing)) in reads.iter().enumerate().skip(1) {
        if blank(a) && !growing && (had || n > 2) {
            problems.push(format!("frame {frame}: nothing drawn in the card's box ({a:.3}, empty {empty:.3}); reads {reads:?}"));
        }
        had |= !blank(a);
    }
    let fades = animate_hiding && motion_level(&c) != "off";
    if mid_fade && fades && reads.first().is_some_and(|r| blank(r.1)) {
        problems.push(format!("mid-fade, but the last hidden frame read empty: {reads:?}"));
    }
    let full = {
        let p = pixels(&c, place);
        mean(&p)
    };
    if (full.0 - before.0).abs() > 0.02 || (full.2 - before.2).abs() > 0.02 {
        problems.push(format!("at the end not the card in its box: {full:?}, before {before:?}"));
    }
    if painted.get() < 3 {
        problems.push(format!("only {} frames painted after it was shown", painted.get()));
    }
    g.window.destroy();
    problems
}

/// The motion level the container goes by: "full", "reduced" or "off".
fn motion_level(c: &AnimatedContainer) -> &'static str {
    match gtk_smth::motion::level(c) {
        gtk_smth::motion::MotionLevel::Full => "full",
        gtk_smth::motion::MotionLevel::Reduced => "reduced",
        _ => "off",
    }
}

/// A hidden card shown again never leaves its box blank for a frame: with `animate-hiding`
/// on and off, while its picture fades and after, shown between frames, from a tick
/// callback and from the layout phase (`shown_again`).
fn shown_again_every_frame() {
    for animate_hiding in [true, false] {
        for mid_fade in [true, false] {
            for how in [Show::Between, Show::Tick, Show::Layout] {
                let problems = shown_again(animate_hiding, mid_fade, how);
                assert!(problems.is_empty(), "animate-hiding {animate_hiding}, mid-fade {mid_fade}, {how:?}: {problems:#?}");
            }
        }
    }
}

/// `shown_again_every_frame` at reduced motion (the picture turns around, or the child
/// fades in) and with animations off (it is there at once).
fn shown_again_reduced_and_off() {
    let settings = gtk::Settings::default().unwrap();
    if !settings.is_gtk_enable_animations() {
        return;
    }
    let cases = || {
        for animate_hiding in [true, false] {
            for mid_fade in [true, false] {
                for how in [Show::Between, Show::Tick, Show::Layout] {
                    let problems = shown_again(animate_hiding, mid_fade, how);
                    assert!(problems.is_empty(), "animate-hiding {animate_hiding}, mid-fade {mid_fade}, {how:?}: {problems:#?}");
                }
            }
        }
    };
    if let Some(pspec) = settings.find_property("gtk-interface-reduced-motion") {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        let before = settings.property_value("gtk-interface-reduced-motion");
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
        cases();
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
    settings.set_gtk_enable_animations(false);
    for how in [Show::Between, Show::Tick, Show::Layout] {
        let problems = shown_again(true, false, how);
        assert!(problems.is_empty(), "animations off, {how:?}: {problems:#?}");
    }
    settings.set_gtk_enable_animations(true);
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the content fade tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let tests: [(&str, fn()); 8] = [
        ("resize_crossfades", resize_crossfades),
        ("clip_lays_out_the_end", clip_lays_out_the_end),
        ("picture_crossfades_to_new_content", picture_crossfades_to_new_content),
        ("retarget_mid_crossfade", retarget_mid_crossfade),
        ("per_item_mode", per_item_mode),
        ("crossfade_from_allocation", crossfade_from_allocation),
        ("going_mid_crossfade_carries_the_mix", going_mid_crossfade_carries_the_mix),
        ("shown_again_every_frame", shown_again_every_frame),
    ];
    // (A test's name runs only that one.)
    let only = std::env::args().nth(1);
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
    let settings_tests: [(&str, fn()); 2] = [("at_rest_reduced_and_off", at_rest_reduced_and_off), ("shown_again_reduced_and_off", shown_again_reduced_and_off)];
    for (name, test) in settings_tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
