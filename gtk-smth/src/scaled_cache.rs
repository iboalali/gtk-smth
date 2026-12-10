//! A live child drawn scaled while it moves (size mode `scale`, a container's child or a
//! row flying into a list) is drawn from a texture of its own drawing, taken again as
//! soon as that drawing changes.
//!
//! Drawn live, a scaled child's text costs a lot: GTK's renderers keep glyphs for the
//! exact scale they are drawn at (the GPU renderers' glyph cache is keyed by the scale, the
//! Cairo renderer makes a scaled font for each new matrix), and the scale changes in every
//! frame, so every glyph is loaded and rasterized again in every frame. A texture of the
//! child is rendered at a few fixed zooms (steps of 4/3, so it is always drawn at between
//! three quarters of its size and its size, sharp and with no costly filter), and its
//! glyphs come from the cache after the first flight.
//!
//! It stays live: GTK keeps a widget's render node until the widget draws again, so the
//! node is the key, and a new node (new content, a hover, a focus ring) shows in the frame
//! it is drawn. With a GPU renderer it is rendered into a new texture then, even when it
//! changes in every frame (a bar moving in a document of text: 9 ms a frame against 15
//! live, in `expensive` with `SMTH_TICK=1`). With the Cairo renderer a texture costs about
//! as much as drawing the child once, so a new drawing is drawn live, and rendered into a
//! texture when it is the same in the next frame (as `AnimatedContainer`'s images of
//! moving children). When the child settles it is drawn live again, as sharp as at rest. As with a
//! layer on other platforms (a view's hardware layer on Android, a layer's contents in
//! Core Animation), the text in flight is the texture scaled, not hinted again at each
//! size; the difference is a fraction of a pixel's antialiasing.

use std::sync::atomic::{AtomicBool, Ordering};

use gtk::{cairo, graphene, gsk, prelude::*};

/// Whether scaled children are drawn from textures; off (live) only for measuring.
static ON: AtomicBool = AtomicBool::new(true);

pub(crate) fn set_on(on: bool) {
    ON.store(on, Ordering::Relaxed);
}

/// How much larger each zoom is than the one before: a texture is drawn at between
/// `1 / STEP` of its size and its size.
const STEP: f64 = 4.0 / 3.0;
/// No texture for a child drawn larger than this (it is drawn live).
const MAX_ZOOM: f64 = 4.0;
/// No texture with a side longer than this, in pixels.
const MAX_SIDE: f32 = 4096.0;

/// The zoom a texture is rendered at to be drawn `scale` times as large: the smallest
/// power of [`STEP`] at least as large.
fn zoom_for(scale: f64) -> Option<f64> {
    if !scale.is_finite() || scale <= 0.0 || scale > MAX_ZOOM {
        return None;
    }
    let k = (scale.ln() / STEP.ln() - 1e-6).ceil();
    Some(STEP.powf(k))
}

/// Whether a texture at `zoom` can be drawn `scale` times as large: within its step, with
/// a little room both ways so that a spring settling around a step doesn't render it again
/// in every frame.
fn fits(zoom: f64, scale: f64) -> bool {
    scale <= zoom * 1.02 && scale >= zoom / STEP * 0.98
}

/// The scale (each axis, as drawn on the surface, in logical pixels) of `widget`'s own
/// coordinates: 1 unless it is inside a scaled widget.
pub(crate) fn scale_of(widget: &gtk::Widget) -> (f64, f64) {
    let Some(native) = widget.native() else { return (1.0, 1.0) };
    let Some(m) = widget.compute_transform(native.upcast_ref::<gtk::Widget>()) else { return (1.0, 1.0) };
    match m.to_2d() {
        Some((xx, yx, xy, yy, _, _)) => (xx.hypot(yx), xy.hypot(yy)),
        None => (1.0, 1.0),
    }
}

/// The scale of `t`, when it only scales and moves (no rotation, no flip).
pub(crate) fn affine(t: &gsk::Transform) -> Option<(f64, f64)> {
    match t.category() {
        gsk::TransformCategory::Identity | gsk::TransformCategory::_2dTranslate => Some((1.0, 1.0)),
        gsk::TransformCategory::_2dAffine => {
            let (sx, sy, _, _) = t.to_affine();
            (sx > 0.0 && sy > 0.0).then_some((sx as f64, sy as f64))
        }
        _ => None,
    }
}

/// Whether a scale is so close to 1 that the live drawing is as cheap (its glyphs are the
/// ones at rest).
pub(crate) fn unscaled((sx, sy): (f64, f64)) -> bool {
    (sx - 1.0).abs() < 1e-3 && (sy - 1.0).abs() < 1e-3
}

struct Kept {
    /// The child's drawing it was rendered from (GTK's node: the same while unchanged).
    key: gsk::RenderNode,
    /// The texture, as a node in the child's coordinates.
    image: gsk::RenderNode,
    zoom: f64,
    /// What it covers, in the child's coordinates.
    covers: graphene::Rect,
}

/// One child's texture while it is drawn scaled (see the module).
#[derive(Default)]
pub(crate) struct ScaledCache {
    kept: Option<Kept>,
    /// The drawing seen in the last frame.
    last: Option<gsk::RenderNode>,
}

/// What [`ScaledCache::image`] did.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Use {
    /// Drawn from the texture kept.
    Kept,
    /// A texture rendered now.
    Rendered,
    /// Drawn live.
    Live,
}

impl ScaledCache {
    /// Forget the texture (the child settled or went).
    pub(crate) fn clear(&mut self) {
        *self = ScaledCache::default();
    }

    /// The texture to draw instead of `node` (the child's drawing this frame, in its
    /// coordinates; `key` is GTK's node inside it, the same while the child doesn't draw
    /// anew), drawn `scale` times as large on the surface (in logical pixels): the one
    /// kept, or a new one. `seen` is what can be seen of the child on its way (its
    /// coordinates); the texture covers that. `None`: draw it live.
    pub(crate) fn image(
        &mut self,
        widget: &gtk::Widget,
        key: &gsk::RenderNode,
        node: &gsk::RenderNode,
        scale: (f64, f64),
        seen: Option<graphene::Rect>,
    ) -> (Option<gsk::RenderNode>, Use) {
        if !ON.load(Ordering::Relaxed) {
            return (None, Use::Live);
        }
        let held = self.last.as_ref().is_some_and(|l| l.as_ptr() == key.as_ptr());
        self.last = Some(key.clone());
        let s = scale.0.max(scale.1);
        if unscaled(scale) {
            self.kept = None;
            return (None, Use::Live);
        }
        let bounds = node.bounds();
        let need = match seen {
            Some(seen) => match bounds.intersection(&seen) {
                Some(r) => r,
                None => return (None, Use::Live),
            },
            None => bounds,
        };
        if let Some(k) = &self.kept
            && k.key.as_ptr() == key.as_ptr()
            && fits(k.zoom, s)
            && k.covers.contains_rect(&need)
        {
            return (Some(k.image.clone()), Use::Kept);
        }
        self.kept = None;
        let Some(renderer) = widget.native().and_then(|n| n.renderer()) else { return (None, Use::Live) };
        // With the Cairo renderer a texture costs about as much as drawing the child live
        // once: only for a drawing that held still for a frame, and only what is seen.
        let cairo = renderer.is::<gsk::CairoRenderer>();
        if cairo && !held {
            return (None, Use::Live);
        }
        let Some(zoom) = zoom_for(s) else { return (None, Use::Live) };
        // On the GPU, a margin around what is seen now, so that a long child moving in
        // view isn't rendered again every few frames.
        let margin = if cairo { 0.0 } else { need.width().max(need.height()) * 0.25 };
        let wanted = graphene::Rect::new(need.x() - margin, need.y() - margin, need.width() + 2.0 * margin, need.height() + 2.0 * margin);
        let covers = bounds.intersection(&wanted).unwrap_or(need);
        match render(widget, &renderer, node, zoom, covers) {
            Some(image) => {
                self.kept = Some(Kept { key: key.clone(), image: image.clone(), zoom, covers });
                (Some(image), Use::Rendered)
            }
            None => (None, Use::Live),
        }
    }
}

/// `node` (a widget's drawing, in its coordinates) over `covers`, rendered at `zoom`
/// times the surface scale with `widget`'s window's renderer, as a node in the widget's
/// coordinates. With the Cairo renderer an image surface in a Cairo node, which it
/// paints as it is (a texture node would be copied into a new surface on every draw).
fn render(widget: &gtk::Widget, renderer: &gsk::Renderer, node: &gsk::RenderNode, zoom: f64, covers: graphene::Rect) -> Option<gsk::RenderNode> {
    let native = widget.native()?;
    let z = (native.surface().map_or(1.0, |s| s.scale()) * zoom) as f32;
    let (x0, y0) = ((covers.x() * z).floor(), (covers.y() * z).floor());
    let (x1, y1) = (((covers.x() + covers.width()) * z).ceil(), ((covers.y() + covers.height()) * z).ceil());
    let (w, h) = (x1 - x0, y1 - y0);
    if w < 1.0 || h < 1.0 || w > MAX_SIDE || h > MAX_SIDE {
        return None;
    }
    let bounds = graphene::Rect::new(x0 / z, y0 / z, w / z, h / z);
    if renderer.is::<gsk::CairoRenderer>() {
        let surface = cairo::ImageSurface::create(cairo::Format::ARgb32, w as i32, h as i32).ok()?;
        surface.set_device_scale(z as f64, z as f64);
        surface.set_device_offset(-x0 as f64, -y0 as f64);
        {
            let cr = cairo::Context::new(&surface).ok()?;
            node.draw(&cr);
        }
        surface.flush();
        let image = gsk::CairoNode::new(&bounds);
        let cr = image.draw_context();
        cr.set_source_surface(&surface, 0.0, 0.0).ok()?;
        cr.paint().ok()?;
        drop(cr);
        return Some(image.upcast());
    }
    let snapshot = gtk::Snapshot::new();
    snapshot.scale(z, z);
    snapshot.append_node(node);
    let zoomed = snapshot.to_node()?;
    let texture = renderer.render_texture(zoomed, Some(&graphene::Rect::new(x0, y0, w, h)));
    Some(gsk::TextureNode::new(&texture, &bounds).upcast())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zooms_in_steps() {
        assert_eq!(zoom_for(1.0), Some(1.0));
        assert_eq!(zoom_for(0.9), Some(1.0));
        assert!((zoom_for(1.2).unwrap() - STEP).abs() < 1e-9);
        assert!((zoom_for(STEP).unwrap() - STEP).abs() < 1e-9);
        assert!((zoom_for(0.7).unwrap() - 1.0 / STEP).abs() < 1e-9);
        assert_eq!(zoom_for(4.5), None);
        // Always drawn at between three quarters of its size and its size.
        for k in 1..400 {
            let s = k as f64 / 100.0;
            let z = zoom_for(s).unwrap();
            assert!(s <= z * (1.0 + 1e-9) && s > z / STEP * (1.0 - 1e-9), "{s} at {z}");
            assert!(fits(z, s));
        }
    }
}
