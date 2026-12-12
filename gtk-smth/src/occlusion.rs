//! What a whole-page container transform's box hides of the page under its scrim.
//!
//! Under a container transform that opens into (or closes out of) a whole page, the layer
//! draws the lower page again in every frame, under the scrim (see `backdrop` in
//! `shared.rs`), because the scrim's strength changes in every frame and the renderer
//! damages the whole layer. The box is drawn above it in the same frame, and where its
//! colour is opaque it covers every device pixel inside its rounded outline whole: there
//! the box's colour replaces what was below (an opaque colour put over anything, at full
//! coverage, is that colour, with Cairo and with the GPU renderers), so nothing of the page
//! drawn there is seen.
//!
//! [`without_covered`] leaves out of the page's render node the nodes that lie wholly
//! inside such a box of whole device pixels, one device pixel in from its edge: a node
//! only draws inside its bounds, so every pixel outside the box is drawn from the same
//! nodes, in the same order, as before, and every pixel inside it is the box's. Nodes
//! that are only partly inside are kept whole. It goes down through containers,
//! translations and 2D scales, clips and rounded clips (rebuilt around what is left, with
//! the same clip); any other node (an opacity group, a blend, a mask, a shadow around a
//! child) is kept or left out whole, so no group is drawn from fewer children.
//!
//! The same goes for the box itself, with Cairo: where its upper end is drawn at full
//! opacity with opaque pixels (GSK says so), the box's colour and its lower end are
//! left out under it in the same way (`draw_container` in `shared.rs`).
//!
//! `SMTH_OCCLUSION=0` in the demos ([`set_on`]) draws the whole page, to compare.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering};

use gtk::glib::translate::{ToGlibPtr, ToGlibPtrMut};
use gtk::{glib, graphene, gsk, prelude::*};

static ON: AtomicBool = AtomicBool::new(true);

static CHECK: AtomicBool = AtomicBool::new(false);

thread_local! {
    /// Frames drawn with nodes left out, and the nodes left out (each a subtree).
    static COUNTS: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    /// Boxes drawn with some of their colour or lower end left out under the upper end.
    static BOXES: Cell<u64> = const { Cell::new(0) };
    /// With the check on: frames checked, frames that differed, the most bytes that
    /// differed in one.
    static CHECKED: Cell<(u64, u64, u64)> = const { Cell::new((0, 0, 0)) };
}

/// Turns checking every frame with nodes left out on (measuring and tests only: each
/// such frame of the layer is rendered twice more, see [`check`]).
pub(crate) fn set_check(on: bool) {
    CHECK.store(on, Ordering::Relaxed);
}

pub(crate) fn is_checking() -> bool {
    CHECK.load(Ordering::Relaxed)
}

/// Frames checked, frames whose bytes differed, and the most bytes that differed in one,
/// since the start (this thread).
pub(crate) fn check_counts() -> (u64, u64, u64) {
    CHECKED.with(Cell::get)
}

/// Renders `with` and `without` (the layer's drawing in this frame with the covered
/// nodes left out and with the whole page; the layer's coordinates, `bounds` of it, at
/// `scale` device pixels a unit) with `renderer` and counts the bytes that differ.
pub(crate) fn check(renderer: &gsk::Renderer, with: &gsk::RenderNode, without: &gsk::RenderNode, bounds: &graphene::Rect, scale: f64) {
    let render = |node: &gsk::RenderNode| {
        let snapshot = gtk::Snapshot::new();
        snapshot.scale(scale as f32, scale as f32);
        snapshot.append_node(node);
        let node = snapshot.to_node()?;
        let texture = renderer.render_texture(node, Some(&bounds.scale(scale as f32, scale as f32)));
        let (w, h) = (texture.width() as usize, texture.height() as usize);
        let mut data = vec![0; w * h * 4];
        texture.download(&mut data, w * 4);
        Some(data)
    };
    let (Some(a), Some(b)) = (render(with), render(without)) else { return };
    let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count() as u64 + a.len().abs_diff(b.len()) as u64;
    CHECKED.with(|c| {
        let (frames, bad, most) = c.get();
        c.set((frames + 1, bad + (differ > 0) as u64, most.max(differ)));
    });
}

/// Turns leaving out what the box covers off (or on again), for measuring and tests.
pub(crate) fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// See [`set_on`].
pub(crate) fn is_on() -> bool {
    ON.load(Ordering::Relaxed)
}

/// Frames drawn with nodes of the page left out and the nodes left out, since the start
/// (this thread).
pub(crate) fn counts() -> (u64, u64) {
    COUNTS.with(Cell::get)
}

/// A container transform's box drawn with some of its colour or its lower end left out
/// where its upper end covers them (counted in [`counts`] too).
pub(crate) fn count_box() {
    BOXES.with(|b| b.set(b.get() + 1));
}

/// Boxes drawn with some of their colour or lower end left out, since the start (this
/// thread).
pub(crate) fn box_counts() -> u64 {
    BOXES.with(Cell::get)
}

/// Where `node` is opaque, as GSK tells (`gsk_render_node_get_opaque_rect`, GTK 4.16
/// and later, looked up at run time; `None` before it): the box its drawing covers
/// whole with opaque pixels, the same one GSK's GPU renderers leave out what is below.
pub(crate) fn opaque_rect(node: &gsk::RenderNode) -> Option<graphene::Rect> {
    type Get = unsafe extern "C" fn(*mut gsk::ffi::GskRenderNode, *mut graphene::ffi::graphene_rect_t) -> glib::ffi::gboolean;
    static GET: std::sync::OnceLock<Option<Get>> = std::sync::OnceLock::new();
    let get = GET.get_or_init(|| {
        crate::adw_runtime::lookup("gsk_render_node_get_opaque_rect\0")
            // SAFETY: GSK's function of this signature (`gskrendernode.h`, GTK 4.16).
            .map(|f| unsafe { std::mem::transmute::<*mut std::ffi::c_void, Get>(f) })
    });
    let get = (*get)?;
    let mut out = graphene::Rect::new(0.0, 0.0, 0.0, 0.0);
    // SAFETY: a live render node and a rect to write to.
    let opaque = unsafe { get(node.to_glib_none().0, out.to_glib_none_mut().0) };
    (opaque != 0 && out.width() > 0.0 && out.height() > 0.0).then_some(out)
}

/// Where the page's coordinates are on the device pixels: `x * scale + offset.0`
/// across, the same down.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Grid {
    pub(crate) scale: f64,
    pub(crate) offset: (f64, f64),
    /// Whether leaves partly under the box may be drawn around it ([`split`]): with
    /// Cairo only.
    pub(crate) split: bool,
}

impl Grid {
    /// `(x0, y0, x1, y1)` (the page's coordinates) grown to whole device pixels.
    fn round_out(&self, (x0, y0, x1, y1): (f32, f32, f32, f32)) -> (f32, f32, f32, f32) {
        let (s, (ox, oy)) = (self.scale, self.offset);
        let out = |v: f32, o: f64, up: bool| {
            let d = v as f64 * s + o;
            // (Within a thousandth of a pixel of an edge is on it.)
            let d = if (d - d.round()).abs() < 1e-3 { d.round() } else if up { d.ceil() } else { d.floor() };
            ((d - o) / s) as f32
        };
        (out(x0, ox, false), out(y0, oy, false), out(x1, ox, true), out(y1, oy, true))
    }
}

/// The leaves big enough, and covered enough, to be drawn only around the box (see
/// [`split`]): device pixels of their box, and the part of it the box covers.
const SPLIT_AREA: f32 = 64.0 * 64.0;
const SPLIT_COVERED: f32 = 0.5;

/// How a node and the nodes above it are placed in the page: `x * sx + dx`,
/// `y * sy + dy`.
#[derive(Clone, Copy)]
struct Map {
    sx: f32,
    sy: f32,
    dx: f32,
    dy: f32,
}

impl Map {
    fn rect(&self, r: &graphene::Rect) -> (f32, f32, f32, f32) {
        let (x0, x1) = (r.x() * self.sx + self.dx, (r.x() + r.width()) * self.sx + self.dx);
        let (y0, y1) = (r.y() * self.sy + self.dy, (r.y() + r.height()) * self.sy + self.dy);
        (x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1))
    }
}

enum Pruned {
    Same,
    Gone,
    New(gsk::RenderNode),
}

/// `node` (drawn in the page's coordinates) without the nodes that lie wholly inside
/// `hole` (in the same coordinates, on whole device pixels: what the box covers whole;
/// see the module docs), or `None` when it is all inside. The same node when nothing is
/// left out.
pub(crate) fn without_covered(node: &gsk::RenderNode, hole: &graphene::Rect, grid: Grid) -> Option<gsk::RenderNode> {
    if hole.width() <= 0.0 || hole.height() <= 0.0 {
        return Some(node.clone());
    }
    let hole = (hole.x(), hole.y(), hole.x() + hole.width(), hole.y() + hole.height());
    let mut gone = 0;
    let out = match prune(node, Map { sx: 1.0, sy: 1.0, dx: 0.0, dy: 0.0 }, hole, grid, &mut gone) {
        Pruned::Same => Some(node.clone()),
        Pruned::Gone => None,
        Pruned::New(n) => Some(n),
    };
    if gone > 0 {
        COUNTS.with(|c| {
            let (frames, nodes) = c.get();
            c.set((frames + 1, nodes + gone));
        });
    }
    out
}

fn prune(node: &gsk::RenderNode, map: Map, hole: (f32, f32, f32, f32), grid: Grid, gone: &mut u64) -> Pruned {
    let (x0, y0, x1, y1) = map.rect(&node.bounds());
    if x0 >= hole.0 && y0 >= hole.1 && x1 <= hole.2 && y1 <= hole.3 {
        *gone += 1;
        return Pruned::Gone;
    }
    if x1 <= hole.0 || y1 <= hole.1 || x0 >= hole.2 || y0 >= hole.3 {
        return Pruned::Same;
    }
    let one = |child: gsk::RenderNode, map: Map, gone: &mut u64, rebuild: &dyn Fn(gsk::RenderNode) -> gsk::RenderNode| match prune(&child, map, hole, grid, gone) {
        Pruned::Same => Pruned::Same,
        Pruned::Gone => Pruned::Gone,
        Pruned::New(c) => Pruned::New(rebuild(c)),
    };
    match node.node_type() {
        gsk::RenderNodeType::ContainerNode => {
            let Some(n) = node.downcast_ref::<gsk::ContainerNode>() else { return Pruned::Same };
            // (Made at the first child that changed, with the ones before it.)
            let mut out: Option<Vec<gsk::RenderNode>> = None;
            for k in 0..n.n_children() {
                let child = n.child(k);
                let pruned = prune(&child, map, hole, grid, gone);
                if matches!(pruned, Pruned::Same) {
                    if let Some(out) = out.as_mut() {
                        out.push(child);
                    }
                    continue;
                }
                let out = out.get_or_insert_with(|| {
                    let mut out = Vec::with_capacity(n.n_children() as usize);
                    out.extend((0..k).map(|i| n.child(i)));
                    out
                });
                if let Pruned::New(c) = pruned {
                    out.push(c);
                }
            }
            match out {
                None => Pruned::Same,
                Some(out) if out.is_empty() => Pruned::Gone,
                Some(out) => Pruned::New(gsk::ContainerNode::new(&out).upcast()),
            }
        }
        gsk::RenderNodeType::TransformNode => {
            let Some(n) = node.downcast_ref::<gsk::TransformNode>() else { return Pruned::Same };
            let t = n.transform();
            let (sx, sy, dx, dy) = match t.category() {
                gsk::TransformCategory::Identity => (1.0, 1.0, 0.0, 0.0),
                gsk::TransformCategory::_2dTranslate => {
                    let (dx, dy) = t.to_translate();
                    (1.0, 1.0, dx, dy)
                }
                gsk::TransformCategory::_2dAffine => {
                    let (sx, sy, dx, dy) = t.to_affine();
                    (sx, sy, dx, dy)
                }
                _ => return Pruned::Same,
            };
            let inner = Map { sx: map.sx * sx, sy: map.sy * sy, dx: map.dx + dx * map.sx, dy: map.dy + dy * map.sy };
            one(n.child(), inner, gone, &|c| gsk::TransformNode::new(c, Some(&t)).upcast())
        }
        gsk::RenderNodeType::ClipNode => {
            let Some(n) = node.downcast_ref::<gsk::ClipNode>() else { return Pruned::Same };
            let clip = n.clip();
            one(n.child(), map, gone, &|c| gsk::ClipNode::new(c, &clip).upcast())
        }
        gsk::RenderNodeType::RoundedClipNode => {
            let Some(n) = node.downcast_ref::<gsk::RoundedClipNode>() else { return Pruned::Same };
            let clip = n.clip();
            one(n.child(), map, gone, &|c| gsk::RoundedClipNode::new(c, &clip).upcast())
        }
        gsk::RenderNodeType::DebugNode => {
            let Some(n) = node.downcast_ref::<gsk::DebugNode>() else { return Pruned::Same };
            let message = n.message();
            one(n.child(), map, gone, &|c| gsk::DebugNode::new(c, message.clone()).upcast())
        }
        gsk::RenderNodeType::ColorNode | gsk::RenderNodeType::BorderNode | gsk::RenderNodeType::TextNode | gsk::RenderNodeType::CairoNode => split(node, map, hole, grid, gone),
        _ => Pruned::Same,
    }
}

/// A leaf only partly under the box, drawn only around it: under a clip of each whole
/// device pixel of its box that the box doesn't cover (up to four strips, each pixel in
/// one). A clip on whole device pixels takes nothing from the pixels inside it, with
/// Cairo (GSK puts a clip node's box on the device pixels; a clip of whole pixels is a
/// region there), so each of those pixels comes out as the leaf drawn whole makes it.
/// Not with the GPU renderers: there a clipped colour or border is drawn by another
/// shader, whose rounding differs by a step at some edge pixels. Only leaves that draw each pixel from what is
/// at that pixel (a colour, a border, text, a Cairo drawing replayed through an image
/// of the clip's whole pixels): not a texture, whose samples depend on where the drawn
/// area starts, nor a blurred shadow, blurred over the clip's area. Only when it is
/// large and mostly covered: else drawing it whole is cheaper.
fn split(node: &gsk::RenderNode, map: Map, hole: (f32, f32, f32, f32), grid: Grid, gone: &mut u64) -> Pruned {
    if !grid.split {
        return Pruned::Same;
    }
    let (x0, y0, x1, y1) = grid.round_out(map.rect(&node.bounds()));
    let px = |w: f32| w as f64 * grid.scale;
    let area = px(x1 - x0) * px(y1 - y0);
    let (cx0, cy0, cx1, cy1) = (x0.max(hole.0), y0.max(hole.1), x1.min(hole.2), y1.min(hole.3));
    let covered = px((cx1 - cx0).max(0.0)) * px((cy1 - cy0).max(0.0));
    if area < SPLIT_AREA as f64 || covered < area * SPLIT_COVERED as f64 || map.sx == 0.0 || map.sy == 0.0 {
        return Pruned::Same;
    }
    // (Above, below, then left and right between them.)
    let strips = [(x0, y0, x1, cy0), (x0, cy1, x1, y1), (x0, cy0, cx0, cy1), (cx1, cy0, x1, cy1)];
    let pieces: Vec<gsk::RenderNode> = strips
        .into_iter()
        .filter(|&(l, t, r, b)| r > l && b > t)
        .map(|(l, t, r, b)| {
            // (Back in the leaf's coordinates.)
            let (lx, rx) = ((l - map.dx) / map.sx, (r - map.dx) / map.sx);
            let (ty, by) = ((t - map.dy) / map.sy, (b - map.dy) / map.sy);
            let clip = graphene::Rect::new(lx.min(rx), ty.min(by), (rx - lx).abs(), (by - ty).abs());
            gsk::ClipNode::new(node, &clip).upcast()
        })
        .collect();
    *gone += 1;
    match pieces.len() {
        0 => Pruned::Gone,
        1 => Pruned::New(pieces.into_iter().next().expect("one")),
        _ => Pruned::New(gsk::ContainerNode::new(&pieces).upcast()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gtk::gdk;

    fn color(x: f32, y: f32, w: f32, h: f32) -> gsk::RenderNode {
        gsk::ColorNode::new(&gdk::RGBA::new(0.2, 0.4, 0.6, 1.0), &graphene::Rect::new(x, y, w, h)).upcast()
    }

    fn types(node: &gsk::RenderNode) -> Vec<gsk::RenderNodeType> {
        let mut out = vec![node.node_type()];
        if let Some(c) = node.downcast_ref::<gsk::ContainerNode>() {
            for k in 0..c.n_children() {
                out.extend(types(&c.child(k)));
            }
        } else if let Some(c) = node.downcast_ref::<gsk::ClipNode>() {
            out.extend(types(&c.child()));
        } else if let Some(c) = node.downcast_ref::<gsk::TransformNode>() {
            out.extend(types(&c.child()));
        }
        out
    }

    const GRID: Grid = Grid { scale: 1.0, offset: (0.0, 0.0), split: false };

    #[test]
    fn leaves_out_what_is_wholly_inside() {
        let hole = graphene::Rect::new(10.0, 10.0, 100.0, 100.0);
        // Inside, partly inside, outside; one moved inside by a translation.
        let inside = color(20.0, 20.0, 10.0, 10.0);
        let partly = color(5.0, 20.0, 10.0, 10.0);
        let outside = color(200.0, 20.0, 10.0, 10.0);
        let moved = gsk::TransformNode::new(color(0.0, 0.0, 10.0, 10.0), Some(&gsk::Transform::new().translate(&graphene::Point::new(50.0, 50.0)))).upcast();
        let page: gsk::RenderNode = gsk::ContainerNode::new(&[inside, partly.clone(), outside.clone(), moved]).upcast();
        let out = without_covered(&page, &hole, GRID).expect("something left");
        let c = out.downcast_ref::<gsk::ContainerNode>().expect("a container");
        assert_eq!(c.n_children(), 2);
        assert_eq!(c.child(0).as_ptr(), partly.as_ptr(), "a leaf partly inside kept as it is");
        assert_eq!(c.child(1).as_ptr(), outside.as_ptr());
        // Nothing inside: the same node; all of it inside: nothing.
        let away: gsk::RenderNode = gsk::ContainerNode::new(std::slice::from_ref(&outside)).upcast();
        assert_eq!(without_covered(&away, &hole, GRID).expect("kept").as_ptr(), away.as_ptr());
        assert!(without_covered(&color(11.0, 11.0, 98.0, 98.0), &hole, GRID).is_none());
        // A group is kept or left out whole, never drawn from fewer children.
        let group: gsk::RenderNode = gsk::OpacityNode::new(gsk::ContainerNode::new(&[color(20.0, 20.0, 10.0, 10.0), color(0.0, 0.0, 5.0, 5.0)]), 0.5).upcast();
        assert_eq!(without_covered(&group, &hole, GRID).expect("kept").as_ptr(), group.as_ptr());
        // A 2D scale: a child at 0–20 scaled by 0.5 from 20 lies in 20–30.
        let scaled: gsk::RenderNode = gsk::TransformNode::new(color(0.0, 0.0, 20.0, 20.0), Some(&gsk::Transform::new().translate(&graphene::Point::new(20.0, 20.0)).scale(0.5, 0.5))).upcast();
        assert!(without_covered(&scaled, &hole, GRID).is_none());
    }

    #[test]
    fn splits_large_leaves_on_whole_pixels() {
        let hole = graphene::Rect::new(10.0, 10.0, 200.0, 200.0);
        // Mostly under the box: drawn in the strips around it, on whole device pixels.
        let big = color(0.5, 0.5, 220.0, 230.0);
        let split_grid = Grid { split: true, ..GRID };
        let out = without_covered(&big, &hole, split_grid).expect("strips");
        let kinds = types(&out);
        assert_eq!(kinds.iter().filter(|t| **t == gsk::RenderNodeType::ClipNode).count(), 4, "{kinds:?}");
        let c = out.downcast_ref::<gsk::ContainerNode>().expect("strips");
        let clips: Vec<graphene::Rect> = (0..c.n_children()).map(|k| c.child(k).downcast_ref::<gsk::ClipNode>().expect("a clip").clip()).collect();
        let area: f32 = clips.iter().map(|r| r.width() * r.height()).sum();
        // The leaf's whole pixels (0–221 across, 0–231 down) less the box's.
        assert_eq!(area, 221.0 * 231.0 - 200.0 * 200.0);
        for r in &clips {
            for v in [r.x(), r.y(), r.x() + r.width(), r.y() + r.height()] {
                assert_eq!(v, v.round(), "{r:?} on whole pixels");
            }
        }
        // Not without `split` (GPU), not when small or mostly outside, not a texture.
        assert_eq!(without_covered(&big, &hole, GRID).expect("kept").as_ptr(), big.as_ptr());
        let small = color(5.0, 5.0, 30.0, 30.0);
        assert_eq!(without_covered(&small, &hole, split_grid).expect("kept").as_ptr(), small.as_ptr());
        let mostly_out = color(150.0, 0.0, 300.0, 300.0);
        assert_eq!(without_covered(&mostly_out, &hole, split_grid).expect("kept").as_ptr(), mostly_out.as_ptr());
        let texture = gdk::MemoryTexture::new(1, 1, gdk::MemoryFormat::R8g8b8a8, &glib::Bytes::from_static(&[1, 2, 3, 255]), 4);
        let picture: gsk::RenderNode = gsk::TextureNode::new(&texture, &graphene::Rect::new(0.5, 0.5, 220.0, 230.0)).upcast();
        assert_eq!(without_covered(&picture, &hole, split_grid).expect("kept").as_ptr(), picture.as_ptr());
        // At scale 2 with the page half a device pixel along: the strips' edges on that grid.
        let grid2 = Grid { scale: 2.0, offset: (0.5, 0.0), split: true };
        let hole2 = graphene::Rect::new(10.25, 10.0, 200.0, 200.0);
        let out = without_covered(&color(0.3, 0.3, 220.0, 230.0), &hole2, grid2).expect("strips");
        let c = out.downcast_ref::<gsk::ContainerNode>().expect("strips");
        for k in 0..c.n_children() {
            let r = c.child(k).downcast_ref::<gsk::ClipNode>().expect("a clip").clip();
            for v in [r.x(), r.x() + r.width()] {
                let d = v as f64 * 2.0 + 0.5;
                assert!((d - d.round()).abs() < 1e-4, "{r:?} across on device pixels at scale 2");
            }
        }
    }
}
