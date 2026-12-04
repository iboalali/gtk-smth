//! Where software rendering time goes, by render node type. Measuring only.
//!
//! Benches with `SMTH_RENDER_PROFILE=1` keep a few of the frames' render nodes (see
//! [`FrameStats::sample_nodes`](crate::stats::FrameStats::sample_nodes)) and draw them
//! again with Cairo, the way GTK's Cairo renderer does (`gsk_render_node_draw`), onto an
//! image surface the size of the frame. A node type's cost is how much faster the same
//! frames draw with every node of that type left out (a leaf such as a shadow or text) or
//! replaced by its child (a clip or an opacity group), so clipped and covered nodes count
//! as they do in place.

use std::collections::BTreeMap;

use gtk::prelude::*;
use gtk::{cairo, gsk};

use crate::stats::thread_cpu_us;

/// How often each frame is drawn; the time is the average.
const REPEAT: u32 = 3;

/// Leaf node types measured by leaving them out.
const LEAVES: &[gsk::RenderNodeType] = &[
    gsk::RenderNodeType::OutsetShadowNode,
    gsk::RenderNodeType::InsetShadowNode,
    gsk::RenderNodeType::ColorNode,
    gsk::RenderNodeType::BorderNode,
    gsk::RenderNodeType::TextNode,
    gsk::RenderNodeType::TextureNode,
    gsk::RenderNodeType::TextureScaleNode,
    gsk::RenderNodeType::LinearGradientNode,
    gsk::RenderNodeType::CairoNode,
];

/// Wrapper node types measured by replacing them with their child.
const WRAPPERS: &[gsk::RenderNodeType] = &[
    gsk::RenderNodeType::RoundedClipNode,
    gsk::RenderNodeType::ClipNode,
    gsk::RenderNodeType::OpacityNode,
    gsk::RenderNodeType::MaskNode,
];

fn children(node: &gsk::RenderNode) -> Vec<gsk::RenderNode> {
    use gsk::RenderNodeType as T;
    match node.node_type() {
        T::ContainerNode => {
            let n = node.downcast_ref::<gsk::ContainerNode>().expect("container");
            (0..n.n_children()).map(|i| n.child(i)).collect()
        }
        T::TransformNode => vec![node.downcast_ref::<gsk::TransformNode>().expect("transform").child()],
        T::ClipNode => vec![node.downcast_ref::<gsk::ClipNode>().expect("clip").child()],
        T::RoundedClipNode => vec![node.downcast_ref::<gsk::RoundedClipNode>().expect("rounded clip").child()],
        T::OpacityNode => vec![node.downcast_ref::<gsk::OpacityNode>().expect("opacity").child()],
        T::ShadowNode => vec![node.downcast_ref::<gsk::ShadowNode>().expect("shadow").child()],
        T::ColorMatrixNode => vec![node.downcast_ref::<gsk::ColorMatrixNode>().expect("color matrix").child()],
        T::DebugNode => vec![node.downcast_ref::<gsk::DebugNode>().expect("debug").child()],
        T::RepeatNode => vec![node.downcast_ref::<gsk::RepeatNode>().expect("repeat").child()],
        T::BlurNode => vec![node.downcast_ref::<gsk::BlurNode>().expect("blur").child()],
        T::CrossFadeNode => {
            let n = node.downcast_ref::<gsk::CrossFadeNode>().expect("cross fade");
            vec![n.start_child(), n.end_child()]
        }
        T::BlendNode => {
            let n = node.downcast_ref::<gsk::BlendNode>().expect("blend");
            vec![n.bottom_child(), n.top_child()]
        }
        T::MaskNode => {
            let n = node.downcast_ref::<gsk::MaskNode>().expect("mask");
            vec![n.source(), n.mask()]
        }
        _ => Vec::new(),
    }
}

/// `node` without the nodes of type `kind`: leaves left out, wrappers replaced by their
/// child. Other node types with a changed subtree are kept as they are.
fn without(node: &gsk::RenderNode, kind: gsk::RenderNodeType) -> Option<gsk::RenderNode> {
    use gsk::RenderNodeType as T;
    let t = node.node_type();
    if t == kind {
        if WRAPPERS.contains(&kind) {
            return children(node).first().and_then(|c| without(c, kind));
        }
        return None;
    }
    let child = |n: gsk::RenderNode| without(&n, kind);
    Some(match t {
        T::ContainerNode => {
            let kept: Vec<_> = children(node).into_iter().filter_map(child).collect();
            gsk::ContainerNode::new(&kept).upcast()
        }
        T::TransformNode => {
            let n = node.downcast_ref::<gsk::TransformNode>().expect("transform");
            gsk::TransformNode::new(child(n.child())?, Some(&n.transform())).upcast()
        }
        T::ClipNode => {
            let n = node.downcast_ref::<gsk::ClipNode>().expect("clip");
            gsk::ClipNode::new(child(n.child())?, &n.clip()).upcast()
        }
        T::RoundedClipNode => {
            let n = node.downcast_ref::<gsk::RoundedClipNode>().expect("rounded clip");
            gsk::RoundedClipNode::new(child(n.child())?, &n.clip()).upcast()
        }
        T::OpacityNode => {
            let n = node.downcast_ref::<gsk::OpacityNode>().expect("opacity");
            gsk::OpacityNode::new(child(n.child())?, n.opacity()).upcast()
        }
        T::DebugNode => child(node.downcast_ref::<gsk::DebugNode>().expect("debug").child())?,
        _ => node.clone(),
    })
}

fn count(node: &gsk::RenderNode, counts: &mut BTreeMap<String, u64>) {
    *counts.entry(format!("{:?}", node.node_type())).or_default() += 1;
    for c in children(node) {
        count(&c, counts);
    }
}

/// CPU µs to draw `node` onto a fresh surface the size of `bounds`.
fn draw_us(node: Option<&gsk::RenderNode>, bounds: &gtk::graphene::Rect) -> f64 {
    let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, bounds.width().ceil() as i32, bounds.height().ceil() as i32)
        .expect("image surface");
    let cr = cairo::Context::new(&surface).expect("cairo context");
    cr.translate(-bounds.x() as f64, -bounds.y() as f64);
    let start = thread_cpu_us();
    for _ in 0..REPEAT {
        if let Some(node) = node {
            node.draw(&cr);
        }
    }
    surface.flush();
    (thread_cpu_us() - start) as f64 / REPEAT as f64
}

/// Draws `frames` (whole frames of the window's content) again and returns a report: the
/// time for a whole frame and each node type's cost per frame, most expensive first.
/// `window`, the whole window's node (its decorations included), is drawn once more for
/// comparison with the renderer's time.
pub fn report(frames: &[gsk::RenderNode], window: Option<&gsk::RenderNode>) -> String {
    if frames.is_empty() {
        return "render profile: no frames kept".into();
    }
    let n = frames.len() as f64;
    let whole: f64 = frames.iter().map(|f| draw_us(Some(f), &f.bounds())).sum::<f64>() / n;
    let mut counts = BTreeMap::new();
    frames.iter().for_each(|f| count(f, &mut counts));
    let mut rows: Vec<(String, f64)> = LEAVES
        .iter()
        .chain(WRAPPERS)
        .filter(|k| counts.contains_key(&format!("{k:?}")))
        .map(|&k| {
            let rest: f64 = frames.iter().map(|f| draw_us(without(f, k).as_ref(), &f.bounds())).sum::<f64>() / n;
            (format!("{k:?}"), whole - rest)
        })
        .collect();
    rows.sort_by(|a, b| b.1.total_cmp(&a.1));
    let b = frames[0].bounds();
    let mut out = format!(
        "render profile: {} frames of {:.0}×{:.0} · whole frame drawn with cairo {:.2} ms",
        frames.len(),
        b.width(),
        b.height(),
        whole / 1000.0
    );
    if let Some(w) = window {
        out.push_str(&format!(" · whole window {:.2} ms", draw_us(Some(w), &w.bounds()) / 1000.0));
    }
    for (kind, cost) in rows {
        out.push_str(&format!("\n  {kind:<22} {:>5.0} per frame · costs {:6.2} ms", counts[&kind] as f64 / n, cost / 1000.0));
    }
    out
}
