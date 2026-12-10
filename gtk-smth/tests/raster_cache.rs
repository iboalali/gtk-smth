//! Moving children drawn from cached images with software rendering (GTK's Cairo
//! renderer): used while a child only moves, dropped as soon as its drawing changes (live
//! content stays live), the same picture as drawing it live, and gone once it settles.
//! And shared element flights drawn the cheaper way with software rendering: the same
//! pixels as drawing them the plain way; and the lighter scrim and shadow
//! (`SharedEffects::Light`) close to the full look.
//! GTK runs on the main thread, so this test has its own `main` (`harness = false`); it
//! picks the Cairo renderer for its windows. Without a display it is skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gsk, glib, prelude::*};
use gtk::gdk;
use gtk_smth::{AnimatedContainer, ChildLayout, SharedEffects, SharedElement, SharedMode, SharedPicture, TileLayout, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

fn wait_for(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        glib::MainContext::default().iteration(false);
        std::thread::sleep(Duration::from_millis(1));
        assert!(start.elapsed() < Duration::from_secs(5), "timed out waiting for {what}");
    }
}

/// Run until `widget`'s frame clock has drawn one more frame (without asking for one).
fn next_frame(widget: &impl IsA<gtk::Widget>) {
    let clock = widget.frame_clock().expect("realized");
    let start = clock.frame_counter();
    wait_for("a frame", || clock.frame_counter() > start);
}

fn animations() -> bool {
    gtk::Settings::default().unwrap().is_gtk_enable_animations()
}

struct Grid {
    window: gtk::Window,
    c: AnimatedContainer,
    areas: Vec<gtk::DrawingArea>,
    draws: Rc<Cell<u32>>,
}

/// A window with a 2-column grid of four striped cards (same size, so moving them
/// around only moves them), settled, drawn with the Cairo renderer.
fn grid() -> Option<Grid> {
    let c = AnimatedContainer::new();
    c.layout().downcast::<TileLayout>().expect("tiles").set_columns(2);
    let draws = Rc::new(Cell::new(0_u32));
    let areas: Vec<gtk::DrawingArea> = (0..4)
        .map(|k| {
            let area = gtk::DrawingArea::builder().content_width(120).content_height(90).build();
            let d = draws.clone();
            area.set_draw_func(move |_, cr, w, h| {
                d.set(d.get() + 1);
                cr.set_source_rgb(0.2 + 0.2 * k as f64, 0.4, 0.8);
                cr.rectangle(0.0, 0.0, w as f64, h as f64);
                let _ = cr.fill();
                cr.set_source_rgb(1.0, 1.0, 1.0);
                for x in (10..w).step_by(30) {
                    cr.rectangle(x as f64, 10.0, 12.0, h as f64 - 20.0);
                }
                let _ = cr.fill();
            });
            c.append(&area, ChildLayout::default());
            area
        })
        .collect();
    let window = gtk::Window::builder().child(&c).default_width(500).default_height(400).build();
    window.present();
    wait_for("settled", || c.is_mapped() && !c.is_animating());
    next_frame(&c);
    if !window.renderer().is_some_and(|r| r.is::<gsk::CairoRenderer>()) {
        println!("not drawn with the Cairo renderer: skipping");
        window.destroy();
        return None;
    }
    Some(Grid { window, c, areas, draws })
}

fn cached_while_moving() {
    let Some(g) = grid() else { return };
    let (_, renders) = g.c.raster_cache_counts();
    // Every card moves to another cell of the same size.
    g.c.move_to(&g.areas[0], 3);
    wait_for("drawn from an image", || g.c.is_drawn_from_cache(&g.areas[1]));
    let (hits, renders_now) = g.c.raster_cache_counts();
    assert!(renders_now > renders, "an image rendered");
    next_frame(&g.c);
    if g.c.is_animating() {
        assert!(g.c.raster_cache_counts().0 > hits, "and drawn again");
    }
    // The cards weren't drawn again for it.
    let draws = g.draws.get();
    wait_for("settled", || !g.c.is_animating());
    next_frame(&g.c);
    assert_eq!(g.draws.get(), draws, "nothing redrawn while moving");
    for area in &g.areas {
        assert!(!g.c.is_drawn_from_cache(area), "drawn live once settled");
    }
    g.window.destroy();
}

fn live_content_stays_live() {
    let Some(g) = grid() else { return };
    g.c.move_to(&g.areas[0], 3);
    wait_for("drawn from an image", || g.c.is_drawn_from_cache(&g.areas[1]));
    for _ in 0..3 {
        if !g.c.is_animating() {
            break;
        }
        let draws = g.draws.get();
        g.areas[1].queue_draw();
        next_frame(&g.c);
        assert!(g.draws.get() > draws, "the changed card is drawn again");
        if g.c.is_animating() {
            assert!(!g.c.is_drawn_from_cache(&g.areas[1]), "and shown live, not from the old image");
        }
    }
    wait_for("settled", || !g.c.is_animating());
    g.window.destroy();
}

/// The container drawn now, as pixels (premultiplied BGRA rows).
fn render(g: &Grid) -> (Vec<u8>, usize) {
    g.c.queue_draw();
    let snapshot = gtk::Snapshot::new();
    g.window.snapshot_child(&g.c, &snapshot);
    let node = snapshot.to_node().expect("drawn");
    let bounds = gtk::graphene::Rect::new(0.0, 0.0, g.c.width() as f32, g.c.height() as f32);
    let texture = g.window.renderer().expect("renderer").render_texture(node, Some(&bounds));
    let stride = texture.width() as usize * 4;
    let mut data = vec![0; stride * texture.height() as usize];
    texture.download(&mut data, stride);
    (data, stride)
}

/// How many pixels of `a` aren't in `b` within a pixel: outside the range of the nine
/// pixels of `b` around the same place (by more than `slack` in any channel). A drawing
/// moved by less than a pixel passes; one that is missing, different or further off
/// doesn't.
fn strangers(a: &[u8], b: &[u8], stride: usize, slack: u8) -> usize {
    let (width, height) = (stride / 4, a.len() / stride);
    let mut n = 0;
    for y in 0..height {
        for x in 0..width {
            let p = &a[y * stride + x * 4..][..4];
            let (mut low, mut high) = ([255_u8; 4], [0_u8; 4]);
            for ny in y.saturating_sub(1)..=(y + 1).min(height - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(width - 1) {
                    let q = &b[ny * stride + nx * 4..][..4];
                    for c in 0..4 {
                        low[c] = low[c].min(q[c]);
                        high[c] = high[c].max(q[c]);
                    }
                }
            }
            n += (0..4).any(|c| p[c] < low[c].saturating_sub(slack) || p[c] > high[c].saturating_add(slack)) as usize;
        }
    }
    n
}

fn same_as_live() {
    let Some(g) = grid() else { return };
    g.c.move_to(&g.areas[0], 3);
    wait_for("drawn from an image", || g.c.is_drawn_from_cache(&g.areas[1]));
    // Both drawings of the same moment: no frame in between.
    let (cached, stride) = render(&g);
    gtk_smth::__private::set_raster_cache(false);
    let (live, _) = render(&g);
    gtk_smth::__private::set_raster_cache(true);
    assert_eq!(cached.len(), live.len());
    let pixels = cached.len() / 4;
    let drawn = cached.chunks(4).filter(|p| p[3] > 0).count();
    assert!(drawn * 3 > pixels, "the cards are in the picture: {drawn} of {pixels} pixels");
    // The image sits on whole pixels, the live drawing where the animation is, up to
    // half a pixel away. How many pixels that changes depends on where the cards are
    // in this frame (at half a pixel every edge of every stripe is another colour), so
    // the pixels aren't counted: each one of the image has to be in the live drawing
    // within a pixel.
    let stale = strangers(&cached, &live, stride, 8);
    assert_eq!(stale, 0, "{stale} of {pixels} pixels of the image aren't in the live drawing");
    // The other way round the edges may differ: between two cards that pass each other
    // less than a pixel apart the live drawing leaves a row open that the images, on
    // whole pixels, close. Nothing but edges.
    let missing = strangers(&live, &cached, stride, 8);
    let edges: usize = g.areas.iter().map(|a| 2 * (a.width() + a.height()) as usize).sum();
    assert!(missing <= edges, "{missing} of {pixels} pixels of the live drawing aren't in the image ({edges} are edges)");
    // (The comparison does tell a picture that is three pixels off.)
    let mut moved = live.clone();
    moved.copy_within(0..live.len() - 12, 12);
    let off = strangers(&moved, &live, stride, 8);
    assert!(off > edges / 2, "a picture three pixels off is told apart: {off} pixels");
    wait_for("settled", || !g.c.is_animating());
    g.window.destroy();
}

fn off_switch() {
    let Some(g) = grid() else { return };
    gtk_smth::__private::set_raster_cache(false);
    let counts = g.c.raster_cache_counts();
    g.c.move_to(&g.areas[0], 3);
    wait_for("moving", || g.c.is_animating());
    wait_for("settled", || !g.c.is_animating());
    assert_eq!(g.c.raster_cache_counts(), counts, "no images with the cache off");
    gtk_smth::__private::set_raster_cache(true);
    g.window.destroy();
}

/// Stripes and a line of text, `width` by `height` (or as large as it is given).
fn striped(width: i32, height: i32, k: f64) -> gtk::Overlay {
    let area = gtk::DrawingArea::builder().content_width(width).content_height(height).hexpand(true).vexpand(true).build();
    area.set_draw_func(move |_, cr, w, h| {
        cr.set_source_rgb(0.2 + 0.3 * k, 0.4, 0.8 - 0.3 * k);
        cr.rectangle(0.0, 0.0, w as f64, h as f64);
        let _ = cr.fill();
        cr.set_source_rgb(1.0, 1.0, 1.0);
        for x in (6..w).step_by(17) {
            cr.rectangle(x as f64, 4.0, 5.0, h as f64 - 8.0);
        }
        let _ = cr.fill();
    });
    let overlay = gtk::Overlay::new();
    overlay.set_child(Some(&area));
    let label = gtk::Label::new(Some("Words on the way"));
    label.set_halign(gtk::Align::Start);
    label.set_valign(gtk::Align::Start);
    label.set_margin_start(8);
    overlay.add_overlay(&label);
    overlay
}

/// The layer drawn now, as pixels (premultiplied BGRA rows).
fn render_layer(window: &gtk::Window, layer: &TransitionLayer) -> (Vec<u8>, usize) {
    layer.queue_draw();
    let snapshot = gtk::Snapshot::new();
    window.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("drawn");
    let bounds = gtk::graphene::Rect::new(0.0, 0.0, layer.width() as f32, layer.height() as f32);
    let texture = window.renderer().expect("renderer").render_texture(node, Some(&bounds));
    let stride = texture.width() as usize * 4;
    let mut data = vec![0; stride * texture.height() as usize];
    texture.download(&mut data, stride);
    (data, stride)
}

/// How many parts the layer's scrim is drawn in now (translucent black colour nodes).
fn scrim_parts(window: &gtk::Window, layer: &TransitionLayer) -> usize {
    layer.queue_draw();
    let snapshot = gtk::Snapshot::new();
    window.snapshot_child(layer, &snapshot);
    fn count(node: &gsk::RenderNode) -> usize {
        if let Some(c) = node.downcast_ref::<gsk::ColorNode>() {
            let rgba = c.color();
            return (rgba.red() == 0.0 && rgba.alpha() > 0.0 && rgba.alpha() < 1.0) as usize;
        }
        let children: Vec<gsk::RenderNode> = if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
            (0..c.n_children()).map(|i| c.child(i)).collect()
        } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
            vec![c.child()]
        } else if let Some(c) = node.downcast_ref::<gsk::TransformNode>() {
            vec![c.child()]
        } else if let Some(c) = node.downcast_ref::<gsk::DebugNode>() {
            vec![c.child()]
        } else {
            Vec::new()
        };
        children.iter().map(count).sum()
    }
    count(&snapshot.to_node().expect("drawn"))
}

/// A row that opens into a page (a container transform, with its shadow and pictures):
/// at every point of the way, what the layer draws the cheaper way is what it draws the
/// plain way, within a pixel (content drawn at its size sits on whole pixels); with the
/// box's shadow from references kept from frame to frame (once they are rendered),
/// within 8 steps of that.
fn flights_same_as_plain() {
    for picture in [SharedPicture::Auto, SharedPicture::Always] {
        // (With an opaque colour of its own the box covers the scrim: it isn't drawn
        // under it.)
        for color in [None, Some(gdk::RGBA::new(0.95, 0.94, 0.92, 1.0))] {
            flights_same_as_plain_with(picture, color);
        }
    }
}

/// A layer with a row that opens into a page (a container transform with `color`), in
/// a window drawn with the Cairo renderer; `None` with another renderer.
fn row_and_page(picture: SharedPicture, color: Option<gdk::RGBA>) -> Option<(gtk::Window, TransitionLayer, gtk::Stack)> {
    let layer = TransitionLayer::new();
    let stack = gtk::Stack::builder().transition_type(gtk::StackTransitionType::None).hexpand(true).vexpand(true).build();
    let row = SharedElement::new("row");
    row.set_mode(SharedMode::Bounds);
    row.set_radius(10.0);
    row.set_picture(picture);
    row.set_container_color(color);
    row.set_child(Some(&striped(300, 50, 0.0).upcast::<gtk::Widget>()));
    row.set_halign(gtk::Align::Start);
    row.set_valign(gtk::Align::Start);
    row.set_margin_start(40);
    row.set_margin_top(200);
    let list = gtk::Box::new(gtk::Orientation::Vertical, 0);
    list.append(&row);
    stack.add_named(&list, Some("list"));
    let page = SharedElement::new("row");
    page.set_mode(SharedMode::Bounds);
    page.set_picture(picture);
    page.set_container_color(color);
    page.set_child(Some(&striped(200, 200, 1.0).upcast::<gtk::Widget>()));
    stack.add_named(&page, Some("page"));
    layer.set_child(Some(&stack));
    let window = gtk::Window::builder().child(&layer).default_width(600).default_height(500).build();
    window.present();
    wait_for("shown", || row.is_mapped() && row.width() > 0);
    next_frame(&layer);
    if !window.renderer().is_some_and(|r| r.is::<gsk::CairoRenderer>()) {
        println!("not drawn with the Cairo renderer: skipping");
        window.destroy();
        return None;
    }
    Some((window, layer, stack))
}

fn flights_same_as_plain_with(picture: SharedPicture, color: Option<gdk::RGBA>) {
    let Some((window, layer, stack)) = row_and_page(picture, color) else { return };
    let mut kept_drawn = 0;
    let t = layer.begin_transition();
    t.seek(0.0);
    stack.set_visible_child_name("page");
    next_frame(&layer);
    next_frame(&layer);
    for progress in [0.0, 0.05, 0.2, 0.4, 0.6, 0.8, 0.95, 0.999] {
        t.seek(progress);
        next_frame(&layer);
        next_frame(&layer);
        assert_eq!(layer.shared_flights().len(), 1, "flying at {progress}");
        // (The box's shadow from kept references once they are rendered between frames:
        // within a few steps; blurred again in its frame, the same bytes.)
        let kept_before = gtk_smth::__private::kept_box_shadows().1;
        let (kept, stride) = render_layer(&window, &layer);
        kept_drawn += (gtk_smth::__private::kept_box_shadows().1 > kept_before) as usize;
        gtk_smth::__private::set_kept_box_shadows(false);
        let (cheaper, _) = render_layer(&window, &layer);
        gtk_smth::__private::set_software_flights(false);
        let (plain, _) = render_layer(&window, &layer);
        gtk_smth::__private::set_software_flights(true);
        gtk_smth::__private::set_kept_box_shadows(true);
        let pixels = plain.len() / 4;
        let worst = kept.iter().zip(&cheaper).map(|(x, y)| x.abs_diff(*y)).max().unwrap_or(0);
        assert!(worst <= 8, "at {progress} ({picture:?}, {color:?}): the shadow from kept references off by {worst}");
        let raw = cheaper.chunks(4).zip(plain.chunks(4)).filter(|(x, y)| x != y).count();
        let (stale, missing) = (strangers(&cheaper, &plain, stride, 8), strangers(&plain, &cheaper, stride, 8));
        // (`Auto` flies from a picture when it has taken one by then: taken while
        // nothing moved, whenever the frames allowed. That case is `Always`'s.)
        let as_picture = layer.shared_flights()[0].as_picture;
        if picture == SharedPicture::Auto && !as_picture && progress < 0.99 {
            // Content scaled on the way and drawn live is drawn the same either way, and
            // the shadow is the same to the byte.
            assert_eq!(raw, 0, "at {progress} ({color:?}): {raw} of {pixels} pixels differ");
        }
        // Content drawn at its size sits on whole pixels: within a pixel. A picture
        // drawn smaller than 0.75 comes from its smaller copy (a filter close to
        // Cairo's, not the same one): on fine stripes a few pixels differ, never by much.
        let few = pixels / 400;
        assert!(stale <= few && missing <= few, "at {progress} ({picture:?}): {stale} and {missing} of {pixels} pixels not within a pixel");
        // (At its size, content on whole pixels and the box's edge where the flight is
        // may meet a pixel apart: there, a pixel of either may be the other's.)
        let far = strangers(&plain, &cheaper, stride, 48) + strangers(&cheaper, &plain, stride, 48);
        let edge = if progress > 0.99 { few } else { 0 };
        assert!(far <= edge, "at {progress} ({picture:?}): {far} pixels far off");
        if progress == 0.2 && picture == SharedPicture::Always {
            assert!(raw > 0, "the cheaper way is taken");
        }
        // (The scrim with a hole where an opaque box is: in four parts around it.)
        if color.is_some() && progress == 0.5 {
            assert_eq!(scrim_parts(&window, &layer), 4, "the scrim around the box");
        } else if color.is_none() && progress == 0.5 {
            assert_eq!(scrim_parts(&window, &layer), 1, "the scrim over everything");
        }
    }
    // (Asked for in the first frames with a shadow, rendered between frames.)
    assert!(kept_drawn >= 3, "({picture:?}, {color:?}) the box's shadow from kept references in {kept_drawn} frames");
    t.finish(true, 0.0);
    wait_for("landed", || layer.shared_flights().is_empty());
    window.destroy();
}

/// The lighter scrim and shadow (`SharedEffects::Light`): at every point of the way
/// within a pixel and two steps of the full look but for one pixel in 2000, and
/// within 16 steps everywhere, whatever the picture policy and with or without a colour
/// of the box's own; and not the same drawing (the shadow is on whole pixels, the box
/// between them).
fn light_effects_close_to_full() {
    for picture in [SharedPicture::Auto, SharedPicture::Always] {
        for color in [None, Some(gdk::RGBA::new(0.95, 0.94, 0.92, 1.0))] {
            light_effects_close_to_full_with(picture, color);
        }
    }
}

fn light_effects_close_to_full_with(picture: SharedPicture, color: Option<gdk::RGBA>) {
    let Some((window, layer, stack)) = row_and_page(picture, color) else { return };
    assert_eq!(layer.software_effects(), SharedEffects::Full, "the full look by default");
    let t = layer.begin_transition();
    t.seek(0.0);
    stack.set_visible_child_name("page");
    next_frame(&layer);
    next_frame(&layer);
    let mut differed = 0;
    for progress in [0.0, 0.05, 0.13, 0.2, 0.37, 0.5, 0.71, 0.8, 0.95, 0.999] {
        t.seek(progress);
        next_frame(&layer);
        next_frame(&layer);
        assert_eq!(layer.shared_flights().len(), 1, "flying at {progress}");
        let (full, stride) = render_layer(&window, &layer);
        layer.set_software_effects(SharedEffects::Light);
        let (light, _) = render_layer(&window, &layer);
        layer.set_software_effects(SharedEffects::Full);
        let pixels = full.len() / 4;
        let raw = light.chunks(4).zip(full.chunks(4)).filter(|(x, y)| x != y).count();
        differed += (raw > 0) as usize;
        // (Under the box's corners the radius on quarter pixels shows: a few pixels are
        // off by more than two steps, none by more than 16.)
        let (stale, missing) = (strangers(&light, &full, stride, 2), strangers(&full, &light, stride, 2));
        assert!(stale + missing <= pixels / 2000, "at {progress} ({picture:?}, {color:?}): {stale} and {missing} of {pixels} pixels not within a pixel and two steps ({raw} differ)");
        let (stale, missing) = (strangers(&light, &full, stride, 16), strangers(&full, &light, stride, 16));
        assert!(stale == 0 && missing == 0, "at {progress} ({picture:?}, {color:?}): {stale} and {missing} of {pixels} pixels not within a pixel and 16 steps");
    }
    assert!(differed > 0, "the lighter way is taken");
    t.finish(true, 0.0);
    wait_for("landed", || layer.shared_flights().is_empty());
    window.destroy();
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    if gtk::init().is_err() {
        println!("no display: skipping the image cache tests");
        return;
    }
    if !animations() {
        println!("animations are off: skipping the image cache tests");
        return;
    }
    glib::log_set_writer_func(|level, fields| {
        if matches!(level, glib::LogLevel::Warning | glib::LogLevel::Critical) {
            let field = |key: &str| fields.iter().find(|f| f.key() == key).and_then(|f| f.value_str()).unwrap_or_default().to_string();
            LOGGED.lock().unwrap().push(format!("{}: {}", field("GLIB_DOMAIN"), field("MESSAGE")));
        }
        glib::log_writer_default(level, fields)
    });
    let tests: [(&str, fn()); 6] = [
        ("cached_while_moving", cached_while_moving),
        ("live_content_stays_live", live_content_stays_live),
        ("same_as_live", same_as_live),
        ("off_switch", off_switch),
        ("flights_same_as_plain", flights_same_as_plain),
        ("light_effects_close_to_full", light_effects_close_to_full),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
