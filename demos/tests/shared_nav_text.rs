//! Text that flies between two sizes, as in the `long-list` demo: a row's number (a
//! label of the row's font, in a box wider than its text) flies to a page's large number
//! (72 px) of a real `AdwNavigationView` and back. Read from the render nodes the layer
//! draws in every frame: the flying glyphs (their ink, from the text node's glyphs)
//! start where the source's glyphs are, end where the target's are, at their size, and
//! go between the two on the way, in a list and in a grid, left to right and right to
//! left, at scale 1 and (where the test session's monitor can be set to it) 2; also
//! back over the list's edge to a row that isn't built any more, the row that opened
//! the page or one the page went on to. And a
//! number that is part of a card (a label that draws a box of its own) still flies by
//! its box. GTK runs on the main thread, so this test has its own `main`
//! (`harness = false`). Without a display it is skipped; it fails on any GTK warning or
//! critical.

use std::cell::Cell;
use std::rc::Rc;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use adw::prelude::*;
use gtk::{gio, glib, graphene, gsk, pango};
use gtk_smth::__private::FlightInfo;
use gtk_smth::{Rect, SharedElement, SharedPicture, TransitionLayer};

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
    let drawn = Rc::new(Cell::new(0));
    let d = drawn.clone();
    let handler = clock.connect_after_paint(move |_| d.set(d.get() + 1));
    wait_for("frames", || {
        widget.as_ref().queue_draw();
        drawn.get() >= n
    });
    clock.disconnect(handler);
}

/// The demo's styles.
const CSS: &str = "
.row-number { font-weight: bold; font-feature-settings: 'tnum'; min-width: 4em; }
.cell { padding: 10px; border-radius: 10px; background-color: alpha(currentColor, 0.06); }
gridview > child { padding: 4px; }
.detail-number { font-size: 72px; font-weight: 800; font-feature-settings: 'tnum'; }
.boxed-number { background-color: alpha(currentColor, 0.1); border-radius: 6px; }
";

#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    List,
    Grid,
}

/// The ink of the glyphs drawn (layer coordinates) and their font's size (px or pt as
/// the font says; only told apart from another).
#[derive(Clone, Copy, Debug)]
struct Glyphs {
    rect: Rect,
    size: f64,
}

/// A 2D transform as a scale and an offset (what the layer and the widgets use).
#[derive(Clone, Copy)]
struct Affine {
    sx: f64,
    sy: f64,
    dx: f64,
    dy: f64,
}

impl Affine {
    fn then(self, t: &gsk::Transform) -> Affine {
        let (xx, yx, xy, yy, x0, y0) = t.to_2d();
        assert!(yx.abs() < 1e-6 && xy.abs() < 1e-6, "only scales and offsets");
        Affine { sx: self.sx * xx as f64, sy: self.sy * yy as f64, dx: self.dx + self.sx * x0 as f64, dy: self.dy + self.sy * y0 as f64 }
    }

    fn rect(self, r: Rect) -> Rect {
        Rect::new(self.dx + r.x * self.sx, self.dy + r.y * self.sy, r.w * self.sx, r.h * self.sy)
    }
}

/// Every text node under `node`, with its glyphs' ink (exact, from the glyphs; the
/// node's bounds are on whole pixels and a pixel larger).
fn glyphs_in(node: &gsk::RenderNode, at: Affine, out: &mut Vec<Glyphs>) {
    if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
        for i in 0..c.n_children() {
            glyphs_in(&c.child(i), at, out);
        }
    } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
        glyphs_in(&c.child(), at, out);
    } else if let Some(c) = node.downcast_ref::<gsk::RoundedClipNode>() {
        glyphs_in(&c.child(), at, out);
    } else if let Some(t) = node.downcast_ref::<gsk::TransformNode>() {
        glyphs_in(&t.child(), at.then(&t.transform()), out);
    } else if let Some(o) = node.downcast_ref::<gsk::OpacityNode>() {
        glyphs_in(&o.child(), at, out);
    } else if let Some(d) = node.downcast_ref::<gsk::DebugNode>() {
        glyphs_in(&d.child(), at, out);
    } else if let Some(t) = node.downcast_ref::<gsk::TextNode>() {
        let font = t.font();
        let mut glyphs = pango::GlyphString::new();
        let infos = t.glyphs();
        glyphs.set_size(infos.len() as i32);
        glyphs.glyph_info_mut().clone_from_slice(&infos);
        let (ink, _) = glyphs.extents(&font);
        let s = pango::SCALE as f64;
        let o = t.offset();
        let r = Rect::new(o.x() as f64 + ink.x() as f64 / s, o.y() as f64 + ink.y() as f64 / s, ink.width() as f64 / s, ink.height() as f64 / s);
        out.push(Glyphs { rect: at.rect(r), size: font.describe().size() as f64 / s });
    }
}

const IDENTITY: Affine = Affine { sx: 1.0, sy: 1.0, dx: 0.0, dy: 0.0 };

/// Every texture under `node` (layer coordinates) with its size in pixels.
fn textures_in(node: &gsk::RenderNode, at: Affine, out: &mut Vec<(Rect, (i32, i32))>) {
    if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
        for i in 0..c.n_children() {
            textures_in(&c.child(i), at, out);
        }
    } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
        textures_in(&c.child(), at, out);
    } else if let Some(c) = node.downcast_ref::<gsk::RoundedClipNode>() {
        textures_in(&c.child(), at, out);
    } else if let Some(t) = node.downcast_ref::<gsk::TransformNode>() {
        textures_in(&t.child(), at.then(&t.transform()), out);
    } else if let Some(o) = node.downcast_ref::<gsk::OpacityNode>() {
        textures_in(&o.child(), at, out);
    } else if let Some(d) = node.downcast_ref::<gsk::DebugNode>() {
        textures_in(&d.child(), at, out);
    } else if let Some(t) = node.downcast_ref::<gsk::TextureNode>() {
        let b = node.bounds();
        out.push((at.rect(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)), (t.texture().width(), t.texture().height())));
    } else if let Some(t) = node.downcast_ref::<gsk::TextureScaleNode>() {
        let b = node.bounds();
        out.push((at.rect(Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)), (t.texture().width(), t.texture().height())));
    }
}

/// The layer's drawing now, and the offset that puts it in the layer's coordinates.
fn layer_node(layer: &TransitionLayer) -> (gsk::RenderNode, Affine) {
    let parent = layer.parent().expect("in a window");
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(layer, &snapshot);
    let node = snapshot.to_node().expect("drawn");
    let origin = layer.compute_point(&parent, &graphene::Point::zero()).expect("placed");
    (node, Affine { dx: -origin.x() as f64, dy: -origin.y() as f64, ..IDENTITY })
}

/// The textures the layer draws now (layer coordinates), with their sizes in pixels.
fn drawn_textures(layer: &TransitionLayer) -> Vec<(Rect, (i32, i32))> {
    let (node, at) = layer_node(layer);
    let mut out = Vec::new();
    textures_in(&node, at, &mut out);
    out
}

/// The glyphs the layer draws now (layer coordinates).
fn drawn_glyphs(layer: &TransitionLayer) -> Vec<Glyphs> {
    let (node, at) = layer_node(layer);
    let mut out = Vec::new();
    glyphs_in(&node, at, &mut out);
    out
}

/// The glyphs `label` draws where it rests (layer coordinates).
fn label_glyphs(label: &gtk::Label, layer: &TransitionLayer) -> Rect {
    let parent = label.parent().expect("placed");
    let snapshot = gtk::Snapshot::new();
    parent.snapshot_child(label, &snapshot);
    let node = snapshot.to_node().expect("drawn");
    let origin = parent.compute_point(layer, &graphene::Point::zero()).expect("placed");
    let mut out = Vec::new();
    glyphs_in(&node, Affine { dx: origin.x() as f64, dy: origin.y() as f64, ..IDENTITY }, &mut out);
    assert_eq!(out.len(), 1, "one run of glyphs");
    out[0].rect
}

fn bounds(widget: &impl IsA<gtk::Widget>, of: &impl IsA<gtk::Widget>) -> Rect {
    let b = widget.as_ref().compute_bounds(of.as_ref()).expect("bounds");
    Rect::new(b.x() as f64, b.y() as f64, b.width() as f64, b.height() as f64)
}

/// Where glyphs at `g` in a box `from` are in `to`, as the same parts of it.
fn same_parts(g: Rect, from: Rect, to: Rect) -> Rect {
    Rect::new(to.x + (g.x - from.x) / from.w * to.w, to.y + (g.y - from.y) / from.h * to.h, g.w / from.w * to.w, g.h / from.h * to.h)
}

fn lerp(a: Rect, b: Rect, t: f64) -> Rect {
    Rect::new(a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t, a.w + (b.w - a.w) * t, a.h + (b.h - a.h) * t)
}

/// The `long-list` demo's rows and page: a list or grid of 300 rows, each with its
/// number as a shared element, in a navigation view; the page has a large number.
struct Scene {
    window: gtk::Window,
    layer: TransitionLayer,
    view: adw::NavigationView,
    root: adw::NavigationPage,
    detail: adw::NavigationPage,
    list: gtk::Widget,
    store: gio::ListStore,
    hero: SharedElement,
    hero_label: gtk::Label,
}

impl Scene {
    fn new(kind: Kind, boxed: bool, picture: SharedPicture) -> Scene {
        let store = gio::ListStore::new::<gtk::StringObject>();
        let items: Vec<gtk::StringObject> = (0..300).map(|n| gtk::StringObject::new(&format!("{n}"))).collect();
        store.extend_from_slice(&items);
        let factory = gtk::SignalListItemFactory::new();
        factory.connect_setup(move |_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let number = gtk::Label::builder().xalign(0.0).css_classes(["row-number"]).build();
            if boxed {
                number.add_css_class("boxed-number");
            }
            let text = gtk::Label::builder().label("apple river cloud").xalign(0.0).hexpand(true).ellipsize(pango::EllipsizeMode::End).build();
            let open = gtk::Button::builder().icon_name("go-next-symbolic").css_classes(["flat", "circular"]).valign(gtk::Align::Center).build();
            let remove = gtk::Button::builder().icon_name("window-close-symbolic").css_classes(["flat", "circular"]).valign(gtk::Align::Center).build();
            let element = SharedElement::unkeyed();
            element.set_picture(picture);
            element.set_child(Some(number.clone()));
            let row = if kind == Kind::Grid {
                let header = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                header.append(&element);
                header.append(&open);
                header.append(&remove);
                let b = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(4).width_request(140).css_classes(["cell"]).build();
                b.append(&header);
                text.set_lines(2);
                text.set_wrap(true);
                b.append(&text);
                b
            } else {
                let b = gtk::Box::builder().spacing(12).margin_start(12).margin_end(6).margin_top(6).margin_bottom(6).build();
                b.append(&element);
                b.append(&text);
                b.append(&open);
                b.append(&remove);
                b
            };
            item.set_child(Some(&row));
        });
        factory.connect_bind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            let object = item.item().unwrap();
            let element = Scene::element_in(&item.child().unwrap()).unwrap();
            element.child().and_downcast::<gtk::Label>().unwrap().set_label(&format!("#{}", object.downcast_ref::<gtk::StringObject>().unwrap().string()));
            element.set_key_item(Some(&object));
        });
        factory.connect_unbind(|_, item| {
            let item = item.downcast_ref::<gtk::ListItem>().unwrap();
            if let Some(element) = Scene::element_in(&item.child().unwrap()) {
                element.clear_shared_key();
            }
        });
        let selection = gtk::NoSelection::new(Some(store.clone()));
        let list: gtk::Widget = match kind {
            Kind::List => gtk::ListView::new(Some(selection), Some(factory)).upcast(),
            Kind::Grid => gtk::GridView::new(Some(selection), Some(factory)).upcast(),
        };
        let scrolled = gtk::ScrolledWindow::builder().hscrollbar_policy(gtk::PolicyType::Never).vexpand(true).child(&list).build();
        let root = adw::NavigationPage::builder().title("Long list").tag("list").child(&scrolled).build();

        let hero_label = gtk::Label::builder().css_classes(["detail-number"]).build();
        let hero = SharedElement::unkeyed();
        hero.set_picture(picture);
        hero.set_child(Some(hero_label.clone()));
        hero.set_halign(gtk::Align::Start);
        let page = gtk::Box::builder().orientation(gtk::Orientation::Vertical).spacing(12).margin_start(24).margin_end(24).margin_top(24).build();
        page.append(&hero);
        page.append(&gtk::Label::builder().label("apple river cloud").xalign(0.0).wrap(true).css_classes(["title-2"]).build());
        page.append(&gtk::Button::builder().label("Next").halign(gtk::Align::Start).build());
        let detail = adw::NavigationPage::builder().title("Row").tag("row").child(&page).build();

        let view = adw::NavigationView::new();
        view.add(&root);
        let layer = TransitionLayer::new();
        layer.set_child(Some(&view));
        layer.set_navigation_view(Some(&view));
        let window = gtk::Window::builder().default_width(720).default_height(560).child(&layer).build();
        window.present();
        wait_for("shown", || list.is_mapped() && list.height() > 100);
        frames(&view, 3);
        Scene { window, layer, view, root, detail, list, store, hero, hero_label }
    }

    fn element_in(row: &gtk::Widget) -> Option<SharedElement> {
        let mut stack = vec![row.clone()];
        while let Some(w) = stack.pop() {
            if let Ok(e) = w.clone().downcast::<SharedElement>() {
                return Some(e);
            }
            let mut c = w.first_child();
            while let Some(child) = c {
                c = child.next_sibling();
                stack.push(child);
            }
        }
        None
    }

    /// The number element of the row that shows `item` now.
    fn row_of(&self, item: &glib::Object) -> SharedElement {
        let mut row = self.list.first_child();
        while let Some(r) = row {
            row = r.next_sibling();
            if let Some(e) = Scene::element_in(&r)
                && e.is_mapped()
                && e.key_item().as_ref() == Some(item)
            {
                return e;
            }
        }
        panic!("no row for the item");
    }

    fn sliding(&self) -> bool {
        self.detail.is_mapped() && self.root.is_mapped()
    }

    fn settled(&self) {
        wait_for("settled", || !self.sliding() && self.layer.shared_flights().is_empty());
        frames(&self.view, 2);
    }

    fn flight(&self) -> Option<FlightInfo> {
        let flights = self.layer.shared_flights();
        assert!(flights.len() <= 1, "one flight at most: {flights:?}");
        flights.into_iter().next()
    }

    /// The glyphs that fly: the only ones drawn at the page's number's size while the
    /// page's number and the row's are holes, or the page number's picture (a texture
    /// of the picture's size) with the page's glyphs where they are in it.
    fn flying(&self, ends: &Ends) -> Option<Glyphs> {
        let drawn = drawn_glyphs(&self.layer);
        let found: Vec<Glyphs> = drawn.iter().copied().filter(|g| (g.size - ends.page_size).abs() < 1e-3).collect();
        assert!(found.len() <= 1, "one flying number at most: {found:?}");
        if let Some(g) = found.into_iter().next() {
            return Some(g);
        }
        let pictures: Vec<Rect> = drawn_textures(&self.layer).into_iter().filter(|(_, size)| *size == ends.picture_size).map(|(r, _)| r).collect();
        assert!(pictures.len() <= 1, "one flying picture at most: {pictures:?}");
        let r = pictures.into_iter().next()?;
        // (The picture covers `picture` of the page's number; the glyphs are `glyphs_in`.)
        let (p, g) = (ends.picture, ends.page_in);
        let (sx, sy) = (r.w / p.w, r.h / p.h);
        Some(Glyphs { rect: Rect::new(r.x + (g.x - p.x) * sx, r.y + (g.y - p.y) * sy, g.w * sx, g.h * sy), size: ends.page_size })
    }

    /// Each frame while the pages slide: the flight and the flying glyphs.
    fn each_frame(&self, ends: &Ends, mut each: impl FnMut(FlightInfo, Glyphs)) -> usize {
        let mut n = 0;
        loop {
            frames(&self.view, 1);
            if !self.sliding() {
                return n;
            }
            if let (Some(f), Some(g)) = (self.flight(), self.flying(ends)) {
                each(f, g);
                n += 1;
            }
            assert!(n < 600, "the view never finished");
        }
    }
}

/// Where the glyphs rest at both ends: the row's number's and the page's.
struct Ends {
    row: Rect,
    page: Rect,
    row_box: Rect,
    page_box: Rect,
    page_size: f64,
    /// The page's glyphs in its element's coordinates, what a picture of the page's
    /// number covers there (its drawing's bounds, on whole device pixels) and the
    /// picture's size in pixels.
    page_in: Rect,
    picture: Rect,
    picture_size: (i32, i32),
}

fn rest(s: &Scene, item: &glib::Object) -> Ends {
    let element = s.row_of(item);
    let row = label_glyphs(&element.child().and_downcast::<gtk::Label>().unwrap(), &s.layer);
    let row_box = bounds(&element, &s.layer);
    s.hero.set_key_item(Some(item));
    s.hero_label.set_label(&element.child().and_downcast::<gtk::Label>().unwrap().label());
    s.view.set_animate_transitions(false);
    s.view.push(&s.detail);
    frames(&s.view, 2);
    let page = label_glyphs(&s.hero_label, &s.layer);
    let page_box = bounds(&s.hero, &s.layer);
    let page_size = {
        let found = drawn_glyphs(&s.layer);
        found.iter().map(|g| g.size).fold(0.0, f64::max)
    };
    let page_in = Rect::new(page.x - page_box.x, page.y - page_box.y, page.w, page.h);
    let zoom = s.window.surface().map_or(1.0, |s| s.scale());
    let picture = {
        let snapshot = gtk::Snapshot::new();
        snapshot.scale(zoom as f32, zoom as f32);
        s.hero.snapshot_child(&s.hero_label, &snapshot);
        let b = snapshot.to_node().expect("drawn").bounds();
        let (x0, y0) = ((b.x() as f64).floor(), (b.y() as f64).floor());
        let (x1, y1) = (((b.x() + b.width()) as f64).ceil(), ((b.y() + b.height()) as f64).ceil());
        Rect::new(x0 / zoom, y0 / zoom, (x1 - x0) / zoom, (y1 - y0) / zoom)
    };
    let picture_size = ((picture.w * zoom).round() as i32, (picture.h * zoom).round() as i32);
    s.view.pop();
    frames(&s.view, 2);
    s.view.set_animate_transitions(true);
    Ends { row, page, row_box, page_box, page_size, page_in, picture, picture_size }
}

/// A row's number opens into the page's and goes back, in every frame: the flying
/// glyphs are where the two ends' glyphs are as parts of their boxes, those parts gone
/// from the source's to the target's as far as the flight is (the progress: it follows
/// the page, nothing carried), in the box as it is drawn; their size grows or shrinks
/// all the way; in the last frames they are the target's glyphs. Read from text nodes
/// (`picture` never) and from the picture the layer takes of the page's number (the
/// default), where the page's glyphs are in it.
fn flies_by_its_glyphs(kind: Kind, rtl: bool, picture: SharedPicture) {
    let scale = gtk::gdk::Display::default().and_then(|d| d.monitors().item(0)).and_downcast::<gtk::gdk::Monitor>().map_or(1.0, |m| m.scale());
    let what = format!("{kind:?}{}, {picture:?}, scale {scale}", if rtl { ", right to left" } else { "" });
    gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
    let s = Scene::new(kind, false, picture);
    let item = s.store.item(3).unwrap();
    let ends = rest(&s, &item);
    assert!(ends.row.w / ends.page.w < 0.5 * ends.row_box.w / ends.page_box.w, "{what}: the boxes' ratio is not the glyphs' ({:?} {:?})", ends.row_box, ends.row);
    for open in [true, false] {
        if open {
            s.view.push(&s.detail);
        } else {
            s.view.pop();
        }
        let (from, to, from_box, to_box) = if open { (ends.row, ends.page, ends.row_box, ends.page_box) } else { (ends.page, ends.row, ends.page_box, ends.row_box) };
        let way = if open { "open" } else { "back" };
        let mut heights = Vec::new();
        let mut last = None;
        let n = s.each_frame(&ends, |f, g| {
            let p = f.progress.clamp(0.0, 1.0);
            // (The parts of the box the glyphs are, between the two ends', in the box.)
            let want = lerp(same_parts(from, from_box, f.rect), same_parts(to, to_box, f.rect), p);
            let g = g.rect;
            // (Scaled by width: the page's number is bolder, so its glyphs are a little
            // taller for their width than the row's: up to 4 % of the height.)
            let tall = 0.04 * want.h + 0.5;
            assert!(
                (g.x - want.x).abs() < 1.0 && (g.w - want.w).abs() < 1.0 && (g.y - want.y).abs() < tall && (g.h - want.h).abs() < tall,
                "{what}, {way}: at {p:.3} the glyphs are {g:?}, not {want:?} (box {:?})",
                f.rect
            );
            heights.push(g.h);
            last = Some((p, g));
        });
        assert!(n >= 5, "{what}, {way}: {n} frames");
        let grows = to.h > from.h;
        assert!(heights.windows(2).all(|w| if grows { w[1] >= w[0] - 0.05 } else { w[1] <= w[0] + 0.05 }), "{what}, {way}: the size goes one way: {heights:?}");
        let (p, g) = last.unwrap();
        assert!(p > 0.97, "{what}, {way}: the last frame at {p}");
        // (As far from the target's glyphs as the rest of the way, on each side.)
        let near = |a: f64, b: f64, c: f64| (a - b).abs() <= (1.0 - p) * (c - b).abs() + 0.04 * to.h + 0.5;
        assert!(near(g.x, to.x, from.x) && near(g.y, to.y, from.y) && near(g.w, to.w, from.w) && near(g.h, to.h, from.h), "{what}, {way}: ends at {g:?}, the target's glyphs are {to:?}");
        s.settled();
        println!("{what}, {way}: {n} frames, glyphs {:.1} → {:.1} px tall, last {:.2} at {p:.3} (target {:.2})", from.h, to.h, g.h, to.h);
    }
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

fn list_and_grid() {
    for kind in [Kind::List, Kind::Grid] {
        for rtl in [false, true] {
            for picture in [SharedPicture::Never, SharedPicture::Auto] {
                flies_by_its_glyphs(kind, rtl, picture);
            }
        }
    }
}

/// Back to a row that isn't built any more (the list scrolled to its end while the page
/// showed): the number flies over the list's edge, to where the row would be (a place
/// without an element, as large as the rows' numbers there). Its glyphs still go to
/// where the row's number had them, as parts of the box, at the row's size: the row's,
/// from when it opened the page. With `went_on` the page went on to the next row's
/// number (as the demo's **Next** does) before the list was scrolled: that row never
/// flew, and its glyphs are where the row the list's factory builds for it has them.
fn back_over_the_edge(kind: Kind, rtl: bool, picture: SharedPicture, went_on: bool) {
    let what = format!("{kind:?}{}, {picture:?}, over the edge{}", if rtl { ", right to left" } else { "" }, if went_on { ", went on to the next row" } else { "" });
    gtk::Widget::set_default_direction(if rtl { gtk::TextDirection::Rtl } else { gtk::TextDirection::Ltr });
    let s = Scene::new(kind, false, picture);
    let item = s.store.item(3).unwrap();
    let next = s.store.item(4).unwrap();
    // (Where the next row's number and the page's are at rest, measured first.)
    let ends = if went_on { rest(&s, &next) } else { rest(&s, &item) };
    if went_on {
        rest(&s, &item);
    }
    s.view.push(&s.detail);
    s.settled();
    if went_on {
        s.hero.set_key_item(Some(&next));
        s.hero_label.set_label(&format!("#{}", next.downcast_ref::<gtk::StringObject>().unwrap().string()));
        frames(&s.view, 2);
    }
    match s.list.downcast_ref::<gtk::ListView>() {
        Some(list) => list.scroll_to(299, gtk::ListScrollFlags::NONE, None),
        None => s.list.downcast_ref::<gtk::GridView>().unwrap().scroll_to(299, gtk::ListScrollFlags::NONE, None),
    }
    frames(&s.view, 3);
    s.view.pop();
    let (from, to, from_box, to_box) = (ends.page, ends.row, ends.page_box, ends.row_box);
    // (The flight starts where the page has slid to when the place is found, so how far
    // the glyphs are from one end's parts to the other's is the flight's own, not the
    // page's progress: read from their width.)
    let mut ms: Vec<f64> = Vec::new();
    let mut last = None;
    let n = s.each_frame(&ends, |f, g| {
        assert!(f.to_place, "{what}: to a place: {f:?}");
        let target = f.target.expect("a target");
        assert!((target.w - to_box.w).abs() < 0.5 && (target.h - to_box.h).abs() < 0.5, "{what}: the place is as large as a row's number: {target:?}, {to_box:?}");
        let (a, b) = (same_parts(from, from_box, f.rect), same_parts(to, to_box, f.rect));
        let g = g.rect;
        let m = (g.w - a.w) / (b.w - a.w);
        let want = lerp(a, b, m);
        let tall = 0.04 * want.h + 0.5;
        assert!(
            (-0.01..=1.01).contains(&m) && (g.x - want.x).abs() < 1.0 && (g.y - want.y).abs() < tall && (g.h - want.h).abs() < tall,
            "{what}: {m:.3} of the way the glyphs are {g:?}, not {want:?} (box {:?})",
            f.rect
        );
        ms.push(m);
        last = Some((f.progress, g, target));
    });
    assert!(n >= 5, "{what}: {n} frames");
    assert!(ms.windows(2).all(|w| w[1] >= w[0] - 0.002), "{what}: the glyphs go one way: {ms:?}");
    let (p, g, target) = last.unwrap();
    assert!(p > 0.97, "{what}: the last frame at {p}");
    let to = same_parts(to, to_box, target);
    let m = *ms.last().unwrap();
    assert!(m > 0.9 && (g.h - to.h).abs() <= (1.0 - m) * (from.h - to.h).abs() + 0.04 * to.h + 0.5, "{what}: ends at {g:?} ({m:.3} of the way), the row's glyphs would be {to:?}");
    s.settled();
    println!("{what}: {n} frames, glyphs {:.1} → {:.1} px tall, last {:.2} ({m:.3} of the way; the row's {:.2})", from.h, to.h, g.h, to.h);
    s.window.destroy();
    gtk::Widget::set_default_direction(gtk::TextDirection::Ltr);
}

fn over_the_edge() {
    for kind in [Kind::List, Kind::Grid] {
        for rtl in [false, true] {
            for picture in [SharedPicture::Never, SharedPicture::Auto] {
                for went_on in [false, true] {
                    back_over_the_edge(kind, rtl, picture, went_on);
                }
            }
        }
    }
}

/// A number with a box of its own drawn (a background) is not just text: it flies by
/// its box as before (the page's number scaled to the row's box width).
fn a_boxed_number_flies_by_its_box() {
    let s = Scene::new(Kind::List, true, SharedPicture::Never);
    let item = s.store.item(3).unwrap();
    let ends = rest(&s, &item);
    s.view.push(&s.detail);
    s.settled();
    s.view.pop();
    let mut last = None;
    s.each_frame(&ends, |f, g| last = Some((f, g)));
    let (f, g) = last.expect("frames");
    let want = same_parts(ends.page, ends.page_box, Rect::new(f.rect.x, f.rect.y, f.rect.w, ends.page_box.h * f.rect.w / ends.page_box.w));
    assert!((g.rect.w - want.w).abs() < 1.0 && (g.rect.x - want.x).abs() < 1.0, "by its box: {:?}, not {want:?}", g.rect);
    s.settled();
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
        println!("no display: skipping the flying text tests");
        return;
    }
    if !gtk::Settings::default().unwrap().is_gtk_enable_animations() {
        println!("animations are off: skipping the flying text tests");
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
    let provider = gtk::CssProvider::new();
    provider.load_from_string(CSS);
    gtk::style_context_add_provider_for_display(&gtk::gdk::Display::default().unwrap(), &provider, gtk::STYLE_PROVIDER_PRIORITY_APPLICATION);
    // The font the bug was seen with, where it is installed (this process's own
    // setting; nothing is written).
    let probe = gtk::Label::new(None);
    let has_ubuntu = probe.pango_context().list_families().iter().any(|f| f.name() == "Ubuntu Sans");
    if has_ubuntu {
        gtk::Settings::default().unwrap().set_gtk_font_name(Some("Ubuntu Sans 11"));
    }
    println!("font {}", gtk::Settings::default().unwrap().gtk_font_name().unwrap_or_default());
    let scaled = std::env::var("SMTH_TEXT_TEST_SCALE").is_ok_and(|v| v == "2");
    let tests: [(&str, fn()); 3] = [("list_and_grid", list_and_grid), ("over_the_edge", over_the_edge), ("a_boxed_number_flies_by_its_box", a_boxed_number_flies_by_its_box)];
    for (name, test) in tests {
        let complaints = gtk_complaints(test);
        assert!(complaints.is_empty(), "{name}: GTK complained: {complaints:?}");
        println!("test {name}{} ... ok", if scaled { " (scale 2)" } else { "" });
    }
    // Once more at scale 2 where the test session's monitor can be set to it (a
    // 2560 × 1600 headless monitor: `headless.sh -s 2560x1600`).
    if !scaled {
        if monitor_scale(2.0) {
            let status = std::process::Command::new(std::env::current_exe().expect("this test")).env("SMTH_TEXT_TEST_SCALE", "2").status().expect("run again");
            assert!(monitor_scale(1.0), "the test session's monitor back at scale 1");
            assert!(status.success(), "the tests at scale 2 failed");
        } else {
            println!("the monitor can't be set to scale 2 here: tested at scale 1 only");
        }
    }
}
