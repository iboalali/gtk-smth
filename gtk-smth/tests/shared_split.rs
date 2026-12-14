//! Shared element transitions between a list and a detail pane beside it, as an app
//! with a `GtkPaned` builds them: each row of an `AnimatedContainer` is a container
//! transform (`Bounds`) keyed `row:<id>`, the pane is one unkeyed `Bounds` element that
//! takes the key of the item it shows, and inside both ends are `Element`-mode parts
//! (`key:<id>`, `title:<id>`, `status:<id>`). A click begins a transition for the keys
//! of the old and the new item, rekeys the pane and builds it again for the new item.
//!
//! Checked: the parts are drawn above the container transforms they are inside (on the
//! pixels and in the order of the render nodes), cut off by their box, and unrelated
//! flights keep their order; the pane is the source of its old key and the target of its
//! new one in the same transition, with nothing held back; text that wraps differently
//! at its two ends flown as a container transform of its own (each look at a legible
//! scale); the empty pane (shown while nothing is open) drawn under the box that opens
//! from it and the one that closes to it; a row with `leave-gap` drawn as an empty gap of
//! its size while its item is open in the pane, and again when the pane has closed into
//! it, switching items too, the other rows the same bytes as without it. GTK runs on the
//! main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped.

use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use gtk::{gdk, glib, gsk, prelude::*};
use gtk_smth::timed::{Easing, TimedParams};
use gtk_smth::{AnimatedContainer, ChildLayout, ContainerTransform, FadeMode, FitMode, ProgressRange, ProgressRanges, Rect, SharedElement, SharedKey, SharedMode, SharedPicture, SharedTransition, TransitionLayer};

static LOGGED: Mutex<Vec<String>> = Mutex::new(Vec::new());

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

const GREY: (f64, f64, f64) = (0.5, 0.5, 0.5);
const PALE: (f64, f64, f64) = (0.85, 0.85, 0.85);
/// The pane's background for even items: the old pane's look is told from the new one's.
const SAND: (f64, f64, f64) = (0.9, 0.8, 0.5);

fn is_pale(p: [u8; 4]) -> bool {
    p.iter().take(3).all(|&c| (205..=230).contains(&c))
}

fn is_sand(p: [u8; 4]) -> bool {
    (215..=240).contains(&p[2]) && (190..=215).contains(&p[1]) && (115..=140).contains(&p[0])
}
const GREEN: (f64, f64, f64) = (0.1, 0.9, 0.1);
const RED: (f64, f64, f64) = (0.9, 0.1, 0.1);

fn is_green(p: [u8; 4]) -> bool {
    p[1] > 180 && p[0] < 80 && p[2] < 80
}

fn is_red(p: [u8; 4]) -> bool {
    p[2] > 180 && p[1] < 80 && p[0] < 80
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
        let node = snapshot.to_node().expect("drawn");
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

    /// How many pixels in `r` (shrunk by 2 for the blended edges) `is` picks, and how
    /// many there are.
    fn count_in(&self, r: Rect, is: impl Fn([u8; 4]) -> bool) -> (usize, usize) {
        let (x0, y0) = ((r.x + 2.0).max(0.0) as usize, (r.y + 2.0).max(0.0) as usize);
        let (x1, y1) = (((r.x + r.w - 2.0) as usize).min(self.width), ((r.y + r.h - 2.0) as usize).min(self.height));
        let mut n = (0, 0);
        for y in y0..y1 {
            for x in x0..x1 {
                n.1 += 1;
                if is(self.pixel(x, y)) {
                    n.0 += 1;
                }
            }
        }
        n
    }
}

/// A render node the layer draws, with how much it is scaled up and down there (the
/// transforms above it).
struct Node {
    node: gsk::RenderNode,
    scale: f64,
}

/// The render nodes the layer draws now, in drawing order, through the nodes that only
/// group, place, scale, fade or clip.
fn drawn_nodes(layer: &TransitionLayer) -> Vec<Node> {
    let parent = layer.parent().expect("in a window");
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("drawn");
    fn flat(node: &gsk::RenderNode, scale: f64, out: &mut Vec<Node>) {
        if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
            for i in 0..c.n_children() {
                flat(&c.child(i), scale, out);
            }
        } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
            flat(&c.child(), scale, out);
        } else if let Some(c) = node.downcast_ref::<gsk::RoundedClipNode>() {
            flat(&c.child(), scale, out);
        } else if let Some(t) = node.downcast_ref::<gsk::TransformNode>() {
            let (_, _, _, yy, _, _) = t.transform().to_2d();
            flat(&t.child(), scale * yy as f64, out);
        } else if let Some(o) = node.downcast_ref::<gsk::OpacityNode>() {
            flat(&o.child(), scale, out);
        } else if let Some(d) = node.downcast_ref::<gsk::DebugNode>() {
            flat(&d.child(), scale, out);
        } else {
            out.push(Node { node: node.clone(), scale });
        }
    }
    let mut out = Vec::new();
    flat(&node, 1.0, &mut out);
    out
}

/// An item of the list.
#[derive(Clone)]
struct Item {
    id: u32,
    title: &'static str,
}

const ITEMS: [Item; 4] = [
    Item { id: 1, title: "A first item with a long title that wraps in the pane" },
    Item { id: 2, title: "The second item, also with a title too long for its row" },
    Item { id: 3, title: "Third" },
    Item { id: 4, title: "Fourth" },
];

fn keys_of(id: u32) -> [String; 4] {
    [format!("row:{id}"), format!("key:{id}"), format!("title:{id}"), format!("status:{id}")]
}

/// A part: an `Element`-mode shared element.
fn part(key: String, child: &impl IsA<gtk::Widget>) -> SharedElement {
    let element = SharedElement::new(key);
    element.set_child(Some(child.as_ref()));
    element.set_valign(gtk::Align::Start);
    element.set_halign(gtk::Align::Start);
    element
}

fn title_label(text: &str, wrap: bool) -> gtk::Label {
    let label = gtk::Label::new(Some(text));
    label.set_xalign(0.0);
    if wrap {
        label.set_wrap(true);
        label.set_max_width_chars(28);
        label.set_width_chars(28);
    } else {
        label.set_ellipsize(gtk::pango::EllipsizeMode::End);
        label.set_width_chars(12);
        label.set_max_width_chars(12);
    }
    label
}

/// A list of rows beside a detail pane in a `GtkPaned`, under one layer.
struct Split {
    window: gtk::Window,
    layer: TransitionLayer,
    rows: Vec<SharedElement>,
    pane: SharedElement,
    shown: Rc<RefCell<Option<u32>>>,
    /// The titles fly the text-friendly way.
    text_titles: bool,
    /// The pane's header, kept and rekeyed for each item instead of built again.
    header: RefCell<Option<[SharedElement; 3]>>,
    reuse: Cell<bool>,
}

impl Split {
    fn new(text_titles: bool) -> Split {
        let layer = TransitionLayer::new();
        let list = AnimatedContainer::new();
        list.set_layout(gtk_smth::ListLayout::new().upcast_ref::<gtk_smth::AnimatedLayoutManager>());
        let mut rows = Vec::new();
        for item in ITEMS.iter() {
            let row = SharedElement::new(format!("row:{}", item.id));
            row.set_mode(SharedMode::Bounds);
            row.set_radius(8.0);
            row.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_scrim(None));
            let overlay = gtk::Overlay::new();
            overlay.set_child(Some(&swatch(GREY, 260, 48)));
            let line = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            line.set_margin_start(8);
            line.set_margin_top(8);
            line.append(&part(format!("key:{}", item.id), &swatch(GREEN, 32, 32)));
            let title = part(format!("title:{}", item.id), &title_label(item.title, false));
            // (Live, for the tests to read the text's scale from the render nodes.)
            title.set_picture(SharedPicture::Never);
            if text_titles {
                text_friendly(&title);
            }
            line.append(&title);
            let status = part(format!("status:{}", item.id), &swatch(RED, 16, 16));
            status.set_hexpand(true);
            status.set_halign(gtk::Align::End);
            status.set_margin_end(16);
            line.append(&status);
            overlay.add_overlay(&line);
            list.append(&row, ChildLayout::default());
            row.set_child(Some(overlay.upcast_ref::<gtk::Widget>()));
            rows.push(row);
        }
        let pane = SharedElement::unkeyed();
        pane.set_mode(SharedMode::Bounds);
        pane.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_scrim(None));
        pane.set_hexpand(true);
        pane.set_vexpand(true);
        let paned = gtk::Paned::new(gtk::Orientation::Horizontal);
        let scrolled = gtk::ScrolledWindow::builder().child(&list).hscrollbar_policy(gtk::PolicyType::Never).build();
        scrolled.set_size_request(300, -1);
        paned.set_start_child(Some(&scrolled));
        paned.set_end_child(Some(&pane));
        paned.set_position(300);
        paned.set_shrink_start_child(false);
        layer.set_child(Some(&paned));
        let window = gtk::Window::builder().child(&layer).default_width(900).default_height(600).build();
        window.present();
        let split = Split { window, layer, rows, pane, shown: Rc::new(RefCell::new(None)), text_titles, header: RefCell::new(None), reuse: Cell::new(false) };
        split.show(None);
        wait_for("shown", || split.rows[3].is_mapped() && split.rows[3].height() > 0);
        frames(&split.layer, 3);
        split
    }

    /// Build the pane for `item` (or empty), keyed for it.
    fn show(&self, item: Option<&Item>) {
        self.pane.set_shared_key(item.map(|i| format!("row:{}", i.id)));
        if self.reuse.get() && let (Some(item), Some(parts)) = (item, self.header.borrow().as_ref()) {
            parts[0].set_shared_key(Some(format!("key:{}", item.id)));
            parts[1].set_shared_key(Some(format!("title:{}", item.id)));
            parts[1].child().and_downcast::<gtk::Label>().unwrap().set_label(item.title);
            parts[2].set_shared_key(Some(format!("status:{}", item.id)));
            let overlay = self.pane.child().and_downcast::<gtk::Overlay>().unwrap();
            overlay.set_child(Some(&swatch(if item.id % 2 == 0 { SAND } else { PALE }, 400, 400)));
            self.shown.replace(Some(item.id));
            return;
        }
        let overlay = gtk::Overlay::new();
        overlay.set_child(Some(&swatch(if item.is_some_and(|i| i.id % 2 == 0) { SAND } else { PALE }, 400, 400)));
        if let Some(item) = item {
            let header = gtk::Box::new(gtk::Orientation::Horizontal, 16);
            header.set_margin_start(24);
            header.set_margin_top(24);
            header.set_valign(gtk::Align::Start);
            let key = part(format!("key:{}", item.id), &swatch(GREEN, 64, 64));
            header.append(&key);
            let title = part(format!("title:{}", item.id), &title_label(item.title, true));
            title.set_picture(SharedPicture::Never);
            if self.text_titles {
                text_friendly(&title);
            }
            header.append(&title);
            // (The status on a line of its own: where it is in the pane isn't where it is
            // in the row, scaled.)
            let status = part(format!("status:{}", item.id), &swatch(RED, 24, 24));
            let lines = gtk::Box::new(gtk::Orientation::Vertical, 16);
            lines.set_valign(gtk::Align::Start);
            lines.append(&header);
            status.set_margin_start(24);
            lines.append(&status);
            overlay.add_overlay(&lines);
            self.header.replace(Some([key, title, status]));
        }
        self.pane.set_child(Some(overlay.upcast_ref::<gtk::Widget>()));
        self.shown.replace(item.map(|i| i.id));
    }

    /// What the app does on a click on the row of `ITEMS[n]`.
    fn click(&self, n: usize) -> SharedTransition {
        let item = &ITEMS[n];
        let mut keys: Vec<String> = keys_of(item.id).to_vec();
        if let Some(old) = *self.shown.borrow() {
            keys.extend(keys_of(old));
        }
        let t = self.layer.begin_transition_for(keys);
        t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
        self.show(Some(item));
        t
    }

    fn flight(&self, key: &str) -> Option<gtk_smth::__private::FlightInfo> {
        self.layer.shared_flights().into_iter().find(|f| f.key == SharedKey::from(key))
    }

    fn landed(&self) {
        wait_for("landed", || self.layer.shared_flights().is_empty());
        frames(&self.layer, 2);
    }
}

/// The text-friendly way to fly a title that wraps differently at its two ends: a
/// container transform of its own, both looks scaled by height and one fading through
/// the other over the whole way, without a scrim or shadow.
fn text_friendly(title: &SharedElement) {
    title.set_mode(SharedMode::Bounds);
    let ranges = ProgressRanges { fade: ProgressRange::FULL, ..ProgressRanges::default() };
    title.set_container(ContainerTransform::default().with_fade(FadeMode::Through).with_fit(FitMode::Height).with_scrim(None).with_elevation(false).with_ranges(ranges));
}

/// Whether `inner` lies in `outer` (to a pixel).
fn inside(inner: Rect, outer: Rect) -> bool {
    inner.x >= outer.x - 1.0 && inner.y >= outer.y - 1.0 && inner.x + inner.w <= outer.x + outer.w + 1.0 && inner.y + inner.h <= outer.y + outer.h + 1.0
}

/// The green part of a flight mid-way, drawn above its container's box: its pixels are
/// green, not the container's grey.
fn part_is_seen(s: &Split, key: &str, what: &str) {
    let f = s.flight(key).unwrap_or_else(|| panic!("{what}: {key} flies"));
    assert_eq!(f.stage, "flying", "{what}: {key}");
    let shot = Shot::of(&s.layer);
    let (green, all) = shot.count_in(f.rect, is_green);
    assert!(all > 20, "{what}: {key} drawn in {:?}", f.rect);
    assert!(green * 10 >= all * 9, "{what}: {key} is covered: {green} of {all} pixels green in {:?}", f.rect);
}

/// PROBLEM 1. A row opens into the pane: its parts fly to the pane's header above the
/// box that grows, from the first frame to the last, and the box doesn't cover them.
fn parts_are_drawn_above_their_container() {
    let s = Split::new(false);
    let t = s.click(0);
    frames(&s.layer, 1);
    let row = s.flight("row:1").expect("the row opens");
    assert!(row.bounds, "a container transform");
    for key in ["key:1", "title:1", "status:1"] {
        let f = s.flight(key).unwrap_or_else(|| panic!("{key} flies"));
        assert!(inside(f.source, row.source) && f.target.is_some_and(|t| inside(t, row.target.unwrap())), "{key} is a part of the row");
    }
    let mut seen = 0;
    while !t.is_finished() {
        if s.flight("key:1").is_some_and(|f| f.stage == "flying" && f.progress < 0.97) {
            part_is_seen(&s, "key:1", "opening");
            seen += 1;
        }
        // In the order of the render nodes: each part's content after the box's outline.
        frames(&s.layer, 1);
    }
    assert!(seen >= 5, "looked at {seen} frames");
    s.landed();

    // Another item while one is open: the pane closes into its row and the new row opens
    // into the pane, the parts of each above their own box.
    let t = s.click(1);
    frames(&s.layer, 2);
    let mut seen = 0;
    while !t.is_finished() {
        if s.flight("key:2").is_some_and(|f| f.stage == "flying" && f.progress > 0.05 && f.progress < 0.95) {
            part_is_seen(&s, "key:2", "switching, the new item");
            seen += 1;
        }
        frames(&s.layer, 1);
    }
    assert!(seen >= 3, "looked at {seen} frames");
    s.landed();
    s.window.destroy();
}

/// The same with the parts' flights begun before their container's (two transitions,
/// resolved in that order in one frame): the order the flights were begun in doesn't
/// decide. Checked on the pixels and in the render nodes: the part's content comes after
/// the box's. Then the box on a faster curve than its parts: a part that is outside the
/// box mid-way is cut off by it, as Compose cuts a shared element off by the bounds it
/// is in.
fn parts_begun_first_are_still_above() {
    for faster_box in [false, true] {
        let s = Split::new(false);
        let parts = s.layer.begin_transition_for(["key:1", "status:1", "title:1"]);
        let row = s.layer.begin_transition_for(["row:1"]);
        // (With the box faster, its left side passes the 32 px part in a few frames: the
        // curves are twice as long there, so that some frames fall inside it whatever
        // the frames' phase.)
        parts.set_curve(TimedParams::new(if faster_box { 1.2 } else { 0.6 }, Easing::LINEAR));
        row.set_curve(TimedParams::new(0.6, Easing::LINEAR));
        s.show(Some(&ITEMS[0]));
        if !faster_box {
            frames(&s.layer, 4);
            let f = s.flight("key:1").expect("flies");
            assert!(f.progress > 0.05 && f.progress < 0.9, "mid-way: {}", f.progress);
            part_is_seen(&s, "key:1", "begun first");
            // In the render nodes: the part (the pane's 64 px key, the larger end, drawn
            // scaled) after the box's contents (the grey row and the pale pane, live or
            // as pictures).
            let nodes = drawn_nodes(&s.layer);
            let part = nodes.iter().position(|n| n.node.node_type() == gsk::RenderNodeType::CairoNode && (n.node.bounds().width() - 64.0).abs() < 0.5 && (n.scale - 1.0).abs() > 0.01).expect("the part is drawn, scaled");
            let contents: Vec<usize> = nodes.iter().enumerate().filter(|(_, n)| matches!(n.node.node_type(), gsk::RenderNodeType::TextureNode | gsk::RenderNodeType::CairoNode) && n.node.bounds().width() >= 260.0 && (n.scale - 1.0).abs() > 0.01).map(|(i, _)| i).collect();
            assert!(!contents.is_empty(), "the box's contents are drawn");
            assert!(contents.iter().all(|&c| c < part), "the part comes after the box's contents: {contents:?} vs {part}");
        } else {
            // Mid-way the box is ahead of the part, whose left side is out of it.
            let mut seen = 0;
            while !row.is_finished() {
                frames(&s.layer, 1);
                let (Some(part), Some(boxed)) = (s.flight("key:1"), s.flight("row:1")) else { continue };
                if part.stage != "flying" || boxed.stage != "flying" || part.rect.x > boxed.rect.x - 4.0 || part.rect.x + part.rect.w < boxed.rect.x + 4.0 {
                    continue;
                }
                let shot = Shot::of(&s.layer);
                let outside = Rect::new(part.rect.x, part.rect.y, boxed.rect.x - part.rect.x, part.rect.h);
                let within = Rect::new(boxed.rect.x, part.rect.y, part.rect.x + part.rect.w - boxed.rect.x, part.rect.h);
                let (green_out, all_out) = shot.count_in(outside, is_green);
                let (green_in, all_in) = shot.count_in(within, is_green);
                assert!(green_out == 0 || all_out == 0, "cut off by its box: {green_out} green pixels of {all_out} outside {:?}, {:?}", boxed.rect, part.rect);
                assert!(all_in == 0 || green_in * 10 >= all_in * 9, "seen in its box: {green_in} of {all_in}");
                seen += 1;
            }
            assert!(seen >= 3, "looked at {seen} frames");
        }
        s.landed();
        s.window.destroy();
    }
}

/// PROBLEM 2. Switching from one open item to another: the pane is the source of the old
/// key (it closes into the old row, drawn from the picture taken at the click) and the
/// target of the new one (the new row opens into it, drawn live), with every flight on
/// its way from the first frame: nothing waits for the postpone timeout.
fn one_element_leaves_one_key_and_takes_another() {
    // (Without a picture of the pane at the click, too: what it shows then is recorded.)
    // And with the pane's header kept and rekeyed for each item, its parts each the
    // source of an old key and the target of a new one.
    for (picture, reuse) in [(SharedPicture::Never, false), (SharedPicture::Auto, false), (SharedPicture::Never, true)] {
        switch_items(picture, reuse);
    }
}

fn switch_items(picture: SharedPicture, reuse: bool) {
    let s = Split::new(false);
    s.pane.set_picture(picture);
    s.reuse.set(reuse);
    let t = s.click(0);
    frames(&s.layer, 1);
    assert!(s.layer.shared_flights().iter().all(|f| f.stage == "flying"), "opening: {:?}", s.layer.shared_flights());
    let _ = t;
    s.landed();
    // (A picture of the pane, as the layer takes one while nothing moves.)
    frames(&s.layer, 10);

    let begun = Instant::now();
    let t = s.click(1);
    frames(&s.layer, 1);
    let flights = s.layer.shared_flights();
    let keys: Vec<String> = flights.iter().filter_map(|f| f.key.as_name().map(str::to_string)).collect();
    for key in keys_of(1).iter().chain(keys_of(2).iter()) {
        assert!(keys.contains(key), "{key} flies: {keys:?}");
    }
    for f in &flights {
        assert_eq!(f.stage, "flying", "nothing waits: {f:?}");
    }
    let old = s.flight("row:1").unwrap();
    let new = s.flight("row:2").unwrap();
    let pane = bounds(&s.pane, &s.layer);
    let row1 = bounds(&s.rows[0], &s.layer);
    let row2 = bounds(&s.rows[1], &s.layer);
    assert!(close(old.source, pane) && close(old.target.unwrap(), row1), "the pane closes into the old row: {old:?}");
    assert!(close(new.source, row2) && close(new.target.unwrap(), pane), "the new row opens into the pane: {new:?}");
    // The box that closes shows the old item's pane (the picture taken at the click),
    // the one that opens the new item's (drawn live).
    let looks = |what: &str| {
        let shot = Shot::of(&s.layer);
        let old = s.flight("row:1").unwrap();
        let (sand, all) = shot.count_in(old.rect, is_sand);
        let (pale, _) = shot.count_in(old.rect, is_pale);
        assert!(all > 100, "{what}: drawn in {:?}", old.rect);
        assert!(sand == 0 || s.flight("row:2").is_some_and(|n| n.rect.x < old.rect.x + old.rect.w), "{what}: the closing pane shows the new item: {sand} pixels of {all}");
        assert!(pale * 2 > all, "{what}: the closing pane shows the old item: {pale} pixels of {all}");
    };
    looks("first frame");
    // On their way at once, on the transition's time.
    frames(&s.layer, 3);
    let (old, new) = (s.flight("row:1").unwrap(), s.flight("row:2").unwrap());
    assert!(old.progress > 0.0 && new.progress > 0.0, "moving: {} {}", old.progress, new.progress);
    assert!(old.rect.w < pane.w - 1.0 && new.rect.w > row2.w + 1.0, "both boxes move: {:?} {:?}", old.rect, new.rect);
    // The parts that fly aren't also in the picture of the pane that closes: all the
    // green on the screen is the two keys in flight and the other rows' keys at rest
    // (the rows' and the panes' own keys are holes while they fly).
    let mut looked = 0;
    while !t.is_finished() {
        let (Some(k1), Some(k2), Some(s1), Some(s2)) = (s.flight("key:1"), s.flight("key:2"), s.flight("status:1"), s.flight("status:2")) else { break };
        if k1.progress > 0.1 && k1.progress < 0.9 {
            let shot = Shot::of(&s.layer);
            let all = Rect::new(-2.0, -2.0, shot.width as f64 + 4.0, shot.height as f64 + 4.0);
            let rows = s.rows[2..].iter().filter(|r| r.is_mapped()).count() as f64;
            for (what, is, flights, rest) in [("key", is_green as fn([u8; 4]) -> bool, [k1, k2], 32.0 * 32.0), ("status", is_red, [s1, s2], 16.0 * 16.0)] {
                let seen = shot.count_in(all, is).0 as f64;
                let expected = rows * rest + flights.iter().map(|f| f.rect.w * f.rect.h).sum::<f64>();
                assert!(seen <= expected + 40.0, "every {what} part drawn once: {seen} pixels, {expected:.0} expected");
            }
            looked += 1;
        }
        frames(&s.layer, 1);
    }
    assert!(looked >= 3, "looked at {looked} frames");
    wait_for("over", || t.is_finished());
    let took = begun.elapsed();
    assert!(took < Duration::from_millis(560), "the 0.3 s transition took {took:?}");
    // Both in place again: the pane draws itself, keyed for the new item.
    s.landed();
    assert!(!s.pane.is_hidden_in_place() && !s.pane.is_in_flight());
    assert_eq!(s.pane.shared_key(), Some(SharedKey::from("row:2")));
    assert!(s.rows.iter().all(|r| !r.is_hidden_in_place()));

    // And back again mid-way: the pane turns around for both keys.
    let t = s.click(0);
    frames(&s.layer, 4);
    assert!(s.layer.shared_flights().iter().all(|f| f.stage == "flying"), "{:?}", s.layer.shared_flights());
    let _t2 = s.click(1);
    frames(&s.layer, 1);
    assert!(s.layer.shared_flights().iter().all(|f| f.stage == "flying"), "turned: {:?}", s.layer.shared_flights());
    wait_for("over", || t.is_finished());
    s.landed();
    assert_eq!(s.pane.shared_key(), Some(SharedKey::from("row:2")));
    assert!(!s.pane.is_hidden_in_place());
    s.window.destroy();
}

/// SMALLER POINT. A title that is one ellipsized line in the row and wraps to two in
/// the pane. Flown as one content (the default: the pane's two lines scaled to the
/// width of the box) it starts at about a third of its size; flown as a container
/// transform of its own (both looks scaled by height, one fading through the other over
/// the whole way) each look is drawn at a legible scale while it shows.
fn text_flies_legibly() {
    for friendly in [false, true] {
        let s = Split::new(friendly);
        let t = s.click(0);
        frames(&s.layer, 1);
        let mut least: f64 = f64::MAX;
        let mut looked = 0;
        while !t.is_finished() {
            if let Some(f) = s.flight("title:1").filter(|f| f.stage == "flying") {
                assert_eq!(f.bounds, friendly, "a container transform of its own");
                // The text drawn scaled is the title's in flight (the other titles are
                // at rest, the title's ends are holes); an end that doesn't show isn't
                // drawn.
                for n in drawn_nodes(&s.layer) {
                    if n.node.node_type() == gsk::RenderNodeType::TextNode && (n.scale - 1.0).abs() > 1e-3 {
                        looked += 1;
                        least = least.min(n.scale);
                    }
                }
            }
            frames(&s.layer, 1);
        }
        assert!(looked > 3, "looked at {looked} drawings");
        println!("title drawn at {least:.2} of its size at the least ({})", if friendly { "container transform, by height" } else { "one content, by width" });
        if friendly {
            assert!(least > 0.5, "the title is drawn at {least:.2} of its size at the least");
        } else {
            assert!(least < 0.5, "the default squeezes it: {least:.2}");
        }
        s.landed();
        s.window.destroy();
    }
}

/// Whether a pixel is the empty pane's colour, the item's pane's, or a mix of the two
/// (the window's own background behind the pane is neither).
fn is_pale_or_sand(p: [u8; 4]) -> bool {
    let within = |c: u8, a: u8, b: u8| c + 6 >= a.min(b) && c <= a.max(b) + 6;
    // (BGRA: the pale grey is 217 in each, the sand 128, 204, 230.)
    within(p[0], 217, 128) && within(p[1], 217, 204) && within(p[2], 217, 230) && p[3] > 250
}

/// The parts of the pane that the box of `flight` (with its shadow) doesn't reach: below
/// it, and beside it on the side away from the list.
fn uncovered(pane: Rect, flight: Rect, rtl: bool) -> Vec<Rect> {
    const SHADOW: f64 = 40.0;
    let mut out = Vec::new();
    let below = flight.y + flight.h + SHADOW;
    if below < pane.y + pane.h - 8.0 {
        out.push(Rect::new(pane.x, below.max(pane.y), pane.w, pane.y + pane.h - below.max(pane.y)));
    }
    if rtl {
        let left = flight.x - SHADOW;
        if left > pane.x + 8.0 {
            out.push(Rect::new(pane.x, pane.y, left.min(pane.x + pane.w) - pane.x, pane.h));
        }
    } else {
        let right = flight.x + flight.w + SHADOW;
        if right < pane.x + pane.w - 8.0 {
            out.push(Rect::new(right.max(pane.x), pane.y, pane.x + pane.w - right.max(pane.x), pane.h));
        }
    }
    out
}

/// With reduced motion for `f`'s length (`gtk-interface-reduced-motion` on this
/// process's `GtkSettings`, nothing written).
fn at_motion(reduced: bool, f: impl FnOnce()) {
    let settings = gtk::Settings::default().expect("settings");
    let pspec = settings.find_property("gtk-interface-reduced-motion");
    let before = pspec.as_ref().map(|_| settings.property_value("gtk-interface-reduced-motion"));
    if let (true, Some(pspec)) = (reduced, &pspec) {
        let class = glib::EnumClass::with_type(pspec.value_type()).unwrap();
        settings.set_property_from_value("gtk-interface-reduced-motion", &class.to_value(1).unwrap());
    }
    f();
    if let Some(before) = before {
        settings.set_property_from_value("gtk-interface-reduced-motion", &before);
    }
}

/// The empty pane under the row that opens into it, and under the pane that closes
/// back into its row: what the pane shows outside the flight (the empty page, before an
/// item opens and after it closes) stays where it is, under the box, in every frame
/// from the first. Opening, it is what the pane showed at the click (the pane is built
/// again for the item at once), covered by the box as it grows; closing, the empty page
/// built for it, uncovered as the box shrinks. Never the bare background behind the
/// pane. With reduced motion the two looks of the pane crossfade in place. Left to
/// right and right to left.
fn the_empty_pane_stays_under_the_box() {
    for reduced in [false, true] {
        for rtl in [false, true] {
            at_motion(reduced, || empty_pane(reduced, rtl));
        }
    }
}

fn empty_pane(reduced: bool, rtl: bool) {
    let what = format!("{}{}", if reduced { "reduced motion, " } else { "" }, if rtl { "right to left" } else { "left to right" });
    gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
    let s = Split::new(false);
    let pane = bounds(&s.pane, &s.layer);
    // (The empty pane: pale all over.)
    let (pale, all) = Shot::of(&s.layer).count_in(pane, is_pale);
    assert!(pale * 100 >= all * 99, "{what}: the empty pane is drawn: {pale} of {all}");
    for opening in [true, false] {
        let way = if opening { "opening" } else { "closing" };
        let t = if opening {
            s.click(1)
        } else {
            let t = s.layer.begin_transition_for(keys_of(2));
            t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
            s.show(None);
            t
        };
        let mut looked = 0;
        let mut first = true;
        while !t.is_finished() {
            frames(&s.layer, 1);
            let Some(f) = s.flight("row:2") else { continue };
            assert_eq!(f.crossfade, reduced, "{what}, {way}: {f:?}");
            let shot = Shot::of(&s.layer);
            if reduced {
                // In place: the empty pane and the item's, one fading into the other
                // (below the item's header, whose parts fade in their places too).
                let body = Rect::new(pane.x, pane.y + 160.0, pane.w, pane.h - 160.0);
                let (seen, all) = shot.count_in(body, is_pale_or_sand);
                assert!(seen * 100 >= all * 99, "{what}, {way}: the pane is the empty page, the item's or a mix of them: {seen} of {all} at {:.2}", f.progress);
            } else {
                assert!(f.bounds, "{what}, {way}: a container transform");
                for r in uncovered(pane, f.rect, rtl) {
                    let (pale, all) = shot.count_in(r, is_pale);
                    assert!(pale * 100 >= all * 99, "{what}, {way}: the empty pane is drawn under the box at {:.2} ({:?}): {pale} of {all} pixels pale in {r:?}", f.progress, f.rect);
                }
            }
            if first {
                assert!(f.progress < 0.2, "{what}, {way}: the first frame looked at is early: {:.2}", f.progress);
                if opening && !reduced {
                    // (Nothing of the pane is under the row yet.)
                    let (pale, all) = shot.count_in(pane, is_pale);
                    assert!(pale * 100 >= all * 99, "{what}, {way}: the whole empty pane in the first frame: {pale} of {all}");
                }
            }
            first = false;
            looked += 1;
        }
        assert!(looked >= 5, "{what}, {way}: looked at {looked} frames");
        s.landed();
        assert!(!s.pane.is_hidden_in_place(), "{what}, {way}: the pane draws itself");
        let shot = Shot::of(&s.layer);
        if opening {
            // The item's pane, its parts in its header.
            let (sand, all) = shot.count_in(pane, is_sand);
            assert!(sand * 2 >= all, "{what}, {way}: the item's pane after: {sand} of {all}");
            assert_eq!(shot.count_in(pane, is_pale).0, 0, "{what}, {way}: nothing of the empty pane left");
        } else {
            let (pale, all) = shot.count_in(pane, is_pale);
            assert!(pale * 100 >= all * 99, "{what}, {way}: the empty pane after: {pale} of {all}");
        }
    }
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// An item opened from the empty pane, then another one before it has opened, and the
/// pane closed before that one has: the empty page stays under the boxes until one of
/// them covers the pane, and comes back under the one that closes.
fn the_empty_pane_under_interruptions() {
    let s = Split::new(false);
    let pane = bounds(&s.pane, &s.layer);
    let t = s.click(0);
    frames(&s.layer, 4);
    let f = s.flight("row:1").expect("opens");
    assert!(f.progress > 0.0 && f.progress < 0.6, "mid-way: {:.2}", f.progress);
    // Another item: the first box closes from where it is, the second opens.
    let t2 = s.click(1);
    let mut looked = 0;
    while !t2.is_finished() {
        frames(&s.layer, 1);
        let shot = Shot::of(&s.layer);
        let boxes: Vec<Rect> = ["row:1", "row:2"].iter().filter_map(|k| s.flight(k)).filter(|f| f.stage == "flying").map(|f| f.rect).collect();
        if boxes.len() < 2 {
            continue;
        }
        let union = boxes.iter().copied().reduce(|a, b| {
            let (x, y) = (a.x.min(b.x), a.y.min(b.y));
            Rect::new(x, y, (a.x + a.w).max(b.x + b.w) - x, (a.y + a.h).max(b.y + b.h) - y)
        });
        for r in uncovered(pane, union.unwrap(), false) {
            let (pale, all) = shot.count_in(r, is_pale);
            assert!(pale * 100 >= all * 99, "switched mid-way: the empty pane is drawn under the boxes ({boxes:?}): {pale} of {all} pixels pale in {r:?}");
        }
        looked += 1;
    }
    assert!(looked >= 3, "looked at {looked} frames");
    let _ = t;
    s.landed();
    // Closed mid-way, and opened again before it has closed.
    let close = s.layer.begin_transition_for(keys_of(2));
    s.show(None);
    frames(&s.layer, 5);
    let again = s.click(1);
    let mut looked = 0;
    while !again.is_finished() {
        frames(&s.layer, 1);
        let Some(f) = s.flight("row:2") else { continue };
        let shot = Shot::of(&s.layer);
        for r in uncovered(pane, f.rect, false) {
            let (pale, all) = shot.count_in(r, is_pale);
            assert!(pale * 100 >= all * 99, "opened again: the empty pane is drawn under the box ({:?}): {pale} of {all} pixels pale in {r:?}", f.rect);
        }
        looked += 1;
    }
    assert!(looked >= 3, "looked at {looked} frames");
    let _ = close;
    s.landed();
    assert!(!s.pane.is_hidden_in_place());
    s.window.destroy();
}

fn is_grey(p: [u8; 4]) -> bool {
    p.iter().take(3).all(|&c| (120..=136).contains(&c))
}

/// Whether the row is drawn in its place (its grey), or left out (none of its colours).
/// Only while nothing flies.
fn row_drawn(shot: &Shot, row: Rect) -> Option<bool> {
    let (grey, all) = shot.count_in(row, is_grey);
    let parts = shot.count_in(row, |p| is_green(p) || is_red(p)).0;
    if grey * 2 >= all && parts > 0 {
        Some(true)
    } else if grey == 0 && parts == 0 {
        Some(false)
    } else {
        None
    }
}

/// The split view with `leave-gap` on its rows.
fn split_with_gaps() -> Split {
    let s = Split::new(false);
    for row in &s.rows {
        row.set_leave_gap(true);
    }
    frames(&s.layer, 2);
    s
}

/// Run `t` to its end, checking in every frame that each row in `out` draws nothing in
/// place, and that each row in `back` draws nothing until its flight has landed and is
/// drawn from then on.
fn watch_rows(s: &Split, t: &SharedTransition, out: &[usize], back: &[usize], what: &str) {
    let mut looked = 0;
    let mut landed = vec![false; back.len()];
    let rows_fly = || s.layer.shared_flights().iter().any(|f| f.key.as_name().is_some_and(|k| k.starts_with("row:")));
    while !t.is_finished() || rows_fly() {
        frames(&s.layer, 1);
        for &n in out {
            let row = &s.rows[n];
            assert!(row.is_hidden_in_place() || row.is_gap(), "{what}: row {n} draws nothing in place in frame {looked}");
        }
        for (i, &n) in back.iter().enumerate() {
            let row = &s.rows[n];
            let flies = s.flight(&format!("row:{}", ITEMS[n].id)).is_some();
            assert!(!row.is_gap(), "{what}: row {n} is no gap once its item is closed (frame {looked})");
            if flies {
                assert!(!landed[i], "{what}: row {n} flies again");
                assert!(row.is_hidden_in_place(), "{what}: row {n} draws nothing until the pane has closed into it (frame {looked})");
            } else {
                landed[i] = true;
                assert!(!row.is_hidden_in_place(), "{what}: row {n} drawn again when the pane lands (frame {looked})");
            }
        }
        looked += 1;
    }
    assert!(looked >= 5, "{what}: looked at {looked} frames");
    s.landed();
}

/// An item opened into the pane leaves a gap in the list where its row is: the row keeps
/// its place and size (the other rows don't move) and draws nothing for as long as the
/// item is open; closing, the pane flies back into the gap and the row is drawn again
/// when it lands. The row stays in the tree: mapped, with its child, in the accessible
/// tree. Everything else is drawn the same bytes as without `leave-gap`. Left to right
/// and right to left.
fn the_open_row_leaves_a_gap() {
    for rtl in [false, true] {
        let what = if rtl { "right to left" } else { "left to right" };
        gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
        let s = split_with_gaps();
        let places: Vec<Rect> = s.rows.iter().map(|r| bounds(r, &s.layer)).collect();
        let shot = Shot::of(&s.layer);
        for (n, &place) in places.iter().enumerate() {
            assert_eq!(row_drawn(&shot, place), Some(true), "{what}: row {n} drawn before");
            assert!(!s.rows[n].is_gap(), "{what}: row {n} no gap before");
        }
        let t = s.click(1);
        watch_rows(&s, &t, &[1], &[], &format!("{what}, opening"));
        // Open: a gap where the row was, the same size; the other rows where they were.
        for (n, row) in s.rows.iter().enumerate() {
            assert!(close(bounds(row, &s.layer), places[n]), "{what}: row {n} keeps its place: {:?} against {:?}", bounds(row, &s.layer), places[n]);
            assert_eq!(row.is_gap(), n == 1, "{what}: only the open row is a gap");
        }
        let row = &s.rows[1];
        assert!(row.is_mapped() && row.is_visible() && row.child().is_some_and(|c| c.is_mapped()), "{what}: the open row stays in the tree");
        let list = row.parent().expect("in the list");
        let mut child = list.first_accessible_child();
        let mut found = false;
        while let Some(c) = child {
            found |= c == *row.upcast_ref::<gtk::Accessible>();
            child = c.next_accessible_sibling();
        }
        assert!(found, "{what}: the open row is in the accessible tree");
        let gap = Shot::of(&s.layer);
        for (n, &place) in places.iter().enumerate() {
            assert_eq!(row_drawn(&gap, place), Some(n != 1), "{what}: row {n} drawn while item 2 is open");
        }
        frames(&s.layer, 3);
        assert_eq!(row_drawn(&Shot::of(&s.layer), places[1]), Some(false), "{what}: still a gap later");
        // Without `leave-gap` the row is drawn there, and nothing else changes.
        row.set_leave_gap(false);
        assert!(!row.is_gap());
        frames(&s.layer, 2);
        let drawn = Shot::of(&s.layer);
        assert_eq!(row_drawn(&drawn, places[1]), Some(true), "{what}: drawn without leave-gap");
        let r = places[1];
        let in_row = |x: usize, y: usize| (x as f64) >= r.x - 1.0 && (x as f64) <= r.x + r.w + 1.0 && (y as f64) >= r.y - 1.0 && (y as f64) <= r.y + r.h + 1.0;
        let mut differ = 0;
        for y in 0..gap.height {
            for x in 0..gap.width {
                if !in_row(x, y) && gap.pixel(x, y) != drawn.pixel(x, y) {
                    differ += 1;
                }
            }
        }
        assert_eq!(differ, 0, "{what}: everything but the row the same bytes with and without the gap");
        row.set_leave_gap(true);
        assert!(row.is_gap());
        frames(&s.layer, 2);
        assert!(Shot::of(&s.layer).data == gap.data, "{what}: the gap again, the same bytes");
        // Closed: the pane flies back into the gap, and the row is drawn when it lands.
        let t = s.layer.begin_transition_for(keys_of(2));
        t.set_curve(TimedParams::new(0.3, Easing::CubicBezier(0.65, 0.0, 0.35, 1.0)));
        s.show(None);
        assert!(!row.is_gap(), "{what}: no gap once the item is closed");
        frames(&s.layer, 1);
        let f = s.flight("row:2").expect("closes");
        assert!(f.target.is_some_and(|t| close(t, places[1])), "{what}: the pane closes into the row's gap: {f:?}");
        watch_rows(&s, &t, &[], &[1], &format!("{what}, closing"));
        let shot = Shot::of(&s.layer);
        for (n, &place) in places.iter().enumerate() {
            assert_eq!(row_drawn(&shot, place), Some(true), "{what}: row {n} drawn after closing");
            assert!(!s.rows[n].is_gap());
        }
        s.window.destroy();
    }
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

/// Switching items with `leave-gap`: the open item's pane flies back into its row's gap
/// (the row is drawn when it lands) while the new row becomes the gap as it flies into
/// the pane; and switching again mid-way, the row whose opening is cut short is drawn
/// again when the pane is back in it. Left to right and right to left.
fn switching_moves_the_gap() {
    for rtl in [false, true] {
        let what = if rtl { "right to left" } else { "left to right" };
        gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
        let s = split_with_gaps();
        let places: Vec<Rect> = s.rows.iter().map(|r| bounds(r, &s.layer)).collect();
        let t = s.click(0);
        watch_rows(&s, &t, &[0], &[], &format!("{what}, A"));
        // A to B.
        let t = s.click(1);
        watch_rows(&s, &t, &[1], &[0], &format!("{what}, A to B"));
        let shot = Shot::of(&s.layer);
        for (n, &place) in places.iter().enumerate() {
            assert_eq!(row_drawn(&shot, place), Some(n != 1), "{what}, A to B: row {n} after");
            assert_eq!(s.rows[n].is_gap(), n == 1, "{what}, A to B: row {n}");
        }
        // B to C, and C to D mid-way.
        let t = s.click(2);
        frames(&s.layer, 4);
        let f = s.flight("row:3").expect("C opens");
        assert!(f.progress > 0.0 && f.progress < 0.7, "{what}: mid-way: {:.2}", f.progress);
        assert!(s.rows[2].is_hidden_in_place() || s.rows[2].is_gap());
        let t2 = s.click(3);
        watch_rows(&s, &t2, &[3], &[1, 2], &format!("{what}, B to C to D"));
        let _ = t;
        let shot = Shot::of(&s.layer);
        for (n, &place) in places.iter().enumerate() {
            assert_eq!(row_drawn(&shot, place), Some(n != 3), "{what}, B to C to D: row {n} after");
            assert_eq!(s.rows[n].is_gap(), n == 3, "{what}, B to C to D: row {n}");
            assert!(close(bounds(&s.rows[n], &s.layer), places[n]), "{what}: row {n} keeps its place");
        }
        s.window.destroy();
    }
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

fn close(a: Rect, b: Rect) -> bool {
    (a.x - b.x).abs() <= 1.0 && (a.y - b.y).abs() <= 1.0 && (a.w - b.w).abs() <= 1.0 && (a.h - b.h).abs() <= 1.0
}

fn bounds(widget: &impl IsA<gtk::Widget>, layer: &TransitionLayer) -> Rect {
    let b = widget.as_ref().compute_bounds(layer).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

fn gtk_complaints(f: impl FnOnce()) -> Vec<String> {
    LOGGED.lock().unwrap().clear();
    f();
    std::mem::take(&mut *LOGGED.lock().unwrap())
}

fn main() {
    if gtk::init().is_err() {
        println!("no display: skipping the split view tests");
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
    let _ = gdk::RGBA::BLACK;
    let only = std::env::args().nth(1);
    let tests: [(&str, fn()); 8] = [
        ("the_open_row_leaves_a_gap", the_open_row_leaves_a_gap),
        ("switching_moves_the_gap", switching_moves_the_gap),
        ("the_empty_pane_stays_under_the_box", the_empty_pane_stays_under_the_box),
        ("the_empty_pane_under_interruptions", the_empty_pane_under_interruptions),
        ("one_element_leaves_one_key_and_takes_another", one_element_leaves_one_key_and_takes_another),
        ("parts_are_drawn_above_their_container", parts_are_drawn_above_their_container),
        ("parts_begun_first_are_still_above", parts_begun_first_are_still_above),
        ("text_flies_legibly", text_flies_legibly),
    ];
    for (name, test) in tests {
        if only.as_ref().is_some_and(|o| o != name) {
            continue;
        }
        let mut complaints = gtk_complaints(test);
        // (Reduced motion is a change of the settings, which reloads the theme: one the
        // test session doesn't have.)
        complaints.retain(|c| !c.contains("Theme parser error"));
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name} ... ok");
    }
}
