//! A whole-page container transform following a real `AdwNavigationView`, drawn by GTK's
//! Cairo renderer: the page it opens from (a list of libadwaita cards) is drawn whole
//! under the scrim in every frame, its blurred shadows from images of GSK's own drawing
//! of them (rendered once and kept), and the layer draws the same bytes as with every
//! shadow drawn by GSK, opening and closing (the box's own shadow, from references kept
//! from frame to frame once they are rendered, within a few steps). GTK runs on the main thread, so this test
//! has its own `main` (`harness = false`); it picks the Cairo renderer for its windows.
//! Without a display it is skipped; it fails on any GTK warning or critical.

use std::cell::Cell;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{glib, graphene};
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

/// How far `page` is slid from its resting place in `view`.
fn slide(page: &impl IsA<gtk::Widget>, view: &impl IsA<gtk::Widget>) -> f64 {
    page.as_ref().compute_point(view.as_ref(), &graphene::Point::zero()).map_or(0.0, |p| p.x() as f64)
}

/// What the layer draws now, drawn again (not GTK's node of the last frame), as bytes.
fn layer_bytes(layer: &TransitionLayer) -> Vec<u8> {
    let parent = layer.parent().expect("in a window");
    let window = layer.root().and_downcast::<gtk::Window>().expect("a window");
    layer.queue_draw();
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("something drawn");
    let bounds = layer.compute_bounds(&parent).expect("bounds");
    let renderer = window.renderer().expect("a renderer");
    assert!(renderer.is::<gtk::gsk::CairoRenderer>(), "drawn by the Cairo renderer");
    let texture = renderer.render_texture(node, Some(&bounds));
    let (width, height) = (texture.width() as usize, texture.height() as usize);
    let mut data = vec![0; width * height * 4];
    texture.download(&mut data, width * 4);
    data
}

/// A card as libadwaita draws one: a box with its blurred shadows.
fn card(text: &str) -> gtk::Widget {
    let b = gtk::Box::builder().css_classes(["card"]).height_request(56).build();
    b.append(&gtk::Label::builder().label(text).margin_start(12).build());
    b.upcast()
}

fn shadows_from_images_under_the_scrim() {
    // A list page of cards, the first one the element, and a page that is all one
    // element: the container transform takes the place of the slide.
    let row = SharedElement::new("mail");
    row.set_mode(SharedMode::Bounds);
    row.set_child(Some(card("Opens")));
    let list = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_top(12).margin_start(24).margin_end(24).build();
    list.append(&row);
    for k in 0..6 {
        list.append(&card(&format!("Card {k}")));
    }
    let root = adw::NavigationPage::builder().title("List").tag("list").child(&list).build();
    let page = SharedElement::new("mail");
    page.set_mode(SharedMode::Bounds);
    page.set_child(Some(gtk::Label::builder().label("A page").hexpand(true).vexpand(true).build()));
    let detail = adw::NavigationPage::builder().title("Page").tag("page").child(&page).build();
    let view = adw::NavigationView::new();
    view.add(&root);
    let layer = TransitionLayer::new();
    layer.set_child(Some(&view));
    layer.set_navigation_view(Some(&view));
    let window = gtk::Window::builder().child(&layer).default_width(640).default_height(560).build();
    window.present();
    wait_for("shown", || row.is_mapped() && row.width() > 0);
    frames(&layer, 2);
    let kept_frames = Cell::new(0);
    // libadwaita's slide is in the middle (15–85 % of the way) for about 100 ms, six
    // frames on time, and each frame looked at there draws the layer three times. On a
    // busy machine a late frame goes past the middle at once (2026-12-10, load 10: one
    // frame in the middle, or none), and libadwaita's spring can't be slowed down; nor
    // is there time between frames there to render the box shadow's references (they
    // are rendered once the flight is over, and kept). So the page is opened and closed
    // again until each way has had two frames in the middle in all, and two of those
    // drew the box's shadow from kept references; every frame in the middle of every
    // round is checked.
    let mut looked = [0; 2];
    let mut rounds = 0;
    while looked.iter().any(|&n| n < 2) || kept_frames.get() < 2 {
        assert!(rounds < 30, "in {rounds} rounds: frames in the middle looked at (opening, closing) {looked:?}, the box's shadow from kept references in {}", kept_frames.get());
        for opening in [true, false] {
            let way = Way { layer: &layer, view: &view, root: &root, detail: &detail, kept_frames: &kept_frames };
            looked[!opening as usize] += way.look(opening, rounds == 0 && opening);
        }
        rounds += 1;
    }
    println!("{rounds} round(s); frames in the middle looked at (opening, closing) {looked:?}, the box's shadow from kept references in {}", kept_frames.get());
    window.destroy();
}

/// What one opening or closing of the page needs.
struct Way<'a> {
    layer: &'a TransitionLayer,
    view: &'a adw::NavigationView,
    root: &'a adw::NavigationPage,
    detail: &'a adw::NavigationPage,
    kept_frames: &'a Cell<usize>,
}

impl Way<'_> {
    /// Opens (`opening`) or closes the page, checks every frame in the middle of the way
    /// and returns how many there were. The cards' shadows are rendered into images in
    /// the first opening (`first`) and kept from then on.
    fn look(&self, opening: bool, first: bool) -> usize {
        let (layer, view, detail) = (self.layer, self.view, self.detail);
        let both = || self.root.is_mapped() && detail.is_mapped();
        let width = view.width() as f64;
        let images = gtk_smth::__private::scaled_shadows().0;
        if opening {
            view.push(detail);
        } else {
            view.pop();
        }
        let mut looked = 0;
        let mut rendered = Vec::new();
        loop {
            frames(layer, 1);
            if !both() {
                break;
            }
            rendered.push(gtk_smth::__private::scaled_shadows().0 - images);
            let edge = slide(detail, view);
            if layer.shared_flights().is_empty() || edge < 0.15 * width || edge > 0.85 * width {
                continue;
            }
            // In the middle of the way: the same bytes with the shadows from images as
            // with GSK drawing every shadow (the box's own shadow blurred in its frame).
            // With the box's shadow from kept references (once they are rendered
            // between frames), within a few steps.
            let kept_before = gtk_smth::__private::kept_box_shadows().1;
            let kept = layer_bytes(layer);
            self.kept_frames.set(self.kept_frames.get() + (gtk_smth::__private::kept_box_shadows().1 > kept_before) as usize);
            gtk_smth::__private::set_kept_box_shadows(false);
            let ours = layer_bytes(layer);
            gtk_smth::__private::set_scaled_shadows(false);
            let gsks = layer_bytes(layer);
            gtk_smth::__private::set_scaled_shadows(true);
            gtk_smth::__private::set_kept_box_shadows(true);
            let differ = ours.iter().zip(&gsks).filter(|(a, b)| a != b).count();
            assert_eq!(differ, 0, "opening {opening}, the page at {edge:.0}: {differ} bytes differ");
            let worst = kept.iter().zip(&gsks).map(|(a, b)| a.abs_diff(*b)).max().unwrap_or(0);
            assert!(worst <= 8, "opening {opening}, the page at {edge:.0}: the box's shadow from kept references off by {worst}");
            looked += 1;
        }
        // The cards' two blurred shadows were rendered into images in one frame of the
        // first opening, never again (closing and in later rounds, they are kept).
        let frames_rendering = rendered.first().is_some_and(|&n| n > 0) as usize + rendered.windows(2).filter(|w| w[1] > w[0]).count();
        let all = rendered.last().copied().unwrap_or(0);
        assert!(frames_rendering <= 1, "opening {opening}: images rendered by frame {rendered:?}");
        assert_eq!(all, if first { 2 } else { 0 }, "opening {opening}, first {first}: the cards' shadows from images {rendered:?}");
        wait_for("landed", || layer.shared_flights().is_empty());
        frames(layer, 2);
        looked
    }
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    // SAFETY: no other thread runs yet.
    unsafe { std::env::set_var("GSK_RENDERER", "cairo") };
    if adw::init().is_err() {
        println!("no display: skipping the Cairo navigation view tests");
        return;
    }
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        println!("animations are off: skipping the Cairo navigation view tests");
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
    let tests: [(&str, fn()); 1] = [("shadows_from_images_under_the_scrim", shadows_from_images_under_the_scrim)];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
