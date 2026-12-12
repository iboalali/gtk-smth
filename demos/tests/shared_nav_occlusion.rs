//! A whole-page container transform following a real `AdwNavigationView`: the page under
//! its scrim is drawn without what the box covers whole with opaque pixels (its opaque
//! colour, or an end's opaque content at full opacity), and in every frame of opening
//! and closing the layer draws the same bytes as with the whole page drawn. Both ways
//! of covering, left to right and right to left, with the window's GPU renderer and with
//! Cairo (the test runs itself again with `GSK_RENDERER=cairo`), and at scale 2 where
//! the headless shell's monitor can be set to it (a monitor of 2560 × 1600:
//! `demos/scripts/headless.sh -s 2560x1600`; only the test session's own shell is asked,
//! never a desktop's). GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped; it fails on any GTK warning or
//! critical.

use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gdk, gio, glib};
use gtk_smth::{SharedElement, SharedMode, TransitionLayer};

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

fn cairo() -> bool {
    std::env::var("GSK_RENDERER").is_ok_and(|v| v == "cairo")
}

/// What the layer draws now, drawn again (not GTK's node of the last frame), rendered by
/// the window's renderer, as bytes.
fn layer_bytes(layer: &TransitionLayer) -> Vec<u8> {
    let parent = layer.parent().expect("in a window");
    let window = layer.root().and_downcast::<gtk::Window>().expect("a window");
    layer.queue_draw();
    let snapshot = gtk::Snapshot::new();
    let scale = window.surface().map_or(1.0, |s| s.scale()) as f32;
    snapshot.scale(scale, scale);
    parent.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("something drawn");
    let bounds = layer.compute_bounds(&parent).expect("bounds");
    let renderer = window.renderer().expect("a renderer");
    assert_eq!(renderer.is::<gtk::gsk::CairoRenderer>(), cairo(), "the renderer asked for");
    let texture = renderer.render_texture(node, Some(&bounds.scale(scale, scale)));
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0; width * height * 4];
    texture.download(&mut data, width * 4);
    data
}

/// A card as libadwaita draws one: a rounded box with its blurred shadows.
fn card(text: &str) -> gtk::Widget {
    let b = gtk::Box::builder().css_classes(["card"]).height_request(56).build();
    b.append(&gtk::Label::builder().label(text).margin_start(12).build());
    b.upcast()
}

/// A picture of noise: a texture node, drawn scaled.
fn noise(w: i32, h: i32) -> gdk::Texture {
    let mut bytes = Vec::with_capacity((w * h * 4) as usize);
    let mut x: u32 = 12345;
    for _ in 0..w * h {
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        bytes.extend_from_slice(&[x as u8, (x >> 8) as u8, (x >> 16) as u8, 255]);
    }
    gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_owned(bytes), (w * 4) as usize).upcast()
}

/// How the box covers the page under it.
#[derive(Clone, Copy, Debug)]
enum Covers {
    /// Its own opaque colour (the element's `container-color`), the page's content
    /// without a background.
    Colour,
    /// No colour; the page it opens into has an opaque background.
    Content,
    /// The same, the two ends fading one after the other (`FadeMode::Through`): in the
    /// middle neither covers the box.
    Through,
    /// Its own colour, with the lighter scrim and shadow of software rendering
    /// (`SharedEffects::Light`).
    Light,
    /// Its own colour and a page with an opaque background: with Cairo, the box's
    /// colour (and the lower end) is drawn only around where the page covers it.
    Both,
}

struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    view: adw::NavigationView,
    root: adw::NavigationPage,
    detail: adw::NavigationPage,
}

fn scene(covers: Covers) -> Scene {
    // A list page: the element a card, more cards (blurred shadows), a picture drawn
    // scaled, a framed Cairo drawing and text; the detail page all one element.
    let row = SharedElement::new("occl");
    row.set_mode(SharedMode::Bounds);
    row.set_child(Some(card("Opens")));
    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(12).margin_start(24).margin_end(24).build();
    list.append(&row);
    for k in 0..3 {
        list.append(&card(&format!("Card {k}")));
    }
    let picture = gtk::Picture::for_paintable(&noise(97, 61));
    picture.set_content_fit(gtk::ContentFit::Fill);
    picture.set_size_request(301, 77);
    list.append(&picture);
    let area = gtk::DrawingArea::builder().height_request(90).css_classes(["frame"]).build();
    area.set_draw_func(|_, cr, w, h| {
        cr.set_source_rgb(0.2, 0.5, 0.8);
        cr.arc(w as f64 * 0.3, h as f64 * 0.5, h as f64 * 0.37, 0.0, 6.3);
        let _ = cr.fill();
        cr.set_source_rgb(0.9, 0.3, 0.1);
        cr.set_line_width(2.5);
        cr.move_to(0.0, 0.0);
        cr.line_to(w as f64, h as f64 * 0.83);
        let _ = cr.stroke();
    });
    list.append(&area);
    list.append(&gtk::Label::builder().label("Some text under the scrim, long enough to go across.").wrap(true).build());
    let root = adw::NavigationPage::builder().title("List").tag("list").child(&list).build();
    let page = SharedElement::new("occl");
    page.set_mode(SharedMode::Bounds);
    let content = gtk::Box::builder().orientation(gtk::Orientation::Vertical).hexpand(true).vexpand(true).build();
    content.append(&gtk::Label::builder().label("A page").vexpand(true).build());
    match covers {
        Covers::Colour | Covers::Light => page.set_container_color(Some(&gdk::RGBA::new(0.98, 0.98, 0.97, 1.0))),
        Covers::Content => content.add_css_class("view"),
        Covers::Both => {
            page.set_container_color(Some(&gdk::RGBA::new(0.98, 0.98, 0.97, 1.0)));
            content.add_css_class("view");
        }
        Covers::Through => {
            content.add_css_class("view");
            page.set_fade_mode(gtk_smth::FadeMode::Through);
        }
    }
    page.set_child(Some(content.upcast_ref::<gtk::Widget>()));
    let detail = adw::NavigationPage::builder().title("Page").tag("page").child(&page).build();
    let view = adw::NavigationView::new();
    view.add(&root);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&view));
    layer.set_navigation_view(Some(&view));
    if matches!(covers, Covers::Light) {
        layer.set_software_effects(gtk_smth::SharedEffects::Light);
    }
    let window = gtk::Window::builder().child(&layer).default_width(641).default_height(563).build();
    window.present();
    wait_for("shown", || row.is_mapped() && row.width() > 0);
    frames(&layer, 2);
    Scene { window, layer, view, root, detail }
}

/// Opens and closes the page; in every frame of the way the layer's drawing is the same
/// bytes with the covered part of the page left out as with all of it. Returns the frames
/// compared and those of them with something left out.
fn both_ways(covers: Covers) -> (usize, usize) {
    let s = scene(covers);
    let scale = s.window.surface().map_or(0.0, |s| s.scale());
    let want = if std::env::var("SMTH_OCCLUSION_TEST_SCALE").is_ok_and(|v| v == "2") { 2.0 } else { 1.0 };
    assert_eq!(scale, want, "the window's scale");
    let (mut compared, mut left_out) = (0, 0);
    for opening in [true, false, true, false] {
        if opening {
            s.view.push(&s.detail);
        } else {
            s.view.pop();
        }
        loop {
            frames(&s.layer, 1);
            if !(s.root.is_mapped() && s.detail.is_mapped()) {
                break;
            }
            if s.layer.shared_flights().is_empty() {
                continue;
            }
            let before = gtk_smth::__private::occlusion_counts().0;
            let on = layer_bytes(&s.layer);
            let left = gtk_smth::__private::occlusion_counts().0 > before;
            gtk_smth::__private::set_occlusion(false);
            let off = layer_bytes(&s.layer);
            gtk_smth::__private::set_occlusion(true);
            assert_eq!(on.len(), off.len());
            let differ = on.iter().zip(&off).filter(|(a, b)| a != b).count();
            let worst = on.iter().zip(&off).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            assert_eq!(differ, 0, "{covers:?}, opening {opening}: {differ} bytes differ (worst {worst}) with what the box covers left out");
            compared += 1;
            left_out += left as usize;
        }
        wait_for("landed", || s.layer.shared_flights().is_empty());
        frames(&s.layer, 2);
    }
    s.window.destroy();
    (compared, left_out)
}

fn same_bytes() {
    for rtl in [false, true] {
        gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
        let cases: &[Covers] = if rtl { &[Covers::Colour, Covers::Content, Covers::Both] } else { &[Covers::Colour, Covers::Content, Covers::Through, Covers::Light, Covers::Both] };
        for &covers in cases {
            let boxes = gtk_smth::__private::occlusion_box_counts();
            let (compared, left_out) = both_ways(covers);
            let boxes = gtk_smth::__private::occlusion_box_counts() - boxes;
            if matches!(covers, Covers::Both) {
                // (Only with Cairo: a GPU's filtering of a picture isn't quite opaque.)
                if cairo() {
                    assert!(boxes >= 2, "{covers:?}: the box's colour left out under the page in only {boxes} frames");
                } else {
                    assert_eq!(boxes, 0, "{covers:?}: the box's colour left out with the GPU renderer");
                }
            }
            println!("{covers:?}, right to left {rtl}: {compared} frames the same bytes, {left_out} of them with nodes left out, {boxes} with some of the box's own colour or lower end");
            assert!(compared >= 8, "{covers:?}: only {compared} frames compared");
            match (covers, cairo()) {
                // (A GPU's filtering of a picture isn't quite opaque: only the box's own
                // colour hides the page there.)
                (Covers::Content | Covers::Through, false) => assert_eq!(left_out, 0, "{covers:?}: nodes left out under a picture with the GPU renderer"),
                // (How many frames come near the open end depends on the machine's load.)
                _ => assert!(left_out >= 2, "{covers:?}: nodes left out in only {left_out} of {compared} frames"),
            }
        }
    }
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// Off: nothing is left out.
fn off_switch() {
    gtk_smth::__private::set_occlusion(false);
    let s = scene(Covers::Colour);
    let before = gtk_smth::__private::occlusion_counts();
    s.view.push(&s.detail);
    wait_for("landed", || s.view.visible_page().as_ref() == Some(&s.detail) && s.layer.shared_flights().is_empty());
    frames(&s.layer, 2);
    assert_eq!(gtk_smth::__private::occlusion_counts(), before, "nothing left out while switched off");
    gtk_smth::__private::set_occlusion(true);
    s.window.destroy();
}

/// Sets the test session's own monitor to `scale` (a temporary configuration of the
/// headless shell; never outside a test session). `false` when it can't be.
fn monitor_scale(scale: f64) -> bool {
    if std::env::var_os("SMTH_TEST_SESSION").is_none() {
        return false;
    }
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return false };
    let call = |method: &str, args: Option<&glib::Variant>| {
        bus.call_sync(Some("org.gnome.Mutter.DisplayConfig"), "/org/gnome/Mutter/DisplayConfig", "org.gnome.Mutter.DisplayConfig", method, args, None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE)
    };
    let Ok(state) = call("GetCurrentState", None) else { return false };
    let serial = state.child_value(0).get::<u32>().unwrap_or(0);
    let monitors = state.child_value(1);
    if monitors.n_children() != 1 {
        return false;
    }
    let monitor = monitors.child_value(0);
    let connector = monitor.child_value(0).child_value(0).get::<String>().unwrap_or_default();
    let modes = monitor.child_value(1);
    let Some(mode) = (0..modes.n_children()).map(|k| modes.child_value(k)).find(|m| {
        let current = glib::VariantDict::new(Some(&m.child_value(6))).lookup::<bool>("is-current").ok().flatten().unwrap_or(false);
        let scales = m.child_value(5);
        current && (0..scales.n_children()).any(|k| scales.child_value(k).get::<f64>().is_some_and(|s| (s - scale).abs() < 1e-6))
    }) else {
        return false;
    };
    let mode_id = mode.child_value(0).get::<String>().unwrap_or_default();
    let props = glib::VariantDict::new(None).end();
    let config = glib::Variant::tuple_from_iter([
        serial.to_variant(),
        1u32.to_variant(),
        glib::Variant::array_from_iter_with_type(
            glib::VariantTy::new("(iiduba(ssa{sv}))").unwrap(),
            [glib::Variant::tuple_from_iter([
                0i32.to_variant(),
                0i32.to_variant(),
                scale.to_variant(),
                0u32.to_variant(),
                true.to_variant(),
                glib::Variant::array_from_iter_with_type(glib::VariantTy::new("(ssa{sv})").unwrap(), [glib::Variant::tuple_from_iter([connector.to_variant(), mode_id.to_variant(), props.clone()])]),
            ])],
        ),
        props,
    ]);
    call("ApplyMonitorsConfig", Some(&config)).is_ok()
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if adw::init().is_err() {
        println!("no display: skipping the occlusion tests");
        return;
    }
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        println!("animations are off: skipping the occlusion tests");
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
    let renderer = if cairo() { "cairo" } else { "default" };
    let scaled = std::env::var("SMTH_OCCLUSION_TEST_SCALE").is_ok_and(|v| v == "2");
    let tests: [(&str, fn()); 2] = [("same_bytes", same_bytes), ("off_switch", off_switch)];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name} ({renderer}): GTK complained: {complaints:?}");
        println!("test {name} ({renderer} renderer{}) ... ok", if scaled { ", scale 2" } else { "" });
    }
    // Once more with the Cairo renderer (it is picked once per process), then both at
    // scale 2 where the test session's monitor can be set to it.
    let again = |env: &[(&str, &str)]| {
        let mut command = std::process::Command::new(std::env::current_exe().expect("this test"));
        for (k, v) in env {
            command.env(k, v);
        }
        let status = command.status().expect("run again");
        assert!(status.success(), "the tests with {env:?} failed");
    };
    if !cairo() {
        again(&[("GSK_RENDERER", "cairo")]);
        if !scaled {
            if monitor_scale(2.0) {
                // (That run runs itself again with Cairo.)
                again(&[("SMTH_OCCLUSION_TEST_SCALE", "2")]);
                assert!(monitor_scale(1.0), "the test session's monitor back at scale 1");
            } else {
                println!("the monitor can't be set to scale 2 here: tested at scale 1 only");
            }
        }
    }
}
