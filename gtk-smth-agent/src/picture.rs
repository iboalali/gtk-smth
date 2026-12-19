//! The `picture` command: the window as the app last drew it, rendered in-process by its
//! own renderer (no screen capture), its popovers drawn where they are, with numbered
//! boxes ("set of marks") whose numbers are the tree's ids.
//!
//! The window's last frame comes from `GtkWidgetPaintable` (it paints the render node the
//! window drew last, without drawing it again; clipped to the window's box, so without
//! the client-side shadow); each popover's from its own. They go into one snapshot, the
//! marks on top in image pixels (so they keep their size whatever the scale), and the
//! window's renderer (`gsk_renderer_render_texture`) makes the texture: the same renderer
//! the window draws with, GPU or Cairo. The texture is read back and the PNG made on a
//! worker thread.
//!
//! While the window paints (an animation), the tree walk and the snapshot run in an idle
//! callback right after a frame, and the render in one right after the next frame: each
//! turn of the main loop stays short, inside the frame clock's wait for the next frame.
//! The node is the first frame's, so the picture and its marks are of the same frame.
//! The reply then says how long the frame after each turn took, against the usual gap.
//! The first picture of a renderer costs far more than the next, so [`warm_up`] makes a
//! tiny one at each window's first quiet moment once a client has connected.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gtk::{gdk, gio, glib, graphene, gsk, pango, prelude::*};
use serde_json::{Map, Value, json};

use crate::commands::{
    Done, Error, QUIET_MS, arg_bool, arg_str, arg_target, arg_u64, bad_request, error, resolve,
    window_of,
};
use crate::format;
use crate::query::Target;
use crate::settle;
use crate::tree::{self, Node, Options, Snapshot};

/// The marks' colour: a magenta no Adwaita colour comes near (its accents are blue,
/// teal, green, yellow, orange, red, pink, purple and slate, all softer), with white
/// text, and a white edge that keeps it apart from a dark background.
const MARK: gdk::RGBA = gdk::RGBA::new(0.85, 0.0, 0.55, 1.0);
const HALO: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 0.9);
const WHITE: gdk::RGBA = gdk::RGBA::new(1.0, 1.0, 1.0, 1.0);

/// A picture taken within this long of the window's last frame waits for the next one.
const PAINTING_MS: f64 = 50.0;

/// The largest picture, in image pixels: its longer side (a texture's size on most GPUs)
/// and all of it (32 Mpx, 128 MB of pixels). A larger `scale` is lowered to fit, and the
/// reply says `capped`.
const MAX_SIDE_PX: f64 = 8192.0;
const MAX_PIXELS: f64 = 32.0 * 1024.0 * 1024.0;

enum Scale {
    Device,
    Fixed(f64),
}

struct Request {
    window: gtk::Window,
    clip: Option<Target>,
    scale: Scale,
    max_side: Option<u64>,
    marks: bool,
    ids: Option<Vec<u64>>,
    tree: bool,
    path: Option<PathBuf>,
    /// List where each tag went (for tests).
    tags: bool,
}

fn parse(r: &Value) -> Result<Request, Error> {
    let window = window_of(r)?;
    let scale = match r.get("scale") {
        None | Some(Value::Null) => Scale::Fixed(1.0),
        Some(Value::String(s)) if s == "device" => Scale::Device,
        Some(Value::Number(n)) => match n.as_f64() {
            Some(s) if s > 0.0 && s <= 8.0 => Scale::Fixed(s),
            _ => return Err(bad_request("`scale` is above 0 and at most 8")),
        },
        Some(_) => {
            return Err(bad_request("`scale` is a number or \"device\"")
                .hint("1: an image pixel per window pixel; \"device\": the screen's pixels"));
        }
    };
    let max_side = arg_u64(r, "max_side")?;
    if max_side.is_some_and(|m| m < 16) {
        return Err(bad_request("`max_side` is 16 or more"));
    }
    let ids = match r.get("ids") {
        None | Some(Value::Null) => None,
        Some(Value::Array(a)) => Some(
            a.iter()
                .map(|v| v.as_u64())
                .collect::<Option<Vec<u64>>>()
                .ok_or_else(|| bad_request("`ids` is a list of ids"))?,
        ),
        Some(_) => return Err(bad_request("`ids` is a list of ids")),
    };
    let marks = match r.get("marks") {
        None | Some(Value::Null) => true,
        Some(Value::Bool(b)) => *b,
        Some(_) => return Err(bad_request("`marks` is true or false")),
    };
    let path = match arg_str(r, "path")? {
        None => None,
        Some(p) if p.starts_with('/') => Some(PathBuf::from(p)),
        Some(p) => {
            return Err(bad_request(format!("`path` {p:?} isn't absolute"))
                .hint("an absolute path for the PNG, or none for the PNG in the reply"));
        }
    };
    Ok(Request {
        window,
        clip: arg_target(r, "clip")?,
        scale,
        max_side,
        marks: marks || ids.is_some(),
        ids,
        tree: arg_bool(r, "tree")?,
        path,
        tags: arg_bool(r, "tags")?,
    })
}

/// Runs `picture`: at once while the window is still, else right after its next frame.
pub fn picture(r: &Value, done: Done) {
    let req = match parse(r) {
        Ok(req) => req,
        Err(e) => return done(Err(e)),
    };
    settle::hook(&req.window);
    let painting = settle::paints(&req.window)
        .last()
        .is_some_and(|t| t.elapsed().as_secs_f64() * 1000.0 < PAINTING_MS);
    if painting {
        let window = req.window.clone();
        after_next_paint(&window, move || run(req, done, true));
    } else {
        run(req, done, false);
    }
}

/// Calls `f` in an idle callback right after `window`'s next frame (or after 100 ms if
/// none comes).
fn after_next_paint(window: &gtk::Window, f: impl FnOnce() + 'static) {
    let f = Rc::new(RefCell::new(Some(f)));
    let fire = move || {
        let f = f.borrow_mut().take();
        if let Some(f) = f {
            f();
        }
    };
    let Some(clock) = window.frame_clock() else {
        glib::idle_add_local_once(fire);
        return;
    };
    let handler: Rc<RefCell<Option<glib::SignalHandlerId>>> = Rc::default();
    let (h, fire2) = (handler.clone(), fire.clone());
    let id = clock.connect_after_paint(move |c| {
        if let Some(id) = h.borrow_mut().take() {
            c.disconnect(id);
        }
        // (Out of the frame: the idle runs once the paint is over.)
        let fire = fire2.clone();
        glib::idle_add_local_full(glib::Priority::DEFAULT, move || {
            fire();
            glib::ControlFlow::Break
        });
    });
    *handler.borrow_mut() = Some(id);
    glib::timeout_add_local_once(Duration::from_millis(100), move || {
        if let Some(id) = handler.borrow_mut().take() {
            clock.disconnect(id);
            fire();
        }
    });
}

/// The window's popovers (and other popups) that are shown, with their boxes in window
/// coordinates, parents before the popups they open.
fn popups(window: &gtk::Window) -> Vec<(gtk::Widget, [f64; 4])> {
    fn go(w: &gtk::Widget, window: &gtk::Window, out: &mut Vec<(gtk::Widget, [f64; 4])>) {
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            if !child.is_mapped() {
                continue;
            }
            if child.is::<gtk::Native>()
                && let Some(b) = tree::bounds_in(&child, window.upcast_ref())
                && b.width() > 0.0
                && b.height() > 0.0
            {
                out.push((child.clone(), rect(&b)));
            }
            go(&child, window, out);
        }
    }
    let mut out = Vec::new();
    go(window.upcast_ref(), window, &mut out);
    out
}

fn rect(b: &graphene::Rect) -> [f64; 4] {
    [
        b.x() as f64,
        b.y() as f64,
        b.width() as f64,
        b.height() as f64,
    ]
}

fn grect(r: [f64; 4]) -> graphene::Rect {
    graphene::Rect::new(r[0] as f32, r[1] as f32, r[2] as f32, r[3] as f32)
}

fn union(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let x0 = a[0].min(b[0]);
    let y0 = a[1].min(b[1]);
    let x1 = (a[0] + a[2]).max(b[0] + b[2]);
    let y1 = (a[1] + a[3]).max(b[1] + b[3]);
    [x0, y0, x1 - x0, y1 - y0]
}

fn intersect(a: [f64; 4], b: [f64; 4]) -> [f64; 4] {
    let x0 = a[0].max(b[0]);
    let y0 = a[1].max(b[1]);
    let x1 = (a[0] + a[2]).min(b[0] + b[2]);
    let y1 = (a[1] + a[3]).min(b[1] + b[3]);
    [x0, y0, (x1 - x0).max(0.0), (y1 - y0).max(0.0)]
}

fn area(r: [f64; 4]) -> f64 {
    r[2].max(0.0) * r[3].max(0.0)
}

fn ms(d: Duration) -> f64 {
    (d.as_secs_f64() * 10_000.0).round() / 10.0
}

fn ms_sum(a: f64, b: f64) -> f64 {
    ((a + b) * 10.0).round() / 10.0
}

/// Pixels of an image of `logical` window pixels at `scale` (a hair under a whole number
/// counts as it, so a `max_side` is never passed by rounding).
fn pixels(logical: f64, scale: f64) -> i32 {
    ((logical * scale - 1e-4).ceil() as i32).max(1)
}

/// The roles marked when no `ids` are given: what can be acted on.
fn markable(n: &Node) -> bool {
    n.motion.is_some()
        || tree::is_interactive(&n.role)
        || matches!(
            n.role.as_str(),
            "list-item" | "grid-cell" | "row" | "option" | "tree-item" | "tab"
        )
}

/// One numbered box, in image pixels.
struct Mark<'a> {
    node: &'a Node,
    rect: [f64; 4],
    /// Where it lands, if it moves.
    target: Option<[f64; 4]>,
    /// Other marks are inside it: a thinner outline.
    outer: bool,
    /// The marks it is inside (their ids): its tag may cover them.
    inside: Vec<u64>,
}

struct Marks<'a> {
    marks: Vec<Mark<'a>>,
    /// Asked for (`ids`) but not shown.
    missing: Vec<u64>,
}

fn choose_marks<'a>(
    snap: &'a Snapshot,
    ids: Option<&[u64]>,
    to_image: &dyn Fn([f64; 4]) -> [f64; 4],
    image: [f64; 4],
) -> Marks<'a> {
    let flat = snap.flat();
    let wanted = |n: &Node| match ids {
        Some(ids) => ids.contains(&n.id),
        None => markable(n),
    };
    let mut chosen: Vec<(usize, Mark)> = Vec::new();
    for (k, (n, _, _)) in flat.iter().enumerate() {
        if n.id == snap.root.id || !wanted(n) || n.states.contains(&"offscreen") {
            continue;
        }
        let r = to_image(n.rect);
        let seen = intersect(r, image);
        if seen[2] < 1.0 || seen[3] < 1.0 {
            continue;
        }
        let target = n
            .motion
            .and_then(|m| snap.motions[m].target.as_ref())
            .map(|t| to_image(rect(t)));
        chosen.push((
            k,
            Mark {
                node: n,
                rect: r,
                target,
                outer: false,
                inside: Vec::new(),
            },
        ));
    }
    // A mark with other marks inside it.
    let marked: std::collections::HashSet<u64> = chosen.iter().map(|(_, m)| m.node.id).collect();
    let mut outer = std::collections::HashSet::new();
    for (k, m) in &mut chosen {
        for a in &flat[*k].2 {
            if marked.contains(&a.id) {
                outer.insert(a.id);
                m.inside.push(a.id);
            }
        }
    }
    let marks: Vec<Mark> = chosen
        .into_iter()
        .map(|(_, mut m)| {
            m.outer = outer.contains(&m.node.id);
            m
        })
        .collect();
    let missing = ids
        .map(|ids| {
            ids.iter()
                .copied()
                .filter(|id| !marks.iter().any(|m| m.node.id == *id))
                .collect()
        })
        .unwrap_or_default();
    Marks { marks, missing }
}

fn outline(snapshot: &gtk::Snapshot, r: [f64; 4], width: f32) {
    let halo =
        gsk::RoundedRect::from_rect(grect([r[0] - 1.0, r[1] - 1.0, r[2] + 2.0, r[3] + 2.0]), 0.0);
    snapshot.append_border(&halo, &[1.0; 4], &[HALO; 4]);
    let line = gsk::RoundedRect::from_rect(grect(r), 0.0);
    snapshot.append_border(&line, &[width; 4], &[MARK; 4]);
}

/// A dashed outline: where a moving node lands.
fn dashed(snapshot: &gtk::Snapshot, r: [f64; 4]) {
    const ON: f64 = 6.0;
    const STEP: f64 = 10.0;
    const W: f64 = 2.0;
    let [x, y, w, h] = r;
    let mut t = 0.0;
    while t < w {
        let len = ON.min(w - t);
        snapshot.append_color(&MARK, &grect([x + t, y, len, W]));
        snapshot.append_color(&MARK, &grect([x + t, y + h - W, len, W]));
        t += STEP;
    }
    let mut t = 0.0;
    while t < h {
        let len = ON.min(h - t);
        snapshot.append_color(&MARK, &grect([x, y + t, W, len]));
        snapshot.append_color(&MARK, &grect([x + w - W, y + t, W, len]));
        t += STEP;
    }
}

/// Draws the marks: outlines first, then each number in a tag at the first place around
/// its box that covers no other tag and the least of the other marked boxes (those it is
/// inside don't count; a box with marks inside counts a tenth) and of its own content (a
/// box with marks inside has none at its corner), earlier places first. Boxes with marks
/// inside go first, at their own corners (few places are good for them, and a number
/// outside a row is read as the next row's); then the others, smallest first, around
/// their top left corner. So a row's number (the rows stacked edge to edge) sits inside
/// its top left corner, and a button's just above its own.
fn draw_marks(
    window: &gtk::Window,
    snapshot: &gtk::Snapshot,
    marks: &[Mark],
    texts: &[[f64; 4]],
    image: [f64; 4],
    scale: f64,
) -> Vec<(u64, [f64; 4])> {
    for m in marks {
        outline(snapshot, m.rect, if m.outer { 1.0 } else { 2.0 });
        if let Some(t) = m.target {
            dashed(snapshot, t);
        }
    }
    let context = window.create_pango_context();
    let mut font = pango::FontDescription::from_string("Sans Bold");
    // (Smaller in a smaller picture, where the window's own text is smaller too: 8 px
    // still reads.)
    let size = (11.0 * scale).clamp(8.0, 18.0);
    font.set_absolute_size(size * pango::SCALE as f64);
    let mut out = Vec::new();
    let mut order: Vec<&Mark> = marks.iter().collect();
    order.sort_by(|a, b| {
        b.outer
            .cmp(&a.outer)
            .then(area(a.rect).total_cmp(&area(b.rect)))
    });
    let mut placed: Vec<[f64; 4]> = Vec::new();
    for m in order {
        let layout = pango::Layout::new(&context);
        layout.set_font_description(Some(&font));
        layout.set_text(&m.node.id.to_string());
        let (_, logical) = layout.pixel_extents();
        let (pad_x, pad_y) = (if size < 10.0 { 2.0 } else { 3.0 }, 0.0);
        let tw = logical.width() as f64 + 2.0 * pad_x;
        let th = logical.height() as f64 + 2.0 * pad_y;
        let [x, y, w, h] = m.rect;
        // A box with marks inside (a row): its own corners, so its number is never read as
        // a neighbour's. Any other: around its top left corner first.
        let candidates = if m.outer {
            [
                (x, y),
                (x + w - tw, y),
                (x, y + h - th),
                (x + w - tw, y + h - th),
                (x, y - th),
                (x - tw, y),
                (x, y + h),
                (x + w, y),
            ]
        } else {
            [
                (x, y - th),
                (x - tw, y),
                (x + w, y),
                (x, y + h),
                (x + w - tw, y - th),
                (x - tw, y + h - th),
                (x, y),
                (x + w - tw, y),
            ]
        };
        let mut best: Option<([f64; 4], f64)> = None;
        for (k, (cx, cy)) in candidates.into_iter().enumerate() {
            let cx = cx.clamp(image[0], (image[0] + image[2] - tw).max(image[0]));
            let cy = cy.clamp(image[1], (image[1] + image[3] - th).max(image[1]));
            let tag = [cx, cy, tw, th];
            let on_tags: f64 = placed.iter().map(|p| area(intersect(*p, tag))).sum();
            let on_boxes: f64 = marks
                .iter()
                .filter(|o| o.node.id != m.node.id && !m.inside.contains(&o.node.id))
                .map(|o| area(intersect(o.rect, tag)) * if o.outer { 0.1 } else { 1.0 })
                .sum();
            // (On its own content: a button's icon. A container's corner is free.)
            let on_self = if m.outer {
                0.0
            } else {
                area(intersect(m.rect, tag))
            };
            // (Text it would hide: a label's letters, a text field's line.)
            let on_text: f64 = texts.iter().map(|t| area(intersect(*t, tag))).sum();
            let score = on_tags * 100.0 + on_text * 40.0 + on_boxes + on_self + 10.0 * k as f64;
            if best.is_none_or(|(_, s)| score < s) {
                best = Some((tag, score));
            }
        }
        let Some((tag, _)) = best else { continue };
        placed.push(tag);
        out.push((m.node.id, tag));
        snapshot.append_color(&MARK, &grect(tag));
        snapshot.append_border(
            &gsk::RoundedRect::from_rect(grect(tag), 0.0),
            &[1.0; 4],
            &[HALO; 4],
        );
        snapshot.save();
        snapshot.translate(&graphene::Point::new(
            (tag[0] + pad_x - logical.x() as f64) as f32,
            (tag[1] + pad_y - logical.y() as f64) as f32,
        ));
        snapshot.append_layout(&layout, &WHITE);
        snapshot.restore();
    }
    out
}

/// Where `window` and its popups draw text, in window pixels: each label's letters (its
/// layout's ink box), and each text field or text view that shows text.
fn text_boxes(window: &gtk::Window) -> Vec<[f64; 4]> {
    let mut out = Vec::new();
    fn go(w: &gtk::Widget, window: &gtk::Window, out: &mut Vec<[f64; 4]>) {
        let mut c = w.first_child();
        while let Some(child) = c {
            c = child.next_sibling();
            if !child.is_mapped() || child.opacity() <= 0.0 {
                continue;
            }
            let Some(b) = tree::bounds_in(&child, window.upcast_ref()) else {
                continue;
            };
            if let Some(l) = child.downcast_ref::<gtk::Label>() {
                if !l.text().is_empty() {
                    let (ink, _) = l.layout().pixel_extents();
                    let (ox, oy) = l.layout_offsets();
                    let r = [
                        b.x() as f64 + (ox + ink.x()) as f64,
                        b.y() as f64 + (oy + ink.y()) as f64,
                        ink.width() as f64,
                        ink.height() as f64,
                    ];
                    out.push(intersect(r, rect(&b)));
                }
            } else if child.is::<gtk::Text>()
                || child.is::<gtk::TextView>()
                || child.is::<gtk::Inscription>()
            {
                out.push(rect(&b));
            }
            go(&child, window, out);
        }
    }
    go(window.upcast_ref(), window, &mut out);
    out.retain(|r| r[2] > 0.0 && r[3] > 0.0);
    out
}

const WARMED: &str = "gtk-smth-agent-picture-warmed";

/// Readies the pictures of every window once a client has connected: the first picture a
/// renderer makes costs it far more than the next (the Vulkan renderer took 48 ms for a
/// 16 px picture, then 3 ms for the whole window), so a tiny one is made at each window's
/// first quiet moment (nothing of gtk-smth moving, no frame for 64 ms), where it delays
/// no frame. A picture asked for before that pays it itself.
pub fn warm_up() {
    for window in gtk::Window::list_toplevels()
        .into_iter()
        .filter_map(|w| w.downcast::<gtk::Window>().ok())
    {
        // SAFETY: only this module sets the key, always to a `bool`.
        if unsafe { window.data::<bool>(WARMED).is_some() } {
            continue;
        }
        unsafe { window.set_data(WARMED, true) };
        let weak = window.downgrade();
        let start = Instant::now();
        glib::timeout_add_local(Duration::from_millis(50), move || {
            let Some(window) = weak.upgrade() else {
                return glib::ControlFlow::Break;
            };
            if start.elapsed() > Duration::from_secs(60) {
                return glib::ControlFlow::Break;
            }
            let quiet = settle::state(&window, QUIET_MS);
            let Some(renderer) = window.renderer().filter(|_| window.is_mapped()) else {
                return glib::ControlFlow::Continue;
            };
            if !quiet.settled() {
                return glib::ControlFlow::Continue;
            }
            let snapshot = gtk::Snapshot::new();
            let scale = 16.0 / (window.width().max(window.height()).max(1) as f32);
            snapshot.save();
            snapshot.scale(scale, scale);
            gtk::WidgetPaintable::new(Some(&window)).snapshot(
                &snapshot,
                window.width() as f64,
                window.height() as f64,
            );
            snapshot.restore();
            let layout = pango::Layout::new(&window.create_pango_context());
            let mut font = pango::FontDescription::from_string("Sans Bold");
            font.set_absolute_size(11.0 * pango::SCALE as f64);
            layout.set_font_description(Some(&font));
            layout.set_text("0123456789");
            snapshot.append_layout(&layout, &MARK);
            if let Some(node) = snapshot.to_node() {
                let texture = renderer.render_texture(&node, Some(&grect([0.0, 0.0, 16.0, 16.0])));
                let mut d = gdk::TextureDownloader::new(&texture);
                d.set_format(gdk::MemoryFormat::R8g8b8a8);
                let _ = d.download_bytes();
            }
            glib::ControlFlow::Break
        });
    }
}

/// What the worker thread hands back.
enum Encoded {
    Png(glib::GString),
    Written,
}

fn run(req: Request, done: Done, painting: bool) {
    let start = Instant::now();
    let window = &req.window;
    let frame_before = settle::paints(window).last().copied();
    let Some(renderer) = window.renderer() else {
        return done(Err(error(
            "hidden",
            "the window isn't shown (it has no renderer)",
        )));
    };
    // The tree, for the marks and a crop (none needed without them).
    let snap = (req.marks || req.clip.is_some()).then(|| {
        let snap = tree::snapshot(
            window,
            Options {
                all: false,
                offscreen: false,
                depth: None,
                inert: false,
            },
            QUIET_MS,
        );
        crate::ids::prune();
        snap
    });
    let walk_ms = ms(start.elapsed());
    // The canvas: the window and any popup sticking out of it.
    let (w, h) = (window.width() as f64, window.height() as f64);
    let popups = popups(window);
    let full = popups
        .iter()
        .fold([0.0, 0.0, w, h], |acc, (_, r)| union(acc, *r));
    let region = match &req.clip {
        None => full,
        Some(t) => {
            let snap = snap.as_ref().expect("walked for a crop");
            let n = match resolve(snap, t) {
                Ok(n) => n,
                Err(e) => return done(Err(e)),
            };
            let r = intersect(n.rect, full);
            if r[2] < 1.0 || r[3] < 1.0 {
                return done(Err(error(
                    "offscreen",
                    format!("{} isn't on screen", format::line(snap, n)),
                )
                .hint("scroll to it first")));
            }
            r
        }
    };
    let device = window
        .surface()
        .map_or(window.scale_factor() as f64, |s| s.scale());
    let mut scale = match req.scale {
        Scale::Device => device,
        Scale::Fixed(s) => s,
    };
    if let Some(m) = req.max_side {
        scale = scale.min(m as f64 / region[2].max(region[3]));
    }
    let most =
        (MAX_SIDE_PX / region[2].max(region[3])).min((MAX_PIXELS / (region[2] * region[3])).sqrt());
    let capped = scale > most;
    if capped {
        scale = most;
    }
    let (iw, ih) = (pixels(region[2], scale), pixels(region[3], scale));
    let image = [0.0, 0.0, iw as f64, ih as f64];
    let to_image = |r: [f64; 4]| {
        [
            (r[0] - region[0]) * scale,
            (r[1] - region[1]) * scale,
            r[2] * scale,
            r[3] * scale,
        ]
    };

    // The window's last frame and its popups, then the marks in image pixels.
    let snapshot = gtk::Snapshot::new();
    snapshot.save();
    snapshot.scale(scale as f32, scale as f32);
    snapshot.translate(&graphene::Point::new(-region[0] as f32, -region[1] as f32));
    let paintable = gtk::WidgetPaintable::new(Some(window));
    paintable.snapshot(&snapshot, w, h);
    drop(paintable);
    for (popup, r) in &popups {
        let p = gtk::WidgetPaintable::new(Some(popup));
        snapshot.save();
        snapshot.translate(&graphene::Point::new(r[0] as f32, r[1] as f32));
        p.snapshot(&snapshot, r[2], r[3]);
        snapshot.restore();
    }
    snapshot.restore();
    let marks = snap.as_ref().filter(|_| req.marks).map(|snap| {
        (
            snap,
            choose_marks(snap, req.ids.as_deref(), &to_image, image),
        )
    });
    let mut tags = Vec::new();
    let mut texts = Vec::new();
    if let Some((_, m)) = &marks {
        texts = text_boxes(window);
        let in_image: Vec<[f64; 4]> = texts.iter().copied().map(&to_image).collect();
        tags = draw_marks(window, &snapshot, &m.marks, &in_image, image, scale);
    }
    let node = snapshot
        .to_node()
        .unwrap_or_else(|| gsk::ColorNode::new(&gdk::RGBA::TRANSPARENT, &grect(image)).upcast());
    let snapshot_ms = ms(start.elapsed());
    let frame = window.frame_clock().map(|c| c.frame_counter());

    let mut reply = Map::new();
    reply.insert("size".into(), json!([iw, ih]));
    reply.insert("scale".into(), json!((scale * 10_000.0).round() / 10_000.0));
    if capped {
        reply.insert("capped".into(), json!(true));
    }
    if region[0] != 0.0 || region[1] != 0.0 {
        reply.insert(
            "origin".into(),
            json!([
                (region[0] * 100.0).round() / 100.0,
                (region[1] * 100.0).round() / 100.0
            ]),
        );
    }
    if !popups.is_empty() {
        let boxes: Vec<Value> = popups
            .iter()
            .map(|(_, r)| json!(r.map(|v| (v * 100.0).round() / 100.0)))
            .collect();
        reply.insert("popups".into(), json!(boxes));
    }
    if let Some((snap, m)) = &marks {
        let lines: Vec<String> = m
            .marks
            .iter()
            .map(|mk| {
                let r = mk.node.rect;
                let mut l = format!(
                    "[{}] @{},{} {}×{}",
                    mk.node.id,
                    r[0].round(),
                    r[1].round(),
                    r[2].round(),
                    r[3].round()
                );
                if let Some(t) = mk.node.motion.and_then(|k| snap.motions[k].target.as_ref()) {
                    l.push_str(&format!(
                        " → @{},{} {}×{}",
                        t.x().round(),
                        t.y().round(),
                        t.width().round(),
                        t.height().round()
                    ));
                }
                l
            })
            .collect();
        reply.insert("marks".into(), json!(lines.join("\n")));
        if req.tags {
            // Each tag's box, in window pixels.
            let round = |v: f64| (v * 100.0).round() / 100.0;
            let boxes: Vec<Value> = tags
                .iter()
                .map(|(id, t)| {
                    json!([
                        id,
                        round(t[0] / scale + region[0]),
                        round(t[1] / scale + region[1]),
                        round(t[2] / scale),
                        round(t[3] / scale)
                    ])
                })
                .collect();
            reply.insert("tags".into(), json!(boxes));
            // And where the window draws text, which the tags keep off.
            let texts: Vec<Value> = texts.iter().map(|t| json!(t.map(round))).collect();
            reply.insert("texts".into(), json!(texts));
        }
        if !m.missing.is_empty() {
            reply.insert("unmarked".into(), json!(m.missing));
        }
        if req.tree {
            let lines: Vec<String> = m
                .marks
                .iter()
                .map(|mk| format::line(snap, mk.node))
                .collect();
            reply.insert("tree".into(), json!(lines.join("\n")));
        }
    }
    if let Some(f) = frame {
        reply.insert("frame".into(), json!(f));
    }
    reply.insert("renderer".into(), json!(renderer.type_().name()));
    reply.insert("walk_ms".into(), json!(walk_ms));
    reply.insert("snapshot_ms".into(), json!(snapshot_ms));
    drop(marks);
    drop(snap);
    let prepared = Prepared {
        window: req.window.clone(),
        renderer,
        node,
        image,
        path: req.path,
        reply,
        start,
        snapshot_ms,
        since: frame_before,
    };
    // While the window paints, the render waits for the next frame: each turn of the
    // main loop taken stays short. The node is the frame's own, so the picture is still
    // of the frame the tree was read in.
    if painting {
        let window = prepared.window.clone();
        after_next_paint(&window, move || {
            let gap = frame_before.and_then(|before| {
                settle::paints(&prepared.window)
                    .into_iter()
                    .find(|t| *t > before)
                    .map(|t| ms(t - before))
            });
            render(prepared, done, true, gap);
        });
    } else {
        render(prepared, done, false, None);
    }
}

/// A picture's node, ready to render.
struct Prepared {
    window: gtk::Window,
    renderer: gsk::Renderer,
    node: gsk::RenderNode,
    image: [f64; 4],
    path: Option<PathBuf>,
    reply: Map<String, Value>,
    start: Instant,
    snapshot_ms: f64,
    /// The window's last frame before the picture began.
    since: Option<Instant>,
}

/// Renders a picture's node with the window's renderer, then reads it back and makes the
/// PNG on a worker thread. `gap`: how long the frame after the snapshot took to come.
fn render(p: Prepared, done: Done, painting: bool, gap: Option<f64>) {
    let Prepared {
        window,
        renderer,
        node,
        image,
        path,
        mut reply,
        start,
        snapshot_ms,
        since,
    } = p;
    let frame_before = settle::paints(&window).last().copied();
    let t_render = Instant::now();
    let texture = renderer.render_texture(&node, Some(&grect(image)));
    drop(node);
    let render_ms = ms(t_render.elapsed());
    let (iw, ih) = (image[2] as i32, image[3] as i32);
    reply.insert("render_ms".into(), json!(render_ms));
    reply.insert("main_ms".into(), json!(ms_sum(snapshot_ms, render_ms)));
    // The texture read back and the PNG on a worker thread (textures are thread-safe:
    // the GPU renderers hand back a dmabuf or GL texture, whose reading back waits for
    // the GPU); the reply once it is made (and, while the window paints, once its next
    // frame has come: how long that took).
    let file = path.clone();
    let encode = gio::spawn_blocking(move || -> Result<(Encoded, f64), String> {
        let t = Instant::now();
        let mut downloader = gdk::TextureDownloader::new(&texture);
        downloader.set_format(gdk::MemoryFormat::R8g8b8a8);
        let (bytes, stride) = downloader.download_bytes();
        let memory = gdk::MemoryTexture::new(iw, ih, gdk::MemoryFormat::R8g8b8a8, &bytes, stride);
        let png = memory.save_to_png_bytes();
        let took = ms(t.elapsed());
        match file {
            Some(p) => std::fs::write(&p, &png)
                .map(|_| (Encoded::Written, took))
                .map_err(|e| format!("can't write {}: {e}", p.display())),
            None => Ok((Encoded::Png(glib::base64_encode(&png)), took)),
        }
    });
    glib::MainContext::default().spawn_local(async move {
        let encoded = encode.await;
        match encoded {
            Ok(Ok((Encoded::Png(b64), took))) => {
                reply.insert("png".into(), json!(b64.as_str()));
                reply.insert("encode_ms".into(), json!(took));
            }
            Ok(Ok((Encoded::Written, took))) => {
                reply.insert("path".into(), json!(path.map(|p| p.display().to_string())));
                reply.insert("encode_ms".into(), json!(took));
            }
            Ok(Err(e)) => return done(Err(bad_request(e))),
            Err(_) => return done(Err(error("bad-request", "the PNG encoder failed"))),
        }
        if painting && let Some(before) = frame_before {
            let waited = Instant::now();
            let next = loop {
                if let Some(t) = settle::paints(&window).into_iter().find(|t| *t > before) {
                    break Some(t);
                }
                if waited.elapsed() > Duration::from_millis(200) {
                    break None;
                }
                glib::timeout_future(Duration::from_millis(2)).await;
            };
            if let Some(next) = next {
                // The frames after each turn of the main loop the picture took.
                let gaps: Vec<f64> = gap.into_iter().chain([ms(next - before)]).collect();
                reply.insert("frame_gaps_ms".into(), json!(gaps));
                let mut gaps: Vec<f64> = settle::paints(&window)
                    .windows(2)
                    .filter(|p| Some(p[1]) <= since.or(Some(before)))
                    .map(|p| (p[1] - p[0]).as_secs_f64() * 1000.0)
                    .collect();
                if !gaps.is_empty() {
                    gaps.sort_by(f64::total_cmp);
                    let typical = gaps[gaps.len() / 2];
                    reply.insert(
                        "typical_gap_ms".into(),
                        json!((typical * 10.0).round() / 10.0),
                    );
                }
            }
        }
        reply.insert("ms".into(), json!(ms(start.elapsed())));
        done(Ok(reply));
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// However large a scale is asked for, the picture stays within its pixel cap.
    #[test]
    fn pictures_have_a_pixel_cap() {
        crate::on_gtk::on_gtk(|| {
            let window = gtk::Window::builder()
                .default_width(1100)
                .default_height(200)
                .build();
            window.present();
            let run = |what: &str, done: &dyn Fn() -> bool| {
                let end = Instant::now() + Duration::from_secs(10);
                while !done() {
                    assert!(Instant::now() < end, "timed out waiting for {what}");
                    glib::MainContext::default().iteration(false);
                    std::thread::sleep(Duration::from_millis(2));
                }
            };
            run("the window", &|| {
                window.is_mapped() && window.width() >= 1100
            });
            let reply: Rc<RefCell<Option<Map<String, Value>>>> = Rc::default();
            let r = reply.clone();
            picture(
                &json!({"window": crate::ids::id_of(&window), "scale": 8, "marks": false}),
                Box::new(move |result| {
                    r.replace(Some(result.map_err(|e| e.message).unwrap()));
                }),
            );
            run("the picture", &|| reply.borrow().is_some());
            let reply = reply.take().unwrap();
            let size = reply["size"].as_array().unwrap();
            let (w, h) = (size[0].as_f64().unwrap(), size[1].as_f64().unwrap());
            assert!(
                w <= MAX_SIDE_PX && h <= MAX_SIDE_PX && w * h <= MAX_PIXELS,
                "{w}×{h}"
            );
            assert_eq!(reply["capped"], json!(true));
            window.destroy();
        });
    }
}
