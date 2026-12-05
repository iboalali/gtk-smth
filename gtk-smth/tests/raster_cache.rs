//! Moving children drawn from cached images with software rendering (GTK's Cairo
//! renderer): used while a child only moves, dropped as soon as its drawing changes (live
//! content stays live), the same picture as drawing it live, and gone once it settles.
//! GTK runs on the main thread, so this test has its own `main` (`harness = false`); it
//! picks the Cairo renderer for its windows. Without a display it is skipped.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gsk, glib, prelude::*};
use gtk_smth::{AnimatedContainer, ChildLayout, TileLayout};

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
    let tests: [(&str, fn()); 4] = [
        ("cached_while_moving", cached_while_moving),
        ("live_content_stays_live", live_content_stays_live),
        ("same_as_live", same_as_live),
        ("off_switch", off_switch),
    ];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
