//! Children scaled while they move (`SizeMode::Scale`) are drawn from a texture of their
//! drawing, not live: their text isn't drawn again at every new scale. Checked with the
//! GPU renderer and again with the Cairo renderer (the test runs itself once more with
//! `GSK_RENDERER=cairo`): drawn from a texture on the way once there was time to render
//! it, close to the live drawing on the pixels, new content shown in the frame it comes
//! (rendered anew), live and the same as the stock drawing once settled, and the switch
//! that turns it off; with Cairo the textures rendered between frames when there is time,
//! and inside a frame only after a few frames without time (not in a layout change); with
//! a GPU renderer between frames, several in one
//! render, and inside a frame only after a few frames without time, and new content in a
//! layout change (with a new size, or at its size while another card gets one) drawn
//! live in its frame, not rendered inside it, and a render inside a frame never from a
//! card's drawing of the frame before when it drew anew since; with Cairo, a
//! card's blurred shadows drawn from images while it is drawn live scaled, as GSK draws
//! them on the pixels, and a texture rendered in several bands the same bytes as one
//! drawn in one. GTK runs on the
//! main thread, so this test has its own `main` (`harness = false`). Without a display it
//! is skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, glib, graphene, gsk, prelude::*};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, AnimatedLayoutManager, ChildLayout, MasonryLayout, SizeMode, TileLayout};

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

fn cairo() -> bool {
    std::env::var("GSK_RENDERER").is_ok_and(|r| r == "cairo")
}

const BLUE: (f64, f64, f64) = (0.1, 0.2, 0.9);
const RED: (f64, f64, f64) = (0.9, 0.1, 0.1);

/// A card with much text and a band of a colour the test changes (new content).
fn card(k: usize, colour: &Rc<Cell<(f64, f64, f64)>>) -> (gtk::Widget, gtk::DrawingArea) {
    let card = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).css_classes(["card"]).build();
    let band = gtk::DrawingArea::builder().content_height(16).build();
    let c = colour.clone();
    band.set_draw_func(move |_, cr, w, h| {
        let (r, g, b) = c.get();
        cr.set_source_rgb(r, g, b);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
    });
    card.append(&band);
    card.append(&gtk::Label::builder().label(format!("Card {k}")).xalign(0.0).css_classes(["title-3"]).build());
    for line in 0..6 {
        let text = format!("Line {line} of card {k}: some words that wrap inside the card as text does");
        card.append(&gtk::Label::builder().label(text).xalign(0.0).wrap(true).build());
    }
    (card.upcast(), band)
}

struct Grid {
    window: gtk::Window,
    c: AnimatedContainer,
    cards: Vec<gtk::Widget>,
    bands: Vec<gtk::DrawingArea>,
    colours: Vec<Rc<Cell<(f64, f64, f64)>>>,
}

/// A window with a 2-column grid of four cards of text in the `scale` size mode, settled.
fn grid() -> Grid {
    grid_in(None)
}

/// [`grid`] with another tile layout (`MasonryLayout`: each card as tall as its content).
fn grid_in(layout: Option<TileLayout>) -> Grid {
    let c = AnimatedContainer::new();
    if let Some(layout) = layout {
        c.set_layout(layout.upcast_ref::<AnimatedLayoutManager>());
    }
    tiles(&c).set_columns(2);
    c.set_size_mode(SizeMode::Scale);
    let colours: Vec<_> = (0..4).map(|_| Rc::new(Cell::new(BLUE))).collect();
    let (cards, bands): (Vec<_>, Vec<_>) = colours.iter().enumerate().map(|(k, colour)| card(k, colour)).unzip();
    for w in &cards {
        c.append(w, ChildLayout::default());
    }
    let window = gtk::Window::builder().child(&c).default_width(700).default_height(600).build();
    window.present();
    wait_for("settled", || c.width() > 0 && c.is_mapped() && !c.is_animating());
    frames(&c, 2);
    Grid { window, c, cards, bands, colours }
}

/// The container's drawing in the last frame (GTK keeps it until it draws again), in its
/// parent's coordinates.
fn drawn(c: &AnimatedContainer) -> gsk::RenderNode {
    let snapshot = gtk::Snapshot::new();
    c.parent().expect("in a window").snapshot_child(c, &snapshot);
    snapshot.to_node().expect("drawn")
}

/// The container drawn again now, at the same moment of its animation (the frame time is
/// the same), with textures for scaled children or live.
fn drawn_again(c: &AnimatedContainer, textures: bool) -> gsk::RenderNode {
    gtk_smth::__private::set_scaled_cache(textures);
    c.queue_draw();
    let node = drawn(c);
    gtk_smth::__private::set_scaled_cache(true);
    node
}

/// `node` (the container's drawing, see [`drawn`]) rendered over `r` (the container's
/// coordinates): RGBA bytes.
fn pixels(c: &AnimatedContainer, node: &gsk::RenderNode, r: &graphene::Rect) -> Vec<u8> {
    let renderer = c.native().unwrap().renderer().unwrap();
    let o = c.compute_point(&c.parent().unwrap(), &graphene::Point::zero()).unwrap();
    let r = graphene::Rect::new((r.x() + o.x()).floor(), (r.y() + o.y()).floor(), r.width().ceil(), r.height().ceil());
    let texture = renderer.render_texture(node, Some(&r));
    let mut downloader = gdk::TextureDownloader::new(&texture);
    downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
    downloader.download_bytes().0.to_vec()
}

/// The mean difference per channel of two pictures of the same box (0 to 255).
fn difference(a: &[u8], b: &[u8]) -> f64 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(x, y)| (*x as f64 - *y as f64).abs()).sum::<f64>() / a.len() as f64
}

/// How many pixels are mostly red.
fn red_pixels(p: &[u8]) -> usize {
    p.chunks(4).filter(|px| px[0] > 150 && px[1] < 90 && px[2] < 90).count()
}

/// Text nodes and pictures (textures, or images in Cairo nodes) in `node`.
fn count(node: &gsk::RenderNode, text: &mut usize, pictures: &mut usize) {
    let children: Vec<gsk::RenderNode> = match node.node_type() {
        gsk::RenderNodeType::TextNode => {
            *text += 1;
            vec![]
        }
        gsk::RenderNodeType::TextureNode | gsk::RenderNodeType::TextureScaleNode | gsk::RenderNodeType::CairoNode => {
            *pictures += 1;
            vec![]
        }
        gsk::RenderNodeType::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>().unwrap();
            (0..n.n_children()).map(|k| n.child(k)).collect()
        }
        gsk::RenderNodeType::TransformNode => vec![node.downcast_ref::<gsk::TransformNode>().unwrap().child()],
        gsk::RenderNodeType::OpacityNode => vec![node.downcast_ref::<gsk::OpacityNode>().unwrap().child()],
        gsk::RenderNodeType::ClipNode => vec![node.downcast_ref::<gsk::ClipNode>().unwrap().child()],
        gsk::RenderNodeType::RoundedClipNode => vec![node.downcast_ref::<gsk::RoundedClipNode>().unwrap().child()],
        gsk::RenderNodeType::DebugNode => vec![node.downcast_ref::<gsk::DebugNode>().unwrap().child()],
        _ => vec![],
    };
    for child in children {
        count(&child, text, pictures);
    }
}

fn counts(node: &gsk::RenderNode) -> (usize, usize) {
    let (mut text, mut pictures) = (0, 0);
    count(node, &mut text, &mut pictures);
    (text, pictures)
}

/// How much larger than its own size `w` is drawn now (its box over its allocation).
fn scale_of(c: &AnimatedContainer, w: &gtk::Widget) -> f64 {
    let b = w.compute_bounds(c).expect("placed");
    b.width() as f64 / w.width().max(1) as f64
}

/// While the cards move scaled, each frame is drawn from textures (no text drawn live)
/// and is close to drawing them live at the same moment; once settled, they are drawn
/// live again, the same as with the textures turned off (as sharp as at rest).
fn drawn_from_textures_and_live_at_rest() {
    let g = grid();
    let c = &g.c;
    let (text_at_rest, bands) = counts(&drawn(c));
    assert!(text_at_rest >= 4 * 7, "the cards' text drawn live at rest: {text_at_rest}");
    assert_eq!(bands, 4, "each card's band is a picture of its own");
    let first = c.scaled_cache_counts();
    let ahead = gtk_smth::__private::scaled_cache_ahead();
    let waited = gtk_smth::__private::scaled_cache_gpu().2;
    // The cards are clearly scaled for a few frames of each move, and each frame looked
    // at is drawn three more times: on a busy machine a move can be over after one or
    // two of them (2026-12-10). So the cards move to and fro until three frames were
    // looked at in all; every frame of every move is checked.
    let (mut checked, mut textured) = (0, 0);
    let mut rounds = 0;
    while checked < 3 {
        assert!(rounds < 20, "checked frames on the way in {rounds} moves: {checked}");
        rounds += 1;
        let before = c.scaled_cache_counts();
        tiles(c).set_columns(if rounds % 2 == 1 { 3 } else { 2 });
        wait_for("moving", || c.is_animating());
        let mut n = 0;
        while c.is_animating() {
            frames(c, 1);
            n += 1;
            assert!(n < 300, "settles");
            // Only the frames where every card is clearly scaled (near the end it is drawn
            // live: at a scale of 1 that is as cheap).
            if !g.cards.iter().all(|w| (scale_of(c, w) - 1.0).abs() > 0.02) {
                continue;
            }
            let node = drawn(c);
            let (text, pictures) = counts(&node);
            // A card is drawn live until its texture is rendered between frames, as far as
            // the time before the next frame allows (with a GPU renderer also inside a frame
            // after a few frames of waiting).
            if text == 0 {
                textured += 1;
            }
            assert_eq!(pictures, 4, "move {rounds}, frame {n}: each card from one texture (its band in it), or live");
            let live = drawn_again(c, false);
            assert!(counts(&live).0 >= 4 * 7, "move {rounds}, frame {n}: the switch draws them live");
            for w in &g.cards {
                let r = w.compute_bounds(c).unwrap();
                let d = difference(&pixels(c, &node, &r), &pixels(c, &live, &r));
                // (The glyphs are hinted at the texture's zoom, not at this scale: a little
                // softer, 2–9 a channel on these cards of text.)
                assert!(d < 12.0, "move {rounds}, frame {n}: close to the live drawing: {d:.2} at {:.3}", scale_of(c, w));
            }
            checked += 1;
        }
        // At most a texture per zoom step and card on the way (not one a frame).
        let after = c.scaled_cache_counts();
        assert!(after.1 - before.1 <= 4 * 4, "move {rounds}: few textures: {}", after.1 - before.1);
        frames(c, 2);
        let node = drawn(c);
        let stock = drawn_again(c, false);
        let (text, pictures) = counts(&node);
        assert!(text >= 4 * 7, "move {rounds}, settled: the text drawn live again");
        assert_eq!((text, pictures), counts(&stock), "move {rounds}, settled: drawn as with the textures off");
        assert_eq!(pictures, 4, "move {rounds}, settled: no texture, the bands only");
        let r = graphene::Rect::new(0.0, 0.0, c.width() as f32, c.height() as f32);
        assert_eq!(difference(&pixels(c, &node, &r), &pixels(c, &stock, &r)), 0.0, "move {rounds}, settled: the same pixels as drawn live");
    }
    // (With Cairo, whether there was time depends on these checks: see
    // `cairo_textures_between_frames`; with a GPU renderer they are rendered inside a frame
    // after waiting, see `gpu_textures_in_batches`.)
    if !cairo() {
        let after = c.scaled_cache_counts();
        let waited = gtk_smth::__private::scaled_cache_gpu().2 - waited;
        assert!(textured > 0 || waited > 0, "frames drawn from textures: {textured} of {checked}, or waiting for one");
        assert!(after.1 > first.1 || waited > 0, "textures rendered: {first:?} → {after:?}");
        assert_eq!(gtk_smth::__private::scaled_cache_ahead().0, ahead.0, "GPU: none rendered the Cairo way");
    }
    if rounds > 1 {
        println!("  {checked} frames checked in {rounds} moves");
    }
    g.window.destroy();
}

/// New content in a card while it moves scaled shows in the frame it comes (a new
/// texture, or live with the Cairo renderer for that frame), in every frame after it, and
/// the card goes on from a texture.
fn new_content_shows_that_frame() {
    let g = grid();
    let c = &g.c;
    tiles(c).set_columns(3);
    wait_for("moving", || c.is_animating());
    frames(c, 3);
    assert!(c.is_animating(), "still moving");
    let w = &g.cards[1];
    let band = &g.bands[1];
    let band_box = |c: &AnimatedContainer| band.compute_bounds(c).unwrap();
    assert_eq!(red_pixels(&pixels(c, &drawn(c), &band_box(c))), 0, "blue before");
    let before = c.scaled_cache_counts();
    g.colours[1].set(RED);
    band.queue_draw();
    frames(c, 1);
    assert!((scale_of(c, w) - 1.0).abs() > 0.02, "still scaled");
    let r = band_box(c);
    let red = red_pixels(&pixels(c, &drawn(c), &r));
    let area = (r.width() * r.height()) as usize;
    assert!(red * 2 > area, "the new content in the frame it came: {red} of {area} pixels red");
    let after = c.scaled_cache_counts();
    if cairo() {
        assert!(after.2 > before.2, "drawn live in that frame: {before:?} → {after:?}");
    } else {
        // (Live while it waits for its first texture: the checks here take the time
        // between frames; see `gpu_textures_in_batches`.)
        assert!(after.1 > before.1 || after.2 > before.2, "a new texture or live in that frame: {before:?} → {after:?}");
    }
    // The frames after it: still red (from a texture again once there was time).
    for k in 0..3 {
        frames(c, 1);
        if !c.is_animating() || (scale_of(c, w) - 1.0).abs() < 0.02 {
            break;
        }
        let r = band_box(c);
        assert!(red_pixels(&pixels(c, &drawn(c), &r)) * 2 > (r.width() * r.height()) as usize, "frame {k} after: red");
    }
    wait_for("settled", || !c.is_animating());
    g.colours[1].set(BLUE);
    g.window.destroy();
}

/// With the Cairo renderer the cards are drawn from textures rendered between frames
/// (inside a frame only after waiting for one: see `cairo_in_frame_after_waiting`), live
/// in the frame new content comes, and from new textures of it after. Nothing is checked
/// between the frames here, as the checks would take the time the textures are rendered
/// in.
fn cairo_textures_between_frames() {
    if !cairo() {
        return;
    }
    let g = grid();
    let c = &g.c;
    let before = c.scaled_cache_counts();
    let ahead = gtk_smth::__private::scaled_cache_ahead();
    let in_frame = gtk_smth::__private::scaled_cache_cairo_in_frame();
    moved_from_textures(c, "drawn from textures");
    // New content while the cards move: live in its frame (red), then textures of it.
    // (With every core busy the textures come late in a move, after the wait: the new
    // content goes in early in a move of its own.)
    tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
    wait_for("moving", || c.is_animating());
    frames(c, 1);
    let mid = c.scaled_cache_counts();
    g.colours[1].set(RED);
    g.bands[1].queue_draw();
    frames(c, 1);
    let changed = c.scaled_cache_counts();
    assert!(changed.2 > mid.2, "drawn live in that frame: {mid:?} → {changed:?}");
    wait_for("settled", || {
        c.queue_draw();
        !c.is_animating()
    });
    moved_from_textures(c, "from textures again");
    let after = c.scaled_cache_counts();
    // Every texture drawn was rendered between frames, or inside a frame after waiting.
    let rendered = gtk_smth::__private::scaled_cache_ahead().0 - ahead.0;
    let waited = gtk_smth::__private::scaled_cache_cairo_in_frame().0 - in_frame.0;
    assert!(rendered + waited >= after.1 - before.1, "rendered between frames: {rendered}, inside a frame after waiting: {waited}, of {}", after.1 - before.1);
    g.colours[1].set(BLUE);
    g.window.destroy();
}

/// With the Cairo renderer a texture is rendered after a frame only when it fits before
/// the next one: with frames that leave no time (each sleeps until just before the next
/// one is expected to start), no texture is rendered between frames and the renders are
/// put off; frames on time don't count as waiting for a render inside a frame, so the
/// cards are drawn live all the way (with every core busy the frames come late anyway,
/// and the cards may be rendered inside a frame after waiting: see
/// `cairo_in_frame_after_waiting`); and drawn from textures again once there is time.
fn no_render_without_time() {
    if !cairo() {
        return;
    }
    let g = grid();
    let c = &g.c;
    let clock = c.frame_clock().expect("realized");
    let slow = no_time_between_frames(c);
    let late = count_late_frames(c);
    let before = c.scaled_cache_counts();
    let ahead = gtk_smth::__private::scaled_cache_ahead();
    let in_frame = gtk_smth::__private::scaled_cache_cairo_in_frame();
    tiles(c).set_columns(3);
    wait_for("moving", || c.is_animating());
    late.0.set(0);
    let mut n = 0;
    while c.is_animating() && n < 20 {
        frames(c, 1);
        n += 1;
        let (text, pictures) = counts(&drawn(c));
        assert_eq!(pictures, 4, "frame {n}: each card from one texture (its band in it), or live");
        if late.0.get() < WAIT_FRAMES {
            assert!(text >= 4 * 7, "frame {n}: drawn live, no time for a texture ({} late frames)", late.0.get());
        }
    }
    let now = gtk_smth::__private::scaled_cache_ahead();
    assert_eq!(now.0, ahead.0, "no texture rendered between frames");
    assert!(now.2 > ahead.2, "renders put off: {ahead:?} → {now:?}");
    let waited = gtk_smth::__private::scaled_cache_cairo_in_frame().0 - in_frame.0;
    if late.0.get() < WAIT_FRAMES {
        assert_eq!(waited, 0, "none rendered inside a frame on time");
    }
    assert_eq!(c.scaled_cache_counts().1 - before.1, waited, "none drawn but those rendered inside a frame after waiting");
    clock.disconnect(slow);
    clock.disconnect(late.1);
    // Time again: from textures (nothing checked between the frames).
    wait_for("settled", || !c.is_animating());
    moved_from_textures(c, "from textures once there is time");
    g.window.destroy();
}

/// The frames a child waits for its texture before one is rendered inside a frame (late
/// ones with Cairo).
const WAIT_FRAMES: u32 = 8;

/// Count the frames of `c`'s clock that come late (a refresh and a half or more after the
/// frame before), from now on (reset the count to start again).
fn count_late_frames(c: &AnimatedContainer) -> (Rc<Cell<u32>>, glib::SignalHandlerId) {
    let late = Rc::new(Cell::new(0));
    let last = Cell::new(0i64);
    let l = late.clone();
    let id = c.frame_clock().expect("realized").connect_before_paint(move |clock| {
        let time = clock.frame_time();
        let (interval, _) = clock.refresh_info(time);
        let interval = if interval > 0 { interval } else { 16_667 };
        if last.get() > 0 && time - last.get() >= interval * 3 / 2 {
            l.set(l.get() + 1);
        }
        last.set(time);
    });
    (late, id)
}

/// Make every frame of `c`'s clock come late: each sleeps until a refresh after the next
/// frame is expected to start (no time left between frames, and a refresh missed), as
/// frames do with every core busy.
fn late_frames(c: &AnimatedContainer) -> glib::SignalHandlerId {
    c.frame_clock().expect("realized").connect_after_paint(|clock| {
        let time = clock.frame_time();
        let (interval, _) = clock.refresh_info(time);
        let interval = if interval > 0 { interval } else { 16_667 };
        let until = match clock.current_timings().map(|t| t.predicted_presentation_time()) {
            Some(p) if p > 0 => p,
            _ => time + interval,
        } + 2000;
        while glib::monotonic_time() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    })
}

/// Run until `c`'s next frame, without queueing a draw (it is moving: it draws in every
/// frame): [`drawn`] is then that frame's drawing, not one made for the check.
fn next_frame(c: &AnimatedContainer) {
    let clock = c.frame_clock().expect("realized");
    let next = clock.frame_counter() + 1;
    wait_for("the next frame", || clock.frame_counter() >= next);
}

/// With the Cairo renderer and frames that come late with no time between them (each
/// sleeps until a refresh after the next one should start, as with every core busy), the
/// cards are drawn live while they wait for a texture, none rendered (not before the
/// wait), and after a few frames rendered inside one frame, all four, and drawn from
/// them, close to the live drawing. Not in a layout change: while a card grows by a
/// line in every frame (the others laid out anew around it), the cards stay live however
/// long they waited, and are rendered inside the first frame after it.
fn cairo_in_frame_after_waiting() {
    if !cairo() {
        return;
    }
    // (Masonry: a card as tall as its content.)
    let g = grid_in(Some(MasonryLayout::new().upcast()));
    let c = &g.c;
    // (Long moves at an even pace, so that one outlasts the wait even when the frames
    // come late, as with every core busy.)
    c.set_timed(Some(TimedParams::new(1.5, Easing::LINEAR)));
    gtk_smth::__private::set_scaled_cache_gpu_budget(Some(100_000.0));
    let slow = late_frames(c);
    let ahead = gtk_smth::__private::scaled_cache_ahead();
    let scaled_by = |c: &AnimatedContainer, margin: f64| g.cards.iter().all(|w| (scale_of(c, w) - 1.0).abs() > margin);
    let scaled = |c: &AnimatedContainer| scaled_by(c, 0.02);
    // After the wait, not before. (A move whose frames come late, so that it ends before
    // the cards waited long enough, is followed by another, at most [`MOVES`].)
    let mut textured = None;
    for _ in 0..MOVES {
        tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
        wait_for("moving", || c.is_animating());
        let mut n = 0;
        while c.is_animating() && n < 30 {
            let before = (c.scaled_cache_counts(), gtk_smth::__private::scaled_cache_cairo_in_frame());
            next_frame(c);
            n += 1;
            if !scaled(c) {
                break;
            }
            let after = (c.scaled_cache_counts(), gtk_smth::__private::scaled_cache_cairo_in_frame());
            let node = drawn(c);
            let (text, pictures) = counts(&node);
            assert_eq!(pictures, 4, "frame {n}: each card from one texture or live");
            if after.1.0 == before.1.0 {
                assert!(text >= 4 * 7, "frame {n}: drawn live while waiting ({text} texts)");
                assert_eq!(after.0.1, before.0.1, "frame {n}: nothing rendered before the wait");
                continue;
            }
            // Rendered inside this frame: all four, drawn from them.
            assert_eq!(after.1.0 - before.1.0, 4, "frame {n}: the four cards' textures in one frame: {before:?} → {after:?}");
            assert_eq!(after.0.1 - before.0.1, 4, "frame {n}: drawn from them: {before:?} → {after:?}");
            assert_eq!(text, 0, "frame {n}: no text drawn live");
            let live = drawn_again(c, false);
            for w in &g.cards {
                let r = w.compute_bounds(c).unwrap();
                let d = difference(&pixels(c, &node, &r), &pixels(c, &live, &r));
                assert!(d < 12.0, "frame {n}: close to the live drawing: {d:.2} at {:.3}", scale_of(c, w));
            }
            textured = Some(n);
            break;
        }
        if textured.is_some() {
            break;
        }
        wait_for("settled", || {
            c.queue_draw();
            !c.is_animating()
        });
    }
    let at = textured.expect("rendered inside a frame after waiting");
    // (The move's first frame may be drawn before it is seen moving.)
    assert!(at >= 7, "waited first: rendered in frame {at}");
    wait_for("settled", || {
        c.queue_draw();
        !c.is_animating()
    });
    // Not in a layout change: card 3 gets a line before each frame, for a frame longer
    // than the wait above. (Near the end of the move: the cards scaled by more than a
    // hair, so drawn from textures if they have them.)
    let mut checked = false;
    for _ in 0..MOVES {
        tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
        wait_for("moving", || c.is_animating());
        let mut lines = Vec::new();
        let mut n = 0;
        let mut ok = true;
        while n <= at {
            let line = gtk::Label::builder().label(format!("Line {n} added while it moves")).xalign(0.0).build();
            g.cards[3].downcast_ref::<gtk::Box>().unwrap().append(&line);
            lines.push(line);
            let size3 = g.cards[3].height();
            let before = gtk_smth::__private::scaled_cache_cairo_in_frame();
            next_frame(c);
            n += 1;
            if !c.is_animating() || !scaled_by(c, 0.005) {
                ok = false;
                break;
            }
            assert!(g.cards[3].height() > size3, "frame {n}: card 3 laid out taller");
            let now = gtk_smth::__private::scaled_cache_cairo_in_frame();
            assert_eq!(now.0, before.0, "frame {n}: nothing rendered inside a layout change");
            let text = counts(&drawn(c)).0;
            assert!(text >= 4 * 7, "frame {n}: drawn live in a layout change ({text} texts)");
        }
        // The first frame after it: rendered inside it, all four (they waited).
        if ok {
            let before = gtk_smth::__private::scaled_cache_cairo_in_frame();
            next_frame(c);
            if c.is_animating() && scaled_by(c, 0.005) {
                let now = gtk_smth::__private::scaled_cache_cairo_in_frame();
                assert_eq!(now.0 - before.0, 4, "rendered inside the first frame after the layout changes: {before:?} → {now:?}");
                assert_eq!(counts(&drawn(c)).0, 0, "drawn from them");
                checked = true;
            }
        }
        wait_for("settled", || {
            c.queue_draw();
            !c.is_animating()
        });
        let card3 = g.cards[3].downcast_ref::<gtk::Box>().unwrap();
        for line in lines {
            card3.remove(&line);
        }
        if checked {
            break;
        }
        frames(c, 2);
        wait_for("settled", || {
            c.queue_draw();
            !c.is_animating()
        });
    }
    assert!(checked, "a move with layout changes longer than the wait");
    let now = gtk_smth::__private::scaled_cache_ahead();
    assert_eq!(now.0, ahead.0, "nothing rendered between frames");
    c.frame_clock().unwrap().disconnect(slow);
    gtk_smth::__private::set_scaled_cache_gpu_budget(None);
    g.window.destroy();
}

/// Move the cards (settled in a tile layout) between 2 and 3 columns, again and again, until
/// a move draws them from textures, at most [`MOVES`] times (Cairo; nothing checked
/// between the frames). Textures are rendered in the time left between frames, and the
/// Cairo frames of these four cards of text leave only a few ms of a refresh in a debug
/// build, even on an idle machine: a moment of other work on it takes that time away for
/// a whole move. Without that time they are rendered inside a frame after waiting, which
/// a move whose frames come late may end before. A library that renders none fails every
/// move.
fn moved_from_textures(c: &AnimatedContainer, what: &str) {
    let first = c.scaled_cache_counts();
    for _ in 0..MOVES {
        let before = c.scaled_cache_counts();
        tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
        wait_for("moving", || c.is_animating());
        wait_for("settled", || {
            c.queue_draw();
            !c.is_animating()
        });
        if c.scaled_cache_counts().0 > before.0 {
            return;
        }
    }
    panic!("{what}: none in {MOVES} moves ({first:?} → {:?})", c.scaled_cache_counts());
}

/// See [`moved_from_textures`].
const MOVES: usize = 6;

/// Make every frame of `c`'s clock sleep until a millisecond before the next frame is
/// expected to start (it starts about a refresh before this one is on screen): no time
/// left between frames.
fn no_time_between_frames(c: &AnimatedContainer) -> glib::SignalHandlerId {
    c.frame_clock().expect("realized").connect_after_paint(|clock| {
        let time = clock.frame_time();
        let (interval, _) = clock.refresh_info(time);
        let interval = if interval > 0 { interval } else { 16_667 };
        let until = match clock.current_timings().map(|t| t.predicted_presentation_time()) {
            Some(p) if p > 0 => p - interval,
            _ => time,
        } - 1000;
        while glib::monotonic_time() < until {
            std::thread::sleep(Duration::from_micros(200));
        }
    })
}

/// With a GPU renderer the textures are rendered between frames, several in one render
/// (each child from its part of one texture); with no time between frames the cards are
/// drawn live while they wait, none rendered then, and after a few frames rendered inside
/// a frame, all in one render, and drawn from their textures.
fn gpu_textures_in_batches() {
    if cairo() {
        return;
    }
    let g = grid();
    let c = &g.c;
    // Between frames: nothing checked while it moves (the checks take that time).
    let before = gtk_smth::__private::scaled_cache_gpu();
    let used = c.scaled_cache_counts();
    tiles(c).set_columns(3);
    wait_for("moving", || c.is_animating());
    wait_for("settled", || {
        c.queue_draw();
        !c.is_animating()
    });
    let after = gtk_smth::__private::scaled_cache_gpu();
    let (renders, textures) = (after.0 - before.0, after.1 - before.1);
    assert!(renders > 0 && textures > renders, "textures in batches: {textures} in {renders} renders");
    assert!(c.scaled_cache_counts().0 > used.0, "drawn from them");
    // No time between frames: live while waiting, then one render inside a frame.
    gtk_smth::__private::set_scaled_cache_gpu_budget(Some(100_000.0));
    let slow = no_time_between_frames(c);
    let before = gtk_smth::__private::scaled_cache_gpu();
    tiles(c).set_columns(2);
    wait_for("moving", || c.is_animating());
    let mut n = 0;
    let mut textured_at = None;
    while c.is_animating() && n < 20 {
        frames(c, 1);
        n += 1;
        if g.cards.iter().any(|w| (scale_of(c, w) - 1.0).abs() < 0.02) {
            continue;
        }
        let (text, pictures) = counts(&drawn(c));
        assert_eq!(pictures, 4, "frame {n}: each card from one texture or live");
        let now = gtk_smth::__private::scaled_cache_gpu();
        if text == 0 {
            if textured_at.is_none() {
                // Close to the live drawing, each card from its part of the batch.
                let node = drawn(c);
                let live = drawn_again(c, false);
                for w in &g.cards {
                    let r = w.compute_bounds(c).unwrap();
                    let d = difference(&pixels(c, &node, &r), &pixels(c, &live, &r));
                    assert!(d < 12.0, "frame {n}: close to the live drawing: {d:.2}");
                }
            }
            textured_at.get_or_insert((n, now));
        } else if textured_at.is_none() {
            assert_eq!(now.0, before.0, "frame {n}: nothing rendered while there is no time");
        }
    }
    let (at, now) = textured_at.expect("drawn from textures after waiting");
    assert!(at >= 3, "waited a few frames first: from textures in frame {at}");
    assert!(now.0 - before.0 == 1 && now.1 - before.1 >= 4, "all four in one render: {before:?} → {now:?}");
    // New content in a card drawn from a texture: a new texture in the frame it comes.
    if c.is_animating() && (scale_of(c, &g.cards[1]) - 1.0).abs() > 0.02 {
        let before = c.scaled_cache_counts();
        g.colours[1].set(RED);
        g.bands[1].queue_draw();
        frames(c, 1);
        let r = g.bands[1].compute_bounds(c).unwrap();
        let red = red_pixels(&pixels(c, &drawn(c), &r));
        assert!(red * 2 > (r.width() * r.height()) as usize, "the new content in the frame it came");
        if (scale_of(c, &g.cards[1]) - 1.0).abs() > 0.02 {
            let after = c.scaled_cache_counts();
            assert!(after.1 > before.1, "a new texture in that frame: {before:?} → {after:?}");
            assert_eq!(counts(&drawn(c)).0, 0, "from textures");
        }
        g.colours[1].set(BLUE);
    }
    c.frame_clock().unwrap().disconnect(slow);
    gtk_smth::__private::set_scaled_cache_gpu_budget(None);
    wait_for("settled", || !c.is_animating());
    g.window.destroy();
}

/// With a GPU renderer, new content that comes with a new size (the card laid out anew,
/// as when a layout change gives it another size while it moves) is drawn live in the
/// frame it comes, even after a calm frame, not rendered into a texture inside that
/// frame: that frame is one where the children that start moving are drawn live too, and
/// a render inside it (GTK waits for the GPU) only makes it longer. Its texture is
/// rendered after that frame. New content of the same size is still rendered inside its
/// frame (see `gpu_textures_in_batches`).
fn resized_content_live_in_its_frame() {
    if cairo() {
        return;
    }
    let g = grid();
    let c = &g.c;
    let w = &g.cards[1];
    // A calm frame: every card from a texture at its zoom, none waiting (a frame after one
    // where children waited draws new content live anyway).
    moving_until_calm(c, std::slice::from_ref(w));
    // No time between frames from now on (nothing rendered after a frame), and room in
    // the frame for every card's texture: the others, drawn anew at their size, are
    // rendered in the frame; the card with the new size is drawn live.
    let slow = no_time_between_frames(c);
    gtk_smth::__private::set_scaled_cache_gpu_budget(Some(100_000.0));
    // (The renders after the calm frame done first: an idle below theirs.)
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    glib::idle_add_local_full(glib::Priority::LOW, move || {
        d.set(true);
        glib::ControlFlow::Break
    });
    wait_for("the renders after the calm frame", || done.get());
    let line = gtk::Label::builder().label("A line added while it moves, so the card is taller").xalign(0.0).wrap(true).build();
    // (At the top, under the band: the card is drawn cut off at its box, which grows to
    // the new size as it moves, so a line at the bottom may not show yet near the end.)
    w.downcast_ref::<gtk::Box>().unwrap().insert_child_after(&line, Some(&g.bands[1]));
    let before = c.scaled_cache_counts();
    // (The next frame, without queueing a draw after it: [`drawn`] is then that frame's
    // drawing, not one made for the check.)
    let clock = c.frame_clock().expect("realized");
    let next = clock.frame_counter() + 1;
    wait_for("the next frame", || clock.frame_counter() >= next);
    assert!((scale_of(c, w) - 1.0).abs() > 0.02, "still scaled");
    let node = drawn(c);
    let after = c.scaled_cache_counts();
    // (The card's title, six lines and the new one: eight texts drawn live.)
    let text = counts(&node).0;
    assert!(after.2 > before.2 && text >= 8, "drawn live in that frame: {text} texts, {before:?} → {after:?}");
    // The new line shows in that frame: dark pixels of text where it is.
    let r = line.compute_bounds(c).unwrap();
    let dark = pixels(c, &node, &r).chunks(4).filter(|p| (p[0] as u32 + p[1] as u32 + p[2] as u32) < 300 && p[3] > 200).count();
    assert!(dark > 20, "the new line drawn in the frame it came: {dark} dark pixels");
    // Its new drawing wasn't rendered inside that frame (with the others' textures): with
    // no time between frames it is still live in the next one.
    let next = clock.frame_counter() + 1;
    wait_for("the frame after", || clock.frame_counter() >= next);
    if (scale_of(c, w) - 1.0).abs() > 0.02 {
        let text = counts(&drawn(c)).0;
        assert!(text >= 8, "not rendered inside the frame it came: live in the next ({text} texts)");
    }
    c.frame_clock().unwrap().disconnect(slow);
    gtk_smth::__private::set_scaled_cache_gpu_budget(None);
    // With time between frames again: the cards go on from textures.
    let before = c.scaled_cache_counts();
    tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
    wait_for("moving", || c.is_animating());
    wait_for("settled", || {
        c.queue_draw();
        !c.is_animating()
    });
    assert!(c.scaled_cache_counts().0 > before.0, "from textures again");
    g.window.destroy();
}

/// Move the cards (settled in a tile layout) between 2 and 3 columns until a frame while
/// they move is calm: every card drawn from a texture at its zoom and none waiting for
/// one, `scaled` still well away from their own size. The textures are rendered between
/// frames, and a moment of other work on a busy machine may leave no time for them in a
/// whole move: then the next move, at most [`MOVES`].
fn moving_until_calm(c: &AnimatedContainer, scaled: &[gtk::Widget]) {
    for _ in 0..MOVES {
        tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
        wait_for("moving", || c.is_animating());
        for _ in 0..60 {
            let waited = gtk_smth::__private::scaled_cache_gpu().2;
            frames(c, 1);
            if !c.is_animating() || scaled.iter().any(|w| (scale_of(c, w) - 1.0).abs() <= 0.05) {
                break;
            }
            if counts(&drawn(c)).0 == 0 && gtk_smth::__private::scaled_cache_gpu().2 == waited {
                return;
            }
        }
        wait_for("settled", || {
            c.queue_draw();
            !c.is_animating()
        });
    }
    panic!("a calm frame while it moves: none in {MOVES} moves");
}

/// Start the cards moving and run until a calm frame (see [`moving_until_calm`]: a frame
/// after one where children waited draws new content live anyway), then take away the time between frames (nothing rendered after a frame) and leave room
/// in a frame for every card's texture, with the renders after the calm frame done.
fn calm_then_no_time(g: &Grid) -> glib::SignalHandlerId {
    let c = &g.c;
    moving_until_calm(c, &g.cards);
    let slow = no_time_between_frames(c);
    gtk_smth::__private::set_scaled_cache_gpu_budget(Some(100_000.0));
    let done = Rc::new(Cell::new(false));
    let d = done.clone();
    glib::idle_add_local_full(glib::Priority::LOW, move || {
        d.set(true);
        glib::ControlFlow::Break
    });
    wait_for("the renders after the calm frame", || done.get());
    slow
}

/// With a GPU renderer, a card drawn anew at its own size in a frame where another card
/// is laid out at a new size (a layout change) is drawn live in that frame, as the
/// resized one is, not rendered into a texture inside it, though it is drawn before the
/// resized one; the frame looks as GSK draws it live.
fn same_size_content_live_in_a_layout_change() {
    if cairo() {
        return;
    }
    // (Masonry: each card as tall as its own content.)
    let g = grid_in(Some(MasonryLayout::new().upcast()));
    let c = &g.c;
    let slow = calm_then_no_time(&g);
    // Card 0 (drawn first) gets new content at its size; card 3 (drawn last) a line that
    // makes it taller.
    let size0 = (g.cards[0].width(), g.cards[0].height());
    g.colours[0].set(RED);
    g.bands[0].queue_draw();
    let line = gtk::Label::builder().label("A line added while it moves, so the card is taller").xalign(0.0).wrap(true).build();
    g.cards[3].downcast_ref::<gtk::Box>().unwrap().append(&line);
    let before = c.scaled_cache_counts();
    let gpu = gtk_smth::__private::scaled_cache_gpu();
    let clock = c.frame_clock().expect("realized");
    let next = clock.frame_counter() + 1;
    wait_for("the next frame", || clock.frame_counter() >= next);
    assert!(g.cards.iter().all(|w| (scale_of(c, w) - 1.0).abs() > 0.02), "still scaled");
    assert_eq!((g.cards[0].width(), g.cards[0].height()), size0, "card 0 kept its size");
    let node = drawn(c);
    let after = c.scaled_cache_counts();
    let now = gtk_smth::__private::scaled_cache_gpu();
    assert_eq!(now.0, gpu.0, "nothing rendered inside the frame of the layout change: {gpu:?} → {now:?}, {before:?} → {after:?}");
    assert_eq!(after.1, before.1, "no texture rendered for that frame: {before:?} → {after:?}");
    // The new content shows in that frame, as drawn live.
    let r = g.bands[0].compute_bounds(c).unwrap();
    let red = red_pixels(&pixels(c, &node, &r));
    assert!(red * 2 > (r.width() * r.height()) as usize, "card 0's new content in the frame it came: {red} red");
    let live = drawn_again(c, false);
    for w in &g.cards {
        let r = w.compute_bounds(c).unwrap();
        let d = difference(&pixels(c, &node, &r), &pixels(c, &live, &r));
        assert!(d < 12.0, "close to the live drawing: {d:.2}");
    }
    c.frame_clock().unwrap().disconnect(slow);
    gtk_smth::__private::set_scaled_cache_gpu_budget(None);
    wait_for("settled", || {
        c.queue_draw();
        !c.is_animating()
    });
    g.colours[0].set(BLUE);
    g.window.destroy();
}

/// With a GPU renderer, a render inside a frame (the cards waited a few frames without
/// time between frames for their textures) doesn't take a card not drawn yet in that
/// frame from its last frame's drawing when it is drawn anew in this one: no texture of
/// that frame is dropped unused; the frame looks as GSK draws it live.
fn no_stale_drawing_in_a_frame_render() {
    if cairo() {
        return;
    }
    let g = grid();
    let c = &g.c;
    gtk_smth::__private::set_scaled_cache_gpu_budget(Some(100_000.0));
    let slow = no_time_between_frames(c);
    let mut checked = false;
    // (A move that ends before the cards waited long enough, its frames late on a busy
    // machine, is followed by another, at most [`MOVES`].)
    for _ in 0..MOVES {
        tiles(c).set_columns(if tiles(c).columns() == 2 { 3 } else { 2 });
        wait_for("moving", || c.is_animating());
        let mut n = 0;
        while c.is_animating() && n < 20 {
            // Card 3 (drawn last) is drawn anew in every frame, at its size.
            g.colours[3].set(if n % 2 == 0 { RED } else { BLUE });
            g.bands[3].queue_draw();
            let unused = gtk_smth::__private::scaled_cache_unused();
            let gpu = gtk_smth::__private::scaled_cache_gpu();
            frames(c, 1);
            n += 1;
            let now = gtk_smth::__private::scaled_cache_gpu();
            if now.0 == gpu.0 {
                continue;
            }
            if g.cards.iter().any(|w| (scale_of(c, w) - 1.0).abs() < 0.02) {
                break;
            }
            let dropped = gtk_smth::__private::scaled_cache_unused() - unused;
            assert_eq!(dropped, 0, "frame {n}: no texture rendered in it for a drawing it doesn't show ({gpu:?} → {now:?})");
            let node = drawn(c);
            let live = drawn_again(c, false);
            for w in &g.cards {
                let r = w.compute_bounds(c).unwrap();
                let d = difference(&pixels(c, &node, &r), &pixels(c, &live, &r));
                assert!(d < 12.0, "frame {n}: close to the live drawing: {d:.2}");
            }
            checked = true;
            break;
        }
        if checked {
            break;
        }
        wait_for("settled", || {
            c.queue_draw();
            !c.is_animating()
        });
    }
    assert!(checked, "a render inside a frame after waiting");
    c.frame_clock().unwrap().disconnect(slow);
    gtk_smth::__private::set_scaled_cache_gpu_budget(None);
    wait_for("settled", || {
        c.queue_draw();
        !c.is_animating()
    });
    g.colours[3].set(BLUE);
    g.window.destroy();
}

/// Outset shadows in `node`: (blurred, not blurred).
fn shadows(node: &gsk::RenderNode) -> (usize, usize) {
    match node.node_type() {
        gsk::RenderNodeType::OutsetShadowNode => {
            let n = node.downcast_ref::<gsk::OutsetShadowNode>().unwrap();
            if n.blur_radius() / 2.0 > 1.0 { (1, 0) } else { (0, 1) }
        }
        _ => {
            let children: Vec<gsk::RenderNode> = match node.node_type() {
                gsk::RenderNodeType::ContainerNode => {
                    let n = node.downcast_ref::<gsk::ContainerNode>().unwrap();
                    (0..n.n_children()).map(|k| n.child(k)).collect()
                }
                gsk::RenderNodeType::TransformNode => vec![node.downcast_ref::<gsk::TransformNode>().unwrap().child()],
                gsk::RenderNodeType::OpacityNode => vec![node.downcast_ref::<gsk::OpacityNode>().unwrap().child()],
                gsk::RenderNodeType::ClipNode => vec![node.downcast_ref::<gsk::ClipNode>().unwrap().child()],
                gsk::RenderNodeType::RoundedClipNode => vec![node.downcast_ref::<gsk::RoundedClipNode>().unwrap().child()],
                gsk::RenderNodeType::DebugNode => vec![node.downcast_ref::<gsk::DebugNode>().unwrap().child()],
                _ => vec![],
            };
            children.iter().map(shadows).fold((0, 0), |a, b| (a.0 + b.0, a.1 + b.1))
        }
    }
}

/// With the Cairo renderer, cards with a card's shadows (two blurred, a 1 px outline)
/// scaled while they move and drawn live (no time between frames for their textures, in
/// the frames before they are rendered inside one after waiting):
/// their blurred shadows are drawn from images (GSK draws them the slow way off the pixel
/// grid), the outline live, and the frame looks as with GSK's own shadows; with the
/// images turned off, GSK's shadows are back.
fn shadows_from_images() {
    if !cairo() {
        return;
    }
    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".shadowed { background: white; border-radius: 12px; \
         box-shadow: 0 0 0 1px rgba(0, 0, 6, 0.03), 0 1px 3px 1px rgba(0, 0, 6, 0.07), 0 2px 6px 2px rgba(0, 0, 6, 0.03); }",
    );
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let g = grid();
    let c = &g.c;
    // (A long move at an even pace: the frames before the wait ends are scaled well away
    // from 1 even when they come late, as with every core busy.)
    c.set_timed(Some(TimedParams::new(1.5, Easing::LINEAR)));
    for card in &g.cards {
        card.add_css_class("shadowed");
    }
    frames(c, 3);
    assert_eq!(shadows(&drawn(c)), (8, 4), "at rest: GSK's shadows, two blurred ones a card");
    let slow = no_time_between_frames(c);
    let before = gtk_smth::__private::scaled_shadows();
    tiles(c).set_columns(3);
    wait_for("moving", || c.is_animating());
    let mut checked = 0;
    while c.is_animating() && checked < 6 {
        frames(c, 1);
        if (scale_of(c, &g.cards[0]) - 1.0).abs() < 0.02 {
            continue;
        }
        let node = drawn(c);
        let (text, _) = counts(&node);
        // (After waiting, the cards are rendered inside a frame: see
        // `cairo_in_frame_after_waiting`. Only the frames before.)
        if text == 0 {
            break;
        }
        assert!(text >= 4 * 7, "drawn live (no time for textures): {text} texts");
        assert_eq!(shadows(&node), (0, 4), "the blurred shadows from images, the outline live");
        // The same moment with GSK's shadows.
        gtk_smth::__private::set_scaled_shadows(false);
        let gsk_drawn = drawn_again(c, true);
        gtk_smth::__private::set_scaled_shadows(true);
        assert_eq!(shadows(&gsk_drawn), (8, 4), "off: GSK's shadows");
        // (Over an opaque page: the shadows alone are nearly transparent.)
        let r = graphene::Rect::new(0.0, 0.0, c.width() as f32, c.height() as f32);
        let page: gsk::RenderNode = gsk::ColorNode::new(&gdk::RGBA::new(0.95, 0.95, 0.96, 1.0), &graphene::Rect::new(-1000.0, -1000.0, 4000.0, 4000.0)).upcast();
        let on_page = |n: &gsk::RenderNode| -> gsk::RenderNode { gsk::ContainerNode::new(&[page.clone(), n.clone()]).upcast() };
        let (a, b) = (pixels(c, &on_page(&node), &r), pixels(c, &on_page(&gsk_drawn), &r));
        let largest = a.iter().zip(&b).map(|(x, y)| (*x as i32 - *y as i32).abs()).max().unwrap_or(0);
        let mean = difference(&a, &b);
        assert!(largest <= 6 && mean < 0.05, "as GSK draws them: largest {largest}, mean {mean}");
        checked += 1;
    }
    assert!(checked >= 3, "checked {checked} scaled frames");
    let after = gtk_smth::__private::scaled_shadows();
    assert!(after.0 > before.0 && after.1 > before.1, "images rendered and drawn: {before:?} → {after:?}");
    c.frame_clock().unwrap().disconnect(slow);
    wait_for("settled", || !c.is_animating());
    frames(c, 2);
    assert_eq!(shadows(&drawn(c)), (8, 4), "settled: GSK's shadows again");
    gtk::style_context_remove_provider_for_display(&display, &css);
    g.window.destroy();
}

/// With the Cairo renderer, every texture rendered between frames in several bands (of at
/// most 37 rows here) has the same bytes as the same texture drawn in one band: the
/// cards' labels, their colour band (a drawing area), their background, their outline and
/// their blurred shadows drawn from images. (With GSK's own shadows the cards drawn live
/// leave next to no time between frames here; that case is checked on the drawing alone
/// in `scaled_cache.rs`, `a_texture_in_bands_is_the_one_drawn_in_one`.)
fn cairo_textures_in_bands() {
    if !cairo() {
        return;
    }
    let css = gtk::CssProvider::new();
    css.load_from_string(
        ".shadowed { background: white; border-radius: 12px; \
         box-shadow: 0 0 0 1px rgba(0, 0, 6, 0.03), 0 1px 3px 1px rgba(0, 0, 6, 0.07), 0 2px 6px 2px rgba(0, 0, 6, 0.03); }",
    );
    let display = gdk::Display::default().unwrap();
    gtk::style_context_add_provider_for_display(&display, &css, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    let g = grid();
    let c = &g.c;
    for card in &g.cards {
        card.add_css_class("shadowed");
    }
    frames(c, 3);
    gtk_smth::__private::set_scaled_cache_band_rows(Some(37));
    gtk_smth::__private::set_scaled_cache_check_bands(true);
    let before = gtk_smth::__private::scaled_cache_band_checks();
    moved_from_textures(c, "drawn from textures");
    let after = gtk_smth::__private::scaled_cache_band_checks();
    assert!(after.0 > before.0, "textures drawn in several bands checked: {before:?} → {after:?}");
    assert_eq!(after.1, before.1, "the bytes of the texture drawn in one band: {before:?} → {after:?}: {:?}", gtk_smth::__private::scaled_cache_band_difference());
    gtk_smth::__private::set_scaled_cache_check_bands(false);
    gtk_smth::__private::set_scaled_cache_band_rows(None);
    gtk::style_context_remove_provider_for_display(&display, &css);
    g.window.destroy();
}

/// Turned off (for measuring), scaled children are drawn live in every frame.
fn off_switch() {
    let g = grid();
    let c = &g.c;
    gtk_smth::__private::set_scaled_cache(false);
    let before = c.scaled_cache_counts();
    tiles(c).set_columns(3);
    wait_for("moving", || c.is_animating());
    frames(c, 3);
    assert!(counts(&drawn(c)).0 >= 4 * 7, "live text while scaled");
    wait_for("settled", || !c.is_animating());
    let after = c.scaled_cache_counts();
    assert_eq!((after.0, after.1), (before.0, before.1), "no texture");
    gtk_smth::__private::set_scaled_cache(true);
    g.window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the scaled text tests");
        return;
    }
    if !animations() {
        println!("animations are off: skipping the scaled text tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let renderer = if cairo() { "cairo" } else { "default" };
    let tests: [(&str, fn()); 12] = [
        ("drawn_from_textures_and_live_at_rest", drawn_from_textures_and_live_at_rest),
        ("new_content_shows_that_frame", new_content_shows_that_frame),
        ("cairo_textures_between_frames", cairo_textures_between_frames),
        ("no_render_without_time", no_render_without_time),
        ("cairo_in_frame_after_waiting", cairo_in_frame_after_waiting),
        ("gpu_textures_in_batches", gpu_textures_in_batches),
        ("resized_content_live_in_its_frame", resized_content_live_in_its_frame),
        ("same_size_content_live_in_a_layout_change", same_size_content_live_in_a_layout_change),
        ("no_stale_drawing_in_a_frame_render", no_stale_drawing_in_a_frame_render),
        ("shadows_from_images", shadows_from_images),
        ("cairo_textures_in_bands", cairo_textures_in_bands),
        ("off_switch", off_switch),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name} ({renderer}): GTK complained: {complaints:?}");
        println!("test {name} ({renderer} renderer) ... ok");
    }
    // Once more with the Cairo renderer (it is picked once per process).
    if !cairo() {
        let status = std::process::Command::new(std::env::current_exe().expect("this test"))
            .env("GSK_RENDERER", "cairo")
            .status()
            .expect("run with the Cairo renderer");
        assert!(status.success(), "the tests with the Cairo renderer failed");
    }
}
